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
/// Shared UTF-8 limit for typed input and explicit clipboard transfers.
pub fn valid_text(text: &str) -> bool {
    !text.is_empty() && text.len() <= TEXT_LIMIT && !text.contains('\0')
}

pub(super) fn clipboard_text(value: Option<&str>) -> Result<&str> {
    let text = value.ok_or(Error::Invalid("remote_invalid_command"))?;
    if text.len() > TEXT_LIMIT {
        Err(Error::Invalid("remote_clipboard_too_large"))
    } else if !valid_text(text) {
        Err(Error::Invalid("remote_clipboard_invalid"))
    } else {
        Ok(text)
    }
}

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
                && value["text"].as_str().is_some_and(valid_text)
                && (!object.contains_key("id") || value["id"].as_u64().is_some_and(|id| id > 0))
        }
        _ => false,
    }
}
// Count escaped JSON bytes without allocating a temporary buffer per event.
#[derive(Default)]
struct Size(usize);
impl std::io::Write for Size {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0 += bytes.len();
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn batch_size(events: &[Value]) -> Result<usize> {
    if events.is_empty()
        || events.len() > 128
        || !events.iter().all(valid)
        || (events.len() > 1 && events.iter().any(|e| e["type"] == "release"))
    {
        return Err(Error::Invalid("remote_invalid_input"));
    }
    let mut bytes = Size::default();
    serde_json::to_writer(&mut bytes, events)?;
    if bytes.0 > BATCH_LIMIT {
        return Err(Error::Invalid("remote_input_too_large"));
    }
    Ok(bytes.0)
}
pub fn valid_batch(value: &Value) -> bool {
    value.as_array().is_some_and(|v| batch_size(v).is_ok())
}

// One submission is one dependency group. A failed move must cancel its
// click, while the next independent action can still run.
struct Entry {
    values: Vec<Value>,
    at: u64,
    bytes: usize,
}
#[derive(Default)]
struct State {
    events: VecDeque<Entry>,
    receipts: Vec<Value>,
    count: usize,
    bytes: usize,
}
#[derive(Clone, Default)]
pub struct InputQueue {
    state: Arc<Mutex<State>>,
    signal: Arc<Notify>,
}
impl State {
    fn release(&mut self) {
        for event in self.events.drain(..).flat_map(|e| e.values) {
            if event["type"] == "text" {
                self.receipts.push(interrupted(&event));
            }
        }
        self.events.push_back(Entry {
            bytes: 20,
            values: vec![json!({"type":"release"})],
            at: crate::clock::millis(),
        });
        self.count = 1;
        self.bytes = 20;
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
pub fn interrupted(event: &Value) -> Value {
    let mut value = receipt(event, Some("remote_input_interrupted"));
    if event["type"] == "text" {
        value["processed"] = 0.into();
    }
    value
}
/// Native UIs have no use for a successful pointer motion acknowledgement.
pub fn visible_receipt(event: &Value) -> bool {
    event["action"] != "input" || event["type"] != "move" || !event["error"].is_null()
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
        let bytes = batch_size(&values)?;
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
                .is_some_and(|e| e.values.len() == 1 && e.values[0]["type"] == "move")
            && let Some(last) = state.events.pop_back()
        {
            state.bytes -= last.bytes;
            state.count -= 1;
        }
        if state.count + state.receipts.len() + values.len() > 128
            || state.bytes + bytes > BATCH_LIMIT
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
        state.bytes += bytes;
        state.count += values.len();
        state.events.push_back(Entry {
            values,
            bytes,
            at: crate::clock::millis(),
        });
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
        let Some(entry) = state.events.pop_front() else {
            return Ok(None);
        };
        state.count -= entry.values.len();
        state.bytes -= entry.bytes;
        if !state.events.is_empty() {
            self.signal.notify_one();
        }
        Ok(Some(entry.values.into()))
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

    #[tokio::test]
    async fn groups_survive_move_coalescing_and_a_release_is_always_separate() {
        let queue = InputQueue::default();
        let signal = queue.signal();
        let position = |x| json!({"type":"move","x":x,"y":1});
        let click = json!([position(1),{"type":"button","button":1,"down":true}]);
        queue.push(json!({"type":"release"})).unwrap();
        queue.push(click.clone()).unwrap();
        queue.push(position(2)).unwrap();
        queue.push(position(3)).unwrap();
        for expected in [json!([{"type":"release"}]), click, json!([position(3)])] {
            notified(&signal).await;
            assert_eq!(queue.take().unwrap(), Some(expected));
        }
        assert!(queue.take().unwrap().is_none());
        assert!(queue.push(json!([{"type":"release"},position(4)])).is_err());
    }
}
