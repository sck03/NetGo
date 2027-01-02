//! Ordered, bounded input execution independent of capture and heartbeat handling.
use super::*;
use tokio::sync::Notify;

struct Batch {
    packet: input::Packet,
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
                        if !release_held(options.as_ref(), &gate, &replies) { break; }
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
                        _ = release.notified() => {
                            if !release_held(options.as_ref(), &gate, &replies) { break; }
                        },
                        permit = replies.reserve() => {
                            if let Ok(permit) = permit { permit.send(message); }
                            else { gate.stop.cancel(); }
                            break;
                        }
                    }
                }
            }
            let _ = tokio::task::block_in_place(|| options.release());
        });
        Self {
            queue,
            generation,
            wake,
            task,
            sequence: 0,
        }
    }

    pub(super) fn enqueue(
        &mut self,
        packet: input::Packet,
        interrupted: bool,
    ) -> Result<Option<Value>> {
        if packet.sequence <= self.sequence {
            return Err(Error::Invalid("remote_invalid_input"));
        }
        self.sequence = packet.sequence;
        // Configuration rejects execution, but still consumes the sequence so
        // a rejected batch cannot be replayed after the capture change completes.
        if interrupted {
            return Ok(Some(
                packet
                    .events
                    .iter()
                    .map(input::interrupted)
                    .collect::<Vec<_>>()
                    .into(),
            ));
        }
        match self.queue.try_send(Batch {
            packet,
            generation: self.generation.load(Ordering::Acquire),
        }) {
            Ok(()) => Ok(None),
            Err(mpsc::error::TrySendError::Full(batch)) => {
                // A dropped batch may contain the only key-up. Invalidate queued
                // presses and release held input while keeping the video session.
                self.release();
                Ok(Some(
                    batch
                        .packet
                        .events
                        .iter()
                        .map(|event| {
                            let mut receipt = input::receipt(event, Some("remote_input_full"));
                            if matches!(event, RemoteInput::Text { .. }) {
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

fn release_held(options: &dyn Sharer, gate: &Gate, replies: &mpsc::Sender<Message>) -> bool {
    if tokio::task::block_in_place(|| options.release()).is_ok() {
        return true;
    }
    // An injector which could not release ownership must not accept a new press.
    let receipt = input::receipt(&RemoteInput::Release, Some("remote_input_unavailable"));
    if let Ok(message) = Message::json(wire::INPUT_RESULT, &json!([receipt])) {
        let _ = replies.try_send(message);
    }
    options.status("remote_input_unavailable");
    gate.stop.cancel();
    false
}

async fn apply(
    options: &dyn Sharer,
    gate: &Arc<Gate>,
    batch: Batch,
    generation: Arc<AtomicU64>,
) -> Value {
    let expires = batch.packet.deadline_ms;
    let current_gate = gate.clone();
    let allowed: Allowed = Arc::new(move || {
        current_gate.allows(CAP_INPUT)
            && generation.load(Ordering::Acquire) == batch.generation
            && crate::clock::millis() < expires
    });
    let events = &batch.packet.events;
    let mut group = None;
    let mut next_group = 0;
    let mut receipts = Vec::with_capacity(events.len());
    let mut failure = None;
    for (index, event) in events.iter().enumerate() {
        if let Some(code) = failure {
            let mut receipt = input::receipt(event, Some(code));
            receipt["skipped"] = true.into();
            if matches!(event, RemoteInput::Text { .. }) {
                receipt["processed"] = 0.into();
            }
            receipts.push(receipt);
            continue;
        }
        // Text yields between slices. Group the contiguous keys and pointer
        // actions on either side without crossing that scheduling boundary.
        if index == next_group {
            let count = events[index..]
                .iter()
                .take_while(|event| !matches!(event, RemoteInput::Text { .. }))
                .count();
            next_group = index + count.max(1);
            group = (count > 1 && allowed()).then(|| {
                tokio::task::block_in_place(|| {
                    options.apply_group(&events[index..next_group], allowed.clone())
                })
                .into_iter()
            });
        }
        let mut started = false;
        let mut ignored = false;
        let error = loop {
            let result = if let Some(group) = &mut group {
                // The media owner already checked each event. Cancellation
                // after injection must not rewrite an earlier receipt.
                group.next().unwrap_or(Err(Error::Protocol))
            } else if allowed() {
                started = true;
                tokio::task::block_in_place(|| options.apply(event, allowed.clone()))
            } else {
                break Some("remote_input_interrupted");
            };
            match result {
                Ok(InputOutcome::Applied) => break None,
                Ok(InputOutcome::Ignored) => {
                    ignored = true;
                    break None;
                }
                Ok(InputOutcome::Pending) if group.is_none() => {
                    tokio::time::sleep(Duration::from_millis(2)).await
                }
                Ok(InputOutcome::Pending) => break Some("remote_input_interrupted"),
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
        let processed = if let RemoteInput::Text { text, .. } = event {
            if error.is_none() {
                Some(text.chars().count())
            } else if !started {
                Some(0)
            } else {
                tokio::task::block_in_place(|| options.input_progress())
            }
        } else {
            None
        };
        if error.is_some() {
            // Abort the dependent tail (move + click, shortcut, etc.) and
            // release every held key even if the skipped tail contained ups.
            failure = error;
            if tokio::task::block_in_place(|| options.release()).is_err() {
                options.status("remote_input_unavailable");
                gate.stop.cancel();
            }
        }
        let mut receipt = input::receipt(event, error);
        if ignored {
            receipt["ignored"] = true.into();
        }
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

    fn packet(sequence: u64, events: Value) -> input::Packet {
        let encoded = serde_json::to_vec(
            &json!({"sequence":sequence, "deadline_ms":u64::MAX,"events":events}),
        )
        .unwrap();
        input::Packet::decode(&encoded).unwrap()
    }

    #[derive(Default)]
    struct SlowInput {
        started: Notify,
        applied: Mutex<Vec<Value>>,
        released: AtomicU32,
        input_error: Option<&'static str>,
        attempts: AtomicU32,
        groups: AtomicU32,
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
        fn apply(
            &self,
            event: &netgo_domain::RemoteInput,
            allowed: Allowed,
        ) -> Result<netgo_domain::InputOutcome> {
            self.attempts.fetch_add(1, Ordering::Relaxed);
            if let Some(code) = self.input_error {
                return Err(Error::Unavailable(code));
            }
            if matches!(event, RemoteInput::Text { text, .. } if text.as_ref() == "slow") {
                self.started.notify_one();
                return Ok(InputOutcome::Pending);
            }
            if allowed() {
                self.applied
                    .lock()
                    .unwrap()
                    .push(serde_json::to_value(event).unwrap());
            }
            Ok(InputOutcome::Applied)
        }
        fn apply_group(
            &self,
            events: &[RemoteInput],
            allowed: Allowed,
        ) -> Vec<Result<InputOutcome>> {
            self.groups.fetch_add(1, Ordering::Relaxed);
            netgo_domain::input::apply_group(events, &*allowed, |event| {
                self.apply(event, allowed.clone())
            })
        }
        fn release(&self) -> Result<()> {
            self.released.fetch_add(1, Ordering::Relaxed);
            Ok(())
        }
        fn clipboard(&self, _: Option<&str>, _: Allowed) -> Result<String> {
            Err(Error::Protocol)
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn mixed_input_groups_keep_text_and_receipts_in_order() {
        let options = SlowInput::default();
        let gate = Gate::new(CancellationToken::new());
        gate.set(CAP_VIEW | CAP_INPUT, u64::MAX);
        let events = json!([
            {"type":"move", "x":5, "y":4},
            {"type":"button", "button":1,"down":true},
            {"type":"button", "button":1,"down":false},
            {"type":"text", "id":7, "text":"文字"},
            {"type":"key","code":13,"down":true},
            {"type":"key","code":13,"down":false}
        ]);
        let batch = Batch {
            packet: packet(1, events.clone()),
            generation: 0,
        };
        let result = apply(&options, &gate, batch, Arc::new(AtomicU64::new(0))).await;
        assert_eq!(options.groups.load(Ordering::Relaxed), 2);
        assert_eq!(result.as_array().unwrap().len(), 6);
        assert_eq!(result[3]["id"], 7);
        assert_eq!(result[3]["processed"], 2);
        assert_eq!(options.attempts.load(Ordering::Relaxed), 6);
        for (got, expected) in options
            .applied
            .lock()
            .unwrap()
            .iter()
            .zip(events.as_array().unwrap())
        {
            assert_eq!(got["type"], expected["type"]);
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn failed_position_or_modifier_cancels_only_its_dependent_tail() {
        for events in [
            json!([{"type":"move","x":20,"y":50},{"type":"button","button":1,"down":true},{"type":"button","button":1,"down":false}]),
            json!([{"type":"key","code":162,"down":true},{"type":"key","code":67,"down":true},{"type":"text","text":"c","id":7}]),
        ] {
            let options = SlowInput {
                input_error: Some("remote_input_denied"),
                ..Default::default()
            };
            let gate = Gate::new(CancellationToken::new());
            gate.set(CAP_VIEW | CAP_INPUT, u64::MAX);
            let batch = Batch {
                packet: packet(1, events),
                generation: 0,
            };
            let results = apply(&options, &gate, batch, Arc::new(AtomicU64::new(0))).await;
            assert_eq!(options.attempts.load(Ordering::Relaxed), 1);
            assert_eq!(options.released.load(Ordering::Relaxed), 1);
            assert_eq!(results[1]["skipped"], true);
            assert_eq!(results[2]["error"], "remote_input_denied");
            if results[2]["type"] == "text" {
                assert_eq!(results[2]["processed"], 0);
            }
            assert!(!gate.stop.is_cancelled());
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
                .enqueue(
                    packet(1, json!([{"type": "key", "code": 65, "down": true}])),
                    false,
                )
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
        let batch = |sequence, event: Value| packet(sequence, json!([event]));
        worker
            .enqueue(batch(1, json!({"type":"text","text":"slow","id":1})), false)
            .unwrap();
        tokio::time::timeout(Duration::from_secs(2), options.started.notified())
            .await
            .unwrap();
        worker
            .enqueue(batch(2, json!({"type":"key","code":65,"down":true})), false)
            .unwrap();
        worker.release();
        worker
            .enqueue(batch(3, json!({"type":"move","x":10,"y":20})), false)
            .unwrap();
        assert!(
            worker
                .enqueue(batch(3, json!({"type":"move","x":1,"y":2})), false)
                .is_err()
        );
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
        let batch = |sequence, event: Value| packet(sequence, json!([event]));
        worker
            .enqueue(batch(1, json!({"type":"text","text":"slow","id":1})), false)
            .unwrap();
        tokio::time::timeout(Duration::from_secs(2), options.started.notified())
            .await
            .unwrap();
        for sequence in 2..=9 {
            assert!(
                worker
                    .enqueue(
                        batch(sequence, json!({"type":"key","code":65,"down":true})),
                        false,
                    )
                    .unwrap()
                    .is_none()
            );
        }
        let rejected = worker
            .enqueue(
                batch(10, json!({"type":"text","text":"retry","id":2})),
                false,
            )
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
            .enqueue(batch(11, json!({"type":"move","x":10,"y":20})), false)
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
