//! Presentation and input loop; setup and cleanup live with the reservation.
use super::*;

impl Viewer {
    pub fn new(options: ClientOptions, mode: ViewerMode) -> Result<Arc<Self>> {
        if !capabilities_valid(options.capabilities)
            || options.format.is_none()
            || options.video.is_none()
        {
            return Err(Error::Invalid("remote_invalid_options"));
        }
        let stop = CancellationToken::new();
        let gate = Gate::new(stop.clone());
        Ok(Arc::new(Self {
            options: Arc::new(options),
            mode,
            stop,
            running: AtomicBool::new(false),
            jobs: Arc::new(Jobs::default()),
            gate,
        }))
    }
    pub fn command(&self, value: Value) -> Result<()> {
        if !files::command_valid(&value) {
            return Err(Error::Invalid("remote_invalid_command"));
        }
        let action = value["action"].as_str().unwrap_or("");
        let required = request_capability(action);
        if !self.gate.allows(required) {
            return Err(Error::Forbidden);
        }

        self.jobs.submit(value)
    }
    pub async fn run(self: &Arc<Self>) -> Result<()> {
        if self.running.swap(true, Ordering::AcqRel) {
            return Err(Error::Conflict);
        }
        let result = self.run_inner().await;
        self.gate.set(0, 0);
        self.stop.cancel();
        self.running.store(false, Ordering::Release);

        self.options.status(match &result {
            Ok(()) => "remote_disconnected",
            Err(error) => lifecycle::status(error),
        });
        result
    }

    async fn run_inner(self: &Arc<Self>) -> Result<()> {
        let mut reservation = Reservation::viewer(&self.options);
        let (connection, authorization, input_clock) = tokio::select! {
            _ = self.stop.cancelled() => return Ok(()),
            ready = self.establish(&mut reservation) => ready?,
        };
        self.options.status("remote_connected");
        let output_gate = self.gate.clone();
        let mut channels = Channels::authorized(
            connection.stream,
            Arc::new(move |message| message_allowed(&output_gate, message)),
        );
        let rpc = Rpc::new(&channels, self.gate.clone());
        let (events_tx, mut events_rx) = mpsc::channel(32);

        let jobs = self.jobs.clone();
        let (commands_tx, commands_rx) = std::sync::mpsc::sync_channel(8);
        let file_rpc = rpc.clone();
        let worker =
            std::thread::spawn(move || viewer_files(file_rpc, jobs, commands_rx, events_tx));
        let mut monitor = None;
        if let Some(initial) = authorization {
            let options = self.options.clone();
            let mut old = initial;
            monitor = Some(Monitor::start(move || {
                let fresh: Authorization = serde_json::from_value(control(
                    options.control,
                    options.context,
                    "POST",
                    &format!("/netgo/v3/remote/sessions/{}/renew", old.session.id),
                    Some(json!({"sequence":old.session.sequence})),
                    "",
                )?)?;
                if fresh.session.id != old.session.id
                    || fresh.session.capabilities & !old.session.capabilities != 0
                {
                    return Err(Error::Forbidden);
                }
                old = fresh.clone();
                Ok(Some(fresh))
            }));
        }
        let mut ticker = tokio::time::interval(Duration::from_millis(20));
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let mut last_rx = crate::clock::millis();
        let mut playback = playback::Playback::new(last_rx);
        let mut input = ControllerInput::new(input_clock, last_rx);
        let result = async {
            loop {
                tokio::select! {
                    _ = self.stop.cancelled() => break Ok(()),
                    update = Monitor::next(&mut monitor) => match update.ok_or(Error::Cancelled)? {
                        Ok(fresh) => {
                            self.gate.renew(fresh.session.capabilities, deadline(&fresh)?)?;
                            channels.send_control(Message::json(wire::RENEW, &json!({
                                "ticket": fresh.ticket, "sequence": fresh.session.sequence
                            }))?).await?;
                        }
                        Err(Error::Unauthorized | Error::Forbidden | Error::NotFound) => break Err(Error::Forbidden),
                        Err(_) => {}
                    },
                    event = events_rx.recv() => self.options.event(&event.ok_or(Error::Cancelled)?),
                    incoming = channels.incoming.recv() => {
                        let message = incoming.ok_or(Error::Cancelled)??;
                        last_rx = crate::clock::millis();
                        match message.kind {
                            wire::VIDEO | wire::FRAGMENT => playback.enqueue(message, &channels, last_rx)?,
                            wire::AUDIO => self.audio(&message.body),
                            wire::RESPONSE | wire::FILE_DATA => rpc.complete(TransferPacket::response(message)?)?,
                            wire::INPUT_RESULT => self.receipts(&message.value()?)?,
                            wire::PING => input.pong(&message.body, last_rx)?,
                            wire::ACCEPTED => {
                                self.update_format(&message.value()?)?;
                                playback.reset();
                            }
                            wire::CLOSE => break Ok(()),
                            _ => break Err(Error::Invalid("remote_unexpected_message")),
                        }
                    },
                    _ = std::future::ready(()), if playback.ready() => {
                        if !self.gate.allows(CAP_VIEW) { break Err(Error::Cancelled); }
                        playback.decode(&self.options, &channels)?;
                    },
                    _ = ticker.tick() => {
                        if !self.options.active() || !self.gate.allows(CAP_VIEW) { break Err(Error::Cancelled); }
                        let now = crate::clock::millis();
                        if now.saturating_sub(last_rx) > 15000 { break Err(Error::Unavailable("remote_heartbeat_timeout")); }
                        if let Some(tick) = self.options.tick { unsafe { tick(self.options.context) }; }
                        if self.gate.allows(CAP_INPUT) { input.send(self, &channels, now).await?; }
                        input.heartbeat(&channels, now);
                        playback.tick(&self.options, now, input.rtt);
                        self.jobs.dispatch(&commands_tx, &self.options)?;
                    }
                }
            }
        }.await;

        // A simultaneous timer or peer notification must not turn a user stop into failure.
        let result = if self.stop.is_cancelled() {
            Ok(())
        } else {
            result
        };
        self.gate.set(0, 0);
        drop(commands_tx);
        self.stop.cancel();
        channels.stop().await;
        drop(events_rx);
        let _ = tokio::task::block_in_place(|| worker.join());
        drop(monitor);

        self.jobs.clear();
        result
    }

    fn audio(&self, bytes: &[u8]) {
        if self.gate.allows(CAP_AUDIO)
            && bytes.len() <= 3840
            && bytes.len().is_multiple_of(4)
            && let Some(audio) = self.options.audio
        {
            tokio::task::block_in_place(|| unsafe {
                audio(self.options.context, bytes.as_ptr(), bytes.len())
            });
        }
    }

    fn update_format(&self, value: &Value) -> Result<()> {
        let caps = capabilities(value)?;
        if caps & !self.gate.caps.load(Ordering::Acquire) != 0 {
            return Err(Error::Protocol);
        }
        let (w, h, fps) = video_dimensions(value)?;
        let status = tokio::task::block_in_place(|| unsafe {
            self.options.format.expect("validated")(self.options.context, w, h, fps, caps)
        });
        if status != 0 {
            return Err(Error::Unavailable("remote_decoder_unavailable"));
        }
        self.gate.caps.store(caps, Ordering::Release);
        Ok(())
    }

    fn receipts(&self, value: &Value) -> Result<()> {
        let events = value.as_array().ok_or(Error::Protocol)?;
        for event in events {
            if event["action"] != "input" || event["done"] != true {
                return Err(Error::Protocol);
            }
            self.options.event(event);
        }
        Ok(())
    }
}

/// Translate deadlines into the host's monotonic clock, without using wall time.
struct ControllerInput {
    clock: (u64, u64),
    sequence: u64,
    buffer: Vec<u8>,
    ping: u8,
    sent: BTreeMap<u8, u64>,
    heartbeat: u64,
    rtt: i64,
}

impl ControllerInput {
    fn new(host: u64, now: u64) -> Self {
        Self {
            clock: (host, now),
            sequence: 0,
            buffer: vec![],
            ping: 0,
            sent: BTreeMap::new(),
            heartbeat: now,
            rtt: -1,
        }
    }

    fn pong(&mut self, body: &[u8], now: u64) -> Result<()> {
        let [id, timestamp @ ..] = body else {
            return Err(Error::Protocol);
        };
        let host = u64::from_be_bytes(timestamp.try_into().map_err(|_| Error::Protocol)?);
        if let Some(at) = self.sent.remove(id) {
            self.rtt = now.saturating_sub(at) as i64;
            self.clock = (host, now);
        }
        Ok(())
    }

    fn heartbeat(&mut self, channels: &Channels, now: u64) {
        if now.saturating_sub(self.heartbeat) < 3000 {
            return;
        }
        self.sent.retain(|_, at| now.saturating_sub(*at) < 15000);
        self.ping = self.ping.wrapping_add(1);
        if channels
            .urgent
            .try_send(Message {
                kind: wire::PING,
                body: vec![self.ping],
            })
            .is_ok()
        {
            self.sent.insert(self.ping, now);
        }
        self.heartbeat = now;
    }

    async fn send(&mut self, viewer: &Viewer, channels: &Channels, now: u64) -> Result<()> {
        let Some(input) = viewer.options.input else {
            return Ok(());
        };
        self.buffer.resize(input::BATCH_LIMIT, 0);
        let mut length = 0;
        let result = unsafe {
            input(
                viewer.options.context,
                self.buffer.as_mut_ptr().cast(),
                self.buffer.len(),
                &mut length,
            )
        };
        if result != 0 || length > self.buffer.len() {
            return Err(Error::Invalid("remote_invalid_input"));
        }
        if length == 0 {
            return Ok(());
        }
        let events: Value = serde_json::from_slice(&self.buffer[..length])
            .map_err(|_| Error::Invalid("remote_invalid_input"))?;
        if !input::valid_batch(&events) {
            return viewer.receipts(&events);
        }
        if events
            .as_array()
            .is_some_and(|v| v.len() == 1 && v[0]["type"] == "release")
        {
            return channels
                .send_control(Message {
                    kind: wire::INPUT_RELEASE,
                    body: vec![],
                })
                .await;
        }
        self.sequence += 1;
        let host_now = self
            .clock
            .0
            .saturating_add(now.saturating_sub(self.clock.1));
        let message = Message::json(
            wire::INPUT,
            &json!({
                "sequence":self.sequence, "deadline_ms":host_now.saturating_add(1000), "events":events
            }),
        )?;
        channels.send_control(message).await
    }
}
