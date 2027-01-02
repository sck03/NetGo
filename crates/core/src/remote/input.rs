//! Bounded input queue. Input acknowledgments are never replayed as user actions.
use netgo_domain::{Error, RemoteInput, Result};
use serde_json::{Value, json};
use std::{
    collections::VecDeque,
    sync::{Arc, Mutex},
};
use tokio::sync::Notify;
mod feedback;
pub use feedback::InputFeedback;
pub const TEXT_LIMIT: usize = 8192;
pub const BATCH_LIMIT: usize = 60 * 1024;
const EVENT_LIMIT: usize = 128;
// Covers even a key or wheel event with all fields and a separator.
// Text is counted separately because JSON escaping changes its byte length.
const fn fixed_batch_bytes(count: usize) -> usize {
    2 + 64 * count
}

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

fn valid(event: &RemoteInput) -> bool {
    match event {
        RemoteInput::Move { .. } | RemoteInput::Release => true,
        RemoteInput::Button { button, .. } => (1..=3).contains(button),
        RemoteInput::Key { code, .. } => *code != 0,
        RemoteInput::Wheel { delta, .. } => (-1200..=1200).contains(delta),
        RemoteInput::Text { text, id } => valid_text(text) && *id != Some(0),
    }
}

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Packet {
    pub sequence: u64,
    pub deadline_ms: u64,
    pub events: Vec<RemoteInput>,
}

impl Packet {
    pub fn decode(bytes: &[u8]) -> Result<Self> {
        let packet: Self =
            serde_json::from_slice(bytes).map_err(|_| Error::Invalid("remote_invalid_input"))?;
        batch_size(&packet.events)?;
        // Release uses its own high-priority message and generation barrier.
        if packet.sequence == 0 || matches!(packet.events.first(), Some(RemoteInput::Release)) {
            return Err(Error::Invalid("remote_invalid_input"));
        }
        Ok(packet)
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

fn batch_size(events: &[RemoteInput]) -> Result<usize> {
    if events.is_empty()
        || events.len() > EVENT_LIMIT
        || !events.iter().all(valid)
        || (events.len() > 1 && events.contains(&RemoteInput::Release))
    {
        return Err(Error::Invalid("remote_invalid_input"));
    }
    if !events.iter().any(|e| matches!(e, RemoteInput::Text { .. })) {
        return Ok(fixed_batch_bytes(events.len()));
    }
    let mut bytes = Size::default();
    serde_json::to_writer(&mut bytes, events)?;
    if bytes.0 > BATCH_LIMIT {
        return Err(Error::Invalid("remote_input_too_large"));
    }
    Ok(bytes.0)
}

/// Local interruption reports must never be replayed as user actions.
#[derive(Debug, PartialEq)]
pub enum Submission {
    Events(Vec<RemoteInput>),
    Receipts(Vec<Value>),
}

// One submission is one dependency group. A failed move must cancel its
// click, while the next independent action can still run.
struct Entry {
    values: Vec<RemoteInput>,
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
    fn submit(&mut self, values: Vec<RemoteInput>, bytes: usize) -> Result<()> {
        self.expire();
        if values == [RemoteInput::Release] {
            self.release();
            return Ok(());
        }
        if let [RemoteInput::Move { x, y }] = values.as_slice()
            && let Some(last) = self.events.back_mut()
            && let [
                RemoteInput::Move {
                    x: prev_x,
                    y: prev_y,
                },
            ] = last.values.as_mut_slice()
        {
            (*prev_x, *prev_y) = (*x, *y);
            last.at = crate::clock::millis();
            return Ok(());
        }
        if self.count + self.receipts.len() + values.len() > EVENT_LIMIT
            || self.bytes + bytes > BATCH_LIMIT
        {
            // A rejected batch can contain the only key-up for a previous key-down.
            if values.iter().any(RemoteInput::is_up) {
                self.release();
            }
            return Err(Error::Capacity("remote_input_full"));
        }
        self.bytes += bytes;
        self.count += values.len();
        self.events.push_back(Entry {
            values,
            bytes,
            at: crate::clock::millis(),
        });
        Ok(())
    }

    fn release(&mut self) {
        for event in self.events.drain(..).flat_map(|e| e.values) {
            if matches!(event, RemoteInput::Text { .. }) {
                self.receipts.push(interrupted(&event));
            }
        }
        self.events.push_back(Entry {
            bytes: fixed_batch_bytes(1),
            values: vec![RemoteInput::Release],
            at: crate::clock::millis(),
        });
        self.count = 1;
        self.bytes = fixed_batch_bytes(1);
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
pub fn interrupted(event: &RemoteInput) -> Value {
    let mut value = receipt(event, Some("remote_input_interrupted"));
    if matches!(event, RemoteInput::Text { .. }) {
        value["processed"] = 0.into();
    }
    value
}
pub fn receipt(event: &RemoteInput, error: Option<&str>) -> Value {
    let mut value = json!({"action":"input","type":event.kind(),"done":true});
    if let RemoteInput::Text { id: Some(id), .. } = event {
        value["id"] = (*id).into();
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
        if values.is_empty() || values.len() > EVENT_LIMIT {
            return Err(Error::Invalid("remote_invalid_input"));
        }
        let events = values
            .into_iter()
            .map(|event| {
                // Serde unit variants otherwise accept stray fields.
                if event["type"] == "release" && event.as_object().is_none_or(|o| o.len() != 1) {
                    return Err(Error::Invalid("remote_invalid_input"));
                }
                serde_json::from_value(event).map_err(|_| Error::Invalid("remote_invalid_input"))
            })
            .collect::<Result<Vec<_>>>()?;
        self.submit(events)
    }

    pub fn submit(&self, values: Vec<RemoteInput>) -> Result<()> {
        let bytes = batch_size(&values)?;
        let mut state = self
            .state
            .lock()
            .map_err(|_| Error::Invalid("remote_input_failed"))?;
        let result = state.submit(values, bytes);
        drop(state);
        // Rejection of an up can itself enqueue a release. Wake in both cases.
        self.signal.notify_one();
        result
    }
    pub fn take(&self) -> Result<Option<Submission>> {
        let mut state = self
            .state
            .lock()
            .map_err(|_| Error::Invalid("remote_input_failed"))?;
        state.expire();
        let next = if !state.receipts.is_empty() {
            Submission::Receipts(std::mem::take(&mut state.receipts))
        } else if let Some(entry) = state.events.pop_front() {
            state.count -= entry.values.len();
            state.bytes -= entry.bytes;
            Submission::Events(entry.values)
        } else {
            return Ok(None);
        };
        let more = !state.events.is_empty();
        drop(state);
        if more {
            self.signal.notify_one();
        }
        Ok(Some(next))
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

    fn take(queue: &InputQueue) -> Value {
        match queue.take().unwrap().unwrap() {
            Submission::Events(events) => serde_json::to_value(events).unwrap(),
            Submission::Receipts(reports) => reports.into(),
        }
    }

    #[test]
    fn native_and_typed_boundaries_reject_malformed_actions() {
        let queue = InputQueue::default();
        for value in [
            json!({"type":"button","button":4,"down":true}),
            json!({"type":"key","code":256,"down":true}),
            json!({"type":"move","x":0,"y":1,"extra":false}),
            json!({"type":"text","text":"x","id":null}),
            json!({"type":"text","text":"x","id":0}),
            json!({"type":"release","ignored":true}),
            json!({"type":"wheel","delta":1201}),
        ] {
            assert!(queue.push(value).is_err());
        }
        assert!(
            queue
                .submit(vec![RemoteInput::Key {
                    code: 0,
                    down: false,
                    extended: false
                }])
                .is_err()
        );
        let large = RemoteInput::Text {
            text: "\u{1}".repeat(TEXT_LIMIT).into(),
            id: None,
        };
        assert!(queue.submit(vec![large.clone(), large]).is_err());
        assert!(queue.take().unwrap().is_none());
    }

    #[test]
    fn wire_batches_require_a_sequence_and_a_separate_release() {
        let key = json!({"type":"key","code":255,"down":false,"extended":false});
        let packet = |sequence: u64, events: Value| {
            serde_json::to_vec(&json!({"sequence":sequence,"deadline_ms":10,"events":events}))
                .unwrap()
        };
        assert!(Packet::decode(&packet(0, json!([key]))).is_err());
        assert!(Packet::decode(&packet(1, json!([{"type":"release"}]))).is_err());
        assert!(Packet::decode(&packet(1, json!([key,{"type":"release"}]))).is_err());
        assert!(Packet::decode(&packet(1, json!([]))).is_err());
        let batch = vec![key; EVENT_LIMIT];
        let decoded = Packet::decode(&packet(1, json!(batch))).unwrap();
        assert!(
            serde_json::to_vec(&decoded.events).unwrap().len() <= fixed_batch_bytes(EVENT_LIMIT)
        );
    }

    #[test]
    fn dropping_a_key_up_flushes_stale_presses() {
        let queue = InputQueue::default();
        let key = RemoteInput::Key {
            code: 65,
            extended: false,
            down: true,
        };
        queue.submit(vec![key; EVENT_LIMIT]).unwrap();
        assert!(
            queue
                .submit(vec![RemoteInput::Key {
                    code: 65,
                    extended: false,
                    down: false
                }])
                .is_err()
        );
        assert_eq!(take(&queue), json!([{"type":"release"}]));
        assert!(queue.take().unwrap().is_none());
    }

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
        assert_eq!(take(&queue)[0]["type"], "move");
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
        assert_eq!(take(&queue)[0]["error"], "remote_input_interrupted");
        notified(&signal).await;
        assert_eq!(take(&queue)[0]["type"], "release");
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
            assert_eq!(take(&queue), expected);
        }
        assert!(queue.take().unwrap().is_none());
        assert!(queue.push(json!([{"type":"release"},position(4)])).is_err());
    }

    #[test]
    fn toolbar_click_resends_the_position_discarded_by_release() {
        let queue = InputQueue::default();
        let position = json!({"type":"move","x":50123,"y":15234});
        for button in [2, 3] {
            queue.push(position.clone()).unwrap();
            queue.push(json!({"type":"release"})).unwrap();
            let click = json!([position,{"type":"button","button":button,"down":true},
                {"type":"button","button":button,"down":false}]);
            queue.push(click.clone()).unwrap();
            assert_eq!(take(&queue), json!([{"type":"release"}]));
            assert_eq!(take(&queue), click);
            assert!(queue.take().unwrap().is_none());
        }
    }
}
