//! Bounded input queue. Input acknowledgments are never replayed as user actions.
use netgo_domain::{Error, Result};
use serde_json::{Value, json};
use std::{
    collections::VecDeque,
    sync::{Arc, Mutex},
};
use tokio::sync::Notify;
pub const TEXT_LIMIT: usize = 8192;
pub const BATCH_LIMIT: usize = 61440;
pub fn valid(value: &Value) -> bool {
    let Some(object) = value.as_object() else {
        return false;
    };
    let kind = value["type"].as_str().unwrap_or("");
    let integer = |name: &str, low: i64, high: i64| {
        value[name].as_i64().is_some_and(|v| v >= low && v <= high)
    };
    match kind {
        "release" => object.len() == 1,
        "move" => object.len() == 3 && integer("x", 0, 65535) && integer("y", 0, 65535),
        "button" => object.len() == 3 && integer("button", 1, 3) && value["down"].is_boolean(),
        "key" => {
            object.len() == 3 + usize::from(object.contains_key("extended"))
                && integer("code", 1, 255)
                && value["down"].is_boolean()
                && (!object.contains_key("extended") || value["extended"].is_boolean())
        }
        "wheel" => {
            object.len() == 2 + usize::from(object.contains_key("horizontal"))
                && integer("delta", -1200, 1200)
                && (!object.contains_key("horizontal") || value["horizontal"].is_boolean())
        }
        "text" => {
            object.len() == 2 + usize::from(object.contains_key("id"))
                && value["text"]
                    .as_str()
                    .is_some_and(|s| !s.is_empty() && s.len() <= TEXT_LIMIT && !s.contains('\0'))
                && (!object.contains_key("id") || value["id"].as_u64().is_some_and(|id| id > 0))
        }
        _ => false,
    }
}
pub fn valid_batch(value: &Value) -> bool {
    value
        .as_array()
        .is_some_and(|values| !values.is_empty() && values.len() <= 128 && values.iter().all(valid))
        && serde_json::to_vec(value).is_ok_and(|v| v.len() <= BATCH_LIMIT)
}
struct Entry {
    value: Value,
    at: u64,
    bytes: usize,
}
#[derive(Default)]
struct State {
    events: VecDeque<Entry>,
    receipts: Vec<Value>,
    bytes: usize,
}
#[derive(Default)]
pub struct InputQueue {
    state: Mutex<State>,
    signal: Arc<Notify>,
}
impl State {
    fn release(&mut self) {
        for entry in self.events.drain(..) {
            if entry.value["type"] == "text" {
                self.receipts
                    .push(receipt(&entry.value, Some("remote_input_interrupted")));
            }
        }
        self.bytes = 0;
        let value = json!({"type":"release"});
        self.events.push_back(Entry {
            bytes: 18,
            value,
            at: crate::clock::millis(),
        });
        self.bytes = 18;
    }
    fn expire(&mut self) {
        if self
            .events
            .front()
            .is_some_and(|e| crate::clock::millis().saturating_sub(e.at) >= 1000)
        {
            self.release();
        }
    }
}
pub fn receipt(event: &Value, error: Option<&str>) -> Value {
    let mut value = json!({"action":"input","type":event["type"],"done":true});
    if let Some(id) = event["id"].as_u64() {
        value["id"] = id.into();
    }
    if let Some(error) = error {
        value["error"] = error.into();
    }
    value
}
impl InputQueue {
    pub fn signal(&self) -> Arc<Notify> {
        self.signal.clone()
    }

    pub fn push(&self, value: Value) -> Result<()> {
        let values = match value {
            Value::Array(events) => events,
            event => vec![event],
        };
        if values.is_empty() || values.len() > 128 || !values.iter().all(valid) {
            return Err(Error::Invalid("remote_invalid_input"));
        }
        let sizes: Vec<_> = values
            .iter()
            .map(|v| serde_json::to_vec(v).map(|bytes| bytes.len() + 1))
            .collect::<std::result::Result<_, _>>()?;
        let bytes: usize = sizes.iter().sum();
        if bytes + 1 > BATCH_LIMIT {
            return Err(Error::Invalid("remote_input_too_large"));
        }
        let mut state = self
            .state
            .lock()
            .map_err(|_| Error::Invalid("remote_input_failed"))?;
        // Notify stores a permit even when the consumer has not started waiting.
        self.signal.notify_one();
        state.expire();
        if values.len() == 1 && values[0]["type"] == "release" {
            state.release();
            return Ok(());
        }
        if values.len() == 1
            && values[0]["type"] == "move"
            && state
                .events
                .back()
                .is_some_and(|e| e.value["type"] == "move")
            && let Some(last) = state.events.pop_back()
        {
            state.bytes -= last.bytes;
        }
        if state.events.len() + state.receipts.len() + values.len() > 128
            || state.bytes + bytes + 1 > BATCH_LIMIT
        {
            // A rejected batch can contain the only key-up for a previous key-down.
            if values
                .iter()
                .any(|event| event["type"] == "release" || event["down"] == false)
            {
                state.release();
            }
            return Err(Error::Capacity("remote_input_full"));
        }
        for (value, bytes) in values.into_iter().zip(sizes) {
            state.bytes += bytes;
            state.events.push_back(Entry {
                value,
                bytes,
                at: crate::clock::millis(),
            });
        }
        Ok(())
    }
    pub fn take(&self) -> Result<Option<Value>> {
        let mut state = self
            .state
            .lock()
            .map_err(|_| Error::Invalid("remote_input_failed"))?;
        state.expire();
        if !state.receipts.is_empty() {
            if !state.events.is_empty() {
                self.signal.notify_one();
            }
            return Ok(Some(std::mem::take(&mut state.receipts).into()));
        }
        if state.events.is_empty() {
            return Ok(None);
        }
        let values: Vec<_> = state.events.drain(..).map(|e| e.value).collect();
        state.bytes = 0;
        Ok(Some(values.into()))
    }
    pub fn clear(&self) {
        if let Ok(mut state) = self.state.lock() {
            *state = State::default();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    async fn notified(signal: &Notify) {
        tokio::time::timeout(Duration::from_millis(100), signal.notified())
            .await
            .expect("queued input must wake the viewer");
    }

    #[tokio::test]
    async fn input_queued_before_wait_keeps_its_notification() {
        let queue = InputQueue::default();
        queue.push(json!({"type":"move","x":1,"y":2})).unwrap();
        notified(&queue.signal()).await;
        assert_eq!(queue.take().unwrap().unwrap()[0]["type"], "move");
    }

    #[tokio::test]
    async fn interrupted_text_receipt_wakes_the_pending_release() {
        let queue = InputQueue::default();
        let signal = queue.signal();
        queue
            .push(json!({"type":"text","text":"hello","id":1}))
            .unwrap();
        queue.push(json!({"type":"release"})).unwrap();
        notified(&signal).await;
        assert_eq!(
            queue.take().unwrap().unwrap()[0]["error"],
            "remote_input_interrupted"
        );
        notified(&signal).await;
        assert_eq!(queue.take().unwrap().unwrap()[0]["type"], "release");
        assert!(queue.take().unwrap().is_none());
    }
}
