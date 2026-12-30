//! Ordered, bounded input execution independent of capture and heartbeat handling.
use super::*;
use tokio::sync::Notify;

struct Batch {
    value: Value,
    generation: u64,
}

pub(super) struct HostInput {
    queue: mpsc::Sender<Batch>,
    generation: Arc<AtomicU64>,
    wake: Arc<Notify>,
    task: tokio::task::JoinHandle<()>,
    sequence: u64,
}

impl HostInput {
    pub(super) fn start(
        options: Arc<dyn Sharer>,
        gate: Arc<Gate>,
        replies: mpsc::Sender<Message>,
    ) -> Self {
        // Each validated batch is at most BATCH_LIMIT bytes and 128 events.
        let (queue, mut incoming) = mpsc::channel::<Batch>(8);
        let generation = Arc::new(AtomicU64::new(0));
        let wake = Arc::new(Notify::new());
        let current = generation.clone();
        let release = wake.clone();
        let task = crate::runtime().spawn(async move {
            loop {
                let batch = tokio::select! {
                    biased;
                    _ = gate.stop.cancelled() => break,
                    _ = release.notified() => {
                        tokio::task::block_in_place(|| options.release());
                        continue;
                    }
                    batch = incoming.recv() => match batch {
                        Some(batch) => batch,
                        None => break,
                    },
                };
                let receipts = apply(options.as_ref(), &gate, batch, current.clone()).await;
                let Ok(message) = Message::json(wire::INPUT_RESULT, &receipts) else {
                    break;
                };
                // Backpressure on acknowledgments must still allow release and shutdown.
                loop {
                    tokio::select! {
                        biased;
                        _ = gate.stop.cancelled() => break,
                        _ = release.notified() => tokio::task::block_in_place(|| options.release()),
                        permit = replies.reserve() => {
                            if let Ok(permit) = permit { permit.send(message); }
                            else { gate.stop.cancel(); }
                            break;
                        }
                    }
                }
            }
            tokio::task::block_in_place(|| options.release());
        });
        Self {
            queue,
            generation,
            wake,
            task,
            sequence: 0,
        }
    }

    pub(super) fn enqueue(&mut self, value: Value) -> Result<Option<Value>> {
        let sequence = value["sequence"].as_u64().unwrap_or(0);
        if sequence <= self.sequence || !input::valid_batch(&value["events"]) {
            return Err(Error::Invalid("remote_invalid_input"));
        }
        self.sequence = sequence;
        match self.queue.try_send(Batch {
            value,
            generation: self.generation.load(Ordering::Acquire),
        }) {
            Ok(()) => Ok(None),
            Err(mpsc::error::TrySendError::Full(batch)) => {
                // A dropped batch may contain the only key-up. Invalidate queued
                // presses and release held input while keeping the video session.
                self.release();
                Ok(Some(
                    batch.value["events"]
                        .as_array()
                        .expect("validated batch")
                        .iter()
                        .map(|event| {
                            let mut receipt = input::receipt(event, Some("remote_input_full"));
                            if event["type"] == "text" {
                                receipt["processed"] = 0.into();
                            }
                            receipt
                        })
                        .collect::<Vec<_>>()
                        .into(),
                ))
            }
            Err(mpsc::error::TrySendError::Closed(_)) => Err(Error::Cancelled),
        }
    }

    pub(super) fn release(&self) {
        // Invalidate both the in-flight callback and every batch queued before release.
        self.generation.fetch_add(1, Ordering::AcqRel);
        self.wake.notify_one();
    }

    pub(super) async fn join(self) {
        drop(self.queue);
        let _ = self.task.await;
    }
}

async fn apply(
    options: &dyn Sharer,
    gate: &Arc<Gate>,
    batch: Batch,
    generation: Arc<AtomicU64>,
) -> Value {
    let expires = batch.value["deadline_ms"].as_u64().unwrap_or(0);
    let gate = gate.clone();
    let allowed: Allowed = Arc::new(move || {
        gate.allows(CAP_INPUT)
            && generation.load(Ordering::Acquire) == batch.generation
            && crate::clock::millis() < expires
    });
    let events = batch.value["events"].as_array().expect("validated batch");
    let mut receipts = Vec::with_capacity(events.len());
    for event in events {
        let mut started = false;
        let error = loop {
            if !allowed() {
                break Some("remote_input_interrupted");
            }
            started = true;
            match tokio::task::block_in_place(|| options.apply(event, allowed.clone())) {
                Ok(true) => break None,
                Ok(false) => tokio::time::sleep(Duration::from_millis(2)).await,
                Err(Error::Unavailable(
                    code @ ("remote_input_unsupported"
                    | "remote_input_denied"
                    | "remote_input_unavailable"),
                )) => {
                    break Some(code);
                }
                Err(_) => break Some("remote_input_interrupted"),
            }
        };
        let processed = if event["type"] == "text" {
            if error.is_none() {
                event["text"].as_str().map(|text| text.chars().count())
            } else if !started {
                Some(0)
            } else {
                tokio::task::block_in_place(|| options.input_progress())
            }
        } else {
            None
        };
        if error.is_some() {
            tokio::task::block_in_place(|| options.release());
        }
        let mut receipt = input::receipt(event, error);
        if let Some(processed) = processed {
            receipt["processed"] = processed.into();
        }
        receipts.push(receipt);
    }
    receipts.into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct SlowInput {
        started: Notify,
        applied: Mutex<Vec<Value>>,
        released: AtomicU32,
        input_error: Option<&'static str>,
    }
    impl Endpoint for SlowInput {
        fn capabilities(&self) -> u32 {
            CAP_VIEW | CAP_INPUT
        }
        fn active(&self) -> bool {
            true
        }
        fn status(&self, _: &str) {}
        fn control(&self, _: &str, _: &str, _: Option<Value>, _: &str) -> Result<Value> {
            Err(Error::Protocol)
        }
    }
    impl Sharer for SlowInput {
        fn unattended(&self) -> bool {
            false
        }
        fn consent(&self, _: &str, _: u32, _: u32, _: Option<&mut i64>) -> u32 {
            0
        }
        fn prefer_av1(&self) -> bool {
            false
        }
        fn open(&self, _: u32, _: Codec) -> Result<(u32, u32, u32)> {
            Err(Error::Protocol)
        }
        fn poll(&self, _: &mut Vec<u8>) -> Result<Option<Capture>> {
            Ok(None)
        }
        fn keyframe(&self) {}
        fn close(&self) {}
        fn apply(&self, event: &Value, allowed: Allowed) -> Result<bool> {
            if let Some(code) = self.input_error {
                return Err(Error::Unavailable(code));
            }
            if event["type"] == "text" {
                self.started.notify_one();
                return Ok(false);
            }
            if allowed() {
                self.applied.lock().unwrap().push(event.clone());
            }
            Ok(true)
        }
        fn release(&self) {
            self.released.fetch_add(1, Ordering::Relaxed);
        }
        fn clipboard(&self, _: Option<&str>, _: Allowed) -> Result<String> {
            Err(Error::Protocol)
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn runtime_input_failures_reach_receipts_and_release_held_input() {
        for code in ["remote_input_denied", "remote_input_unavailable"] {
            let options = Arc::new(SlowInput {
                input_error: Some(code),
                ..SlowInput::default()
            });
            let gate = Gate::new(CancellationToken::new());
            gate.set(CAP_VIEW | CAP_INPUT, u64::MAX);
            let (replies, mut received) = mpsc::channel(1);
            let mut worker = HostInput::start(options.clone(), gate.clone(), replies);
            worker
                .enqueue(json!({
                    "sequence": 1,
                    "deadline_ms": u64::MAX,
                    "events": [{"type": "key", "code": 65, "down": true}]
                }))
                .unwrap();
            let reply = tokio::time::timeout(Duration::from_secs(2), received.recv())
                .await
                .unwrap()
                .unwrap();
            assert_eq!(reply.value().unwrap()[0]["error"], code);
            assert_eq!(options.released.load(Ordering::Relaxed), 1);
            assert!(!gate.stop.is_cancelled());
            gate.stop.cancel();
            tokio::time::timeout(Duration::from_secs(2), worker.join())
                .await
                .unwrap();
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn release_interrupts_slow_input_and_invalidates_queued_presses() {
        let options = Arc::new(SlowInput::default());
        let gate = Gate::new(CancellationToken::new());
        gate.set(CAP_VIEW | CAP_INPUT, u64::MAX);
        let (replies, mut received) = mpsc::channel(8);
        let mut worker = HostInput::start(options.clone(), gate.clone(), replies);
        let batch =
            |sequence, event| json!({"sequence":sequence,"deadline_ms":u64::MAX,"events":[event]});
        worker
            .enqueue(batch(1, json!({"type":"text","text":"slow","id":1})))
            .unwrap();
        tokio::time::timeout(Duration::from_secs(2), options.started.notified())
            .await
            .unwrap();
        worker
            .enqueue(batch(2, json!({"type":"key","code":65,"down":true})))
            .unwrap();
        worker.release();
        worker
            .enqueue(batch(3, json!({"type":"move","x":10,"y":20})))
            .unwrap();
        assert!(worker.enqueue(batch(3, json!({"type":"release"}))).is_err());
        for interrupted in [true, true, false] {
            let reply = tokio::time::timeout(Duration::from_secs(2), received.recv())
                .await
                .unwrap()
                .unwrap();
            assert_eq!(
                reply.value().unwrap()[0]["error"] == "remote_input_interrupted",
                interrupted
            );
        }
        assert_eq!(
            *options.applied.lock().unwrap(),
            vec![json!({"type":"move","x":10,"y":20})]
        );
        gate.stop.cancel();
        tokio::time::timeout(Duration::from_secs(2), worker.join())
            .await
            .unwrap();
        assert!(options.released.load(Ordering::Relaxed) > 0);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn saturated_input_releases_keys_and_recovers_without_ending_session() {
        let options = Arc::new(SlowInput::default());
        let gate = Gate::new(CancellationToken::new());
        gate.set(CAP_VIEW | CAP_INPUT, u64::MAX);
        let (replies, mut received) = mpsc::channel(16);
        let mut worker = HostInput::start(options.clone(), gate.clone(), replies);
        let batch =
            |sequence, event| json!({"sequence":sequence,"deadline_ms":u64::MAX,"events":[event]});
        worker
            .enqueue(batch(1, json!({"type":"text","text":"slow","id":1})))
            .unwrap();
        tokio::time::timeout(Duration::from_secs(2), options.started.notified())
            .await
            .unwrap();
        for sequence in 2..=9 {
            assert!(
                worker
                    .enqueue(batch(sequence, json!({"type":"key","code":65,"down":true})))
                    .unwrap()
                    .is_none()
            );
        }
        let rejected = worker
            .enqueue(batch(10, json!({"type":"text","text":"retry","id":2})))
            .unwrap()
            .unwrap();
        assert_eq!(rejected[0]["error"], "remote_input_full");
        assert_eq!(rejected[0]["id"], 2);
        for _ in 0..9 {
            let reply = tokio::time::timeout(Duration::from_secs(2), received.recv())
                .await
                .unwrap()
                .unwrap();
            assert_eq!(
                reply.value().unwrap()[0]["error"],
                "remote_input_interrupted"
            );
        }
        worker
            .enqueue(batch(11, json!({"type":"move","x":10,"y":20})))
            .unwrap();
        let reply = tokio::time::timeout(Duration::from_secs(2), received.recv())
            .await
            .unwrap()
            .unwrap();
        assert!(reply.value().unwrap()[0]["error"].is_null());
        assert_eq!(options.applied.lock().unwrap().len(), 1);
        assert!(!gate.stop.is_cancelled());
        gate.stop.cancel();
        worker.join().await;
    }
}
