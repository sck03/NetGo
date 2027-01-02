//! Presentation and input loop; setup and cleanup live with the reservation.
use super::*;

impl Viewer {
    pub fn new(options: Arc<dyn Controller>, mode: ViewerMode) -> Result<Arc<Self>> {
        Self::with_access(options, mode, &[])
    }

    /// The caller owns the original input. This copy is consumed once, on connect.
    pub fn with_access(
        options: Arc<dyn Controller>,
        mode: ViewerMode,
        password: &[u8],
    ) -> Result<Arc<Self>> {
        if password.len() > crate::remote::device::MAX_ACCESS_PASSWORD_BYTES {
            return Err(Error::Invalid("remote_password_too_long"));
        }
        if !password.is_empty()
            && (!matches!(mode, ViewerMode::Direct { .. })
                || std::str::from_utf8(password).is_err())
        {
            return Err(Error::Invalid("remote_invalid_options"));
        }
        if !capabilities_valid(options.capabilities()) {
            return Err(Error::Invalid("remote_invalid_options"));
        }
        let stop = CancellationToken::new();
        let gate = Gate::new(stop.clone());
        Ok(Arc::new(Self {
            options,
            access: Mutex::new(
                (!password.is_empty()).then(|| zeroize::Zeroizing::new(password.to_vec())),
            ),
            feedback: Mutex::default(),
            mode,
            stop,
            running: AtomicBool::new(false),
            jobs: Arc::new(Jobs::default()),
            configure: Mutex::default(),
            commands: tokio::sync::Notify::new(),
            gate,
        }))
    }
    pub fn command(&self, command: ViewerCommand) -> Result<()> {
        command.validate()?;
        if !self.gate.allows(command.required()) {
            return Err(Error::Forbidden);
        }
        if let ViewerCommand::Configure(config) = command {
            let mut pending = self.configure.lock().map_err(|_| Error::Cancelled)?;
            if pending.is_some() {
                return Err(Error::Capacity("remote_command_busy"));
            }
            *pending = Some(config);
            drop(pending);
        } else {
            self.jobs.submit(command)?;
        }
        self.commands.notify_one();
        Ok(())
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
        let mut reservation = Reservation::new(self.options.as_ref());
        let (connection, authorization, input_clock, format) = tokio::select! {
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
            let mut old = initial.session;
            monitor = Some(Monitor::start(move || {
                let requested_at = crate::clock::millis();
                let fresh: Authorization = serde_json::from_value(options.control(
                    "POST",
                    &format!("/netgo/v5/remote/sessions/{}/renew", old.id),
                    Some(json!({"sequence":old.sequence})),
                    "",
                )?)?;
                if fresh.session.id != old.id
                    || fresh.session.binding != old.binding
                    || fresh.session.state != RemotePhase::Active
                    || fresh.session.sequence <= old.sequence
                    || fresh.session.capabilities & !old.capabilities != 0
                {
                    return Err(Error::Forbidden);
                }
                let until = deadline(&fresh, requested_at)?;
                old = fresh.session;
                Ok(Some((old.capabilities, until, fresh.ticket, old.sequence)))
            }));
        }
        let input_signal = self.options.input().signal();
        let mut ticker = tokio::time::interval(Duration::from_millis(100));
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let mut last_rx = crate::clock::millis();
        let mut playback = playback::Playback::new(last_rx, format);
        let mut input = ControllerInput::new(input_clock, last_rx);
        let result = async {
            loop {
                tokio::select! {
                    _ = self.stop.cancelled() => break Ok(()),
                    _ = self.commands.notified() => {
                        self.dispatch_commands(&commands_tx, &channels).await?;
                    },
                    _ = input_signal.notified() => {
                        if self.gate.allows(CAP_INPUT) {
                            input.send(self, &channels, crate::clock::millis()).await?;
                        }
                    },
                    update = Monitor::next(&mut monitor) => match update.ok_or(Error::Cancelled)? {
                        Ok((caps, until, ticket, sequence)) => {
                            self.restrict(caps, until)?;
                            channels.send_control(Message::json(wire::RENEW, &json!({
                                "ticket": ticket, "sequence": sequence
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
                            wire::FRAGMENT => playback.enqueue(&message.body, &channels.urgent, last_rx)?,
                            wire::AUDIO => self.audio(message.body),
                            wire::RESPONSE | wire::FILE_DATA => rpc.complete(TransferPacket::response(message)?)?,
                            wire::INPUT_RESULT => self.receipts(&message.value()?)?,
                            wire::SETTINGS => {
                                let mut value = message.value()?;
                                if value["action"] == "session.settings" {
                                    let mut settings: PictureSettings = serde_json::from_value(value)?;
                                    settings.validate()?;
                                    picture::restrict(&mut settings, self.gate.allows(CAP_INPUT));
                                    value = picture::event(settings)?;
                                } else if value["action"] != "session.configure" || !value["error"].is_string() {
                                    return Err(Error::Protocol);
                                }
                                self.options.event(&value);
                            }
                            wire::PING => input.pong(&message.body, last_rx)?,
                            wire::PERMISSIONS => {
                                let caps = u32::from_be_bytes(message.body.try_into().map_err(|_|Error::Protocol)?);
                                self.restrict(caps, self.gate.deadline.load(Ordering::Acquire))?;
                            }
                            wire::ACCEPTED => {
                                let value = message.value()?;
                                let next = VideoFormat::from_message(&value)?;
                                if !playback.accepts_codec(next.codec) { return Err(Error::Protocol); }
                                if playback.awaiting_fallback(next.codec) {
                                    // A previously queued size update may precede the
                                    // ordered H.264 transition. Keep waiting for it.
                                    self.restrict(capabilities(&value)?, self.gate.deadline.load(Ordering::Acquire))?;
                                } else {
                                    match self.update_format(&value, next.codec) {
                                        Ok(format) => playback.reconfigure(format),
                                        Err(Error::Unavailable("remote_decoder_failed" | "remote_decoder_unavailable")) => {
                                            playback.reconfigure(next);
                                            playback.decoder_failed(self.options.as_ref(), &channels.urgent,
                                                self.gate.caps.load(Ordering::Acquire), last_rx)?;
                                        }
                                        Err(error) => return Err(error),
                                    }
                                }
                            }
                            wire::CLOSE => break lifecycle::closed(&message),
                            _ => break Err(Error::Invalid("remote_unexpected_message")),
                        }
                    },
                    _ = playback.ready() => {
                        if !self.gate.allows(CAP_VIEW) { break Err(Error::Cancelled); }
                        playback.decode(self.options.as_ref(), &channels, self.gate.caps.load(Ordering::Acquire))?;
                    },
                    _ = ticker.tick() => {
                        self.options.check_active()?;
                        if !self.gate.allows(CAP_VIEW) { break Err(Error::Cancelled); }
                        let now = crate::clock::millis();
                        if now.saturating_sub(last_rx) > 15000 { break Err(Error::Unavailable("remote_heartbeat_timeout")); }
                        self.options.tick();
                        if self.gate.allows(CAP_INPUT) { input.send(self, &channels, now).await?; }
                        input.heartbeat(&channels, now);
                        playback.tick(self.options.as_ref(), &channels, now, input.rtt)?;
                        self.dispatch_commands(&commands_tx, &channels).await?;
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
        let reason = result
            .as_ref()
            .err()
            .filter(|error| !matches!(error, Error::Cancelled))
            .map(lifecycle::status);
        self.gate.set(0, 0);
        drop(commands_tx);
        self.stop.cancel();
        channels.stop_with_reason(reason).await;
        drop(events_rx);
        let _ = tokio::task::block_in_place(|| worker.join());
        drop(monitor);

        self.jobs.clear();
        result
    }

    async fn dispatch_commands(
        &self,
        commands: &std::sync::mpsc::SyncSender<Job>,
        channels: &Channels,
    ) -> Result<()> {
        self.jobs.dispatch(commands, self.options.as_ref())?;
        let config = self.configure.lock().map_err(|_| Error::Cancelled)?.take();
        if let Some(config) = config {
            if self.gate.allows(picture::required(config)) {
                channels
                    .send_control(Message::json(wire::CONFIGURE, &json!(config))?)
                    .await?;
            } else {
                self.options.event(&picture::failure(&Error::Forbidden));
            }
        }
        Ok(())
    }

    fn audio(&self, bytes: Vec<u8>) {
        if self.gate.allows(CAP_AUDIO)
            && !bytes.is_empty()
            && bytes.len() <= MAX_PCM
            && bytes.len().is_multiple_of(4)
        {
            tokio::task::block_in_place(|| self.options.audio(bytes));
        }
    }

    // A change to permissions can cross a queued format update. Intersect both
    // with the live grant and keep the decoder and picture intact on permission loss.
    fn restrict(&self, caps: u32, until: u64) -> Result<()> {
        if !capabilities_valid(caps) {
            return Err(Error::Protocol);
        }
        if self.gate.renew(caps, until)? {
            let effective = self.gate.caps.load(Ordering::Acquire);
            if effective & CAP_INPUT == 0 {
                self.options.input().clear();
                *self.feedback.lock().map_err(|_| Error::Cancelled)? =
                    input::InputFeedback::default();
            }
            self.jobs.restrict(effective)?;
            self.options
                .event(&json!({"action":"session.permissions","capabilities":effective}));
        }
        Ok(())
    }

    fn update_format(&self, value: &Value, codec: Codec) -> Result<VideoFormat> {
        let format = VideoFormat::from_message(value)?;
        if format.codec != codec {
            return Err(Error::Protocol);
        }
        self.restrict(
            capabilities(value)?,
            self.gate.deadline.load(Ordering::Acquire),
        )?;
        let caps = self.gate.caps.load(Ordering::Acquire);
        // Only this ordered marker identifies the decoder which can publish
        // the requested display. SETTINGS can overtake old video fragments.
        if let Some(id) = value["display"].as_u64() {
            self.options
                .event(&json!({"action":"session.display","display":id}));
        }
        tokio::task::block_in_place(|| {
            self.options
                .format(format.width, format.height, format.fps, caps, codec)
        })?;
        Ok(format)
    }

    /// Local backpressure and remote failures share one ledger. An unrelated
    /// successful receipt cannot erase a rejected click or text submission.
    pub fn input_rejected(&self, kind: &'static str, error: &Error) {
        if self.gate.allows(CAP_INPUT)
            && let Ok(mut feedback) = self.feedback.lock()
            && feedback.update(&json!({"action":"input","type":kind,"error":error.to_string()}))
        {
            let snapshot = feedback.clone();
            drop(feedback);
            self.options.feedback(&snapshot);
        }
    }

    fn receipts(&self, value: &Value) -> Result<()> {
        let events = value.as_array().ok_or(Error::Protocol)?;
        let mut changed = false;
        let mut feedback = self.feedback.lock().map_err(|_| Error::Cancelled)?;
        for event in events {
            if event["action"] != "input" || event["done"] != true {
                return Err(Error::Protocol);
            }
            if self.gate.allows(CAP_INPUT) {
                changed |= feedback.update(event);
            }
        }
        let snapshot = changed.then(|| feedback.clone());
        drop(feedback);
        if let Some(snapshot) = snapshot {
            self.options.feedback(&snapshot);
        }
        for event in events {
            self.options.event(event);
        }
        Ok(())
    }
}

/// Translate deadlines into the host's monotonic clock, without using wall time.
pub(super) struct InputClock {
    host: u64,
    local: u64,
}

impl InputClock {
    pub(super) fn new(host: u64, local: u64) -> Self {
        Self { host, local }
    }

    fn host_now(&self, now: u64) -> u64 {
        self.host.saturating_add(now.saturating_sub(self.local))
    }
}

struct ControllerInput {
    clock: InputClock,
    sequence: u64,
    ping: u8,
    sent: BTreeMap<u8, u64>,
    heartbeat: u64,
    rtt: i64,
}

impl ControllerInput {
    fn new(clock: InputClock, now: u64) -> Self {
        Self {
            clock,
            sequence: 0,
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
            self.clock = InputClock::new(host, now);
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
        let events = match viewer.options.input().take()? {
            None => return Ok(()),
            Some(input::Submission::Receipts(reports)) => return viewer.receipts(&reports.into()),
            Some(input::Submission::Events(events)) => events,
        };
        if events == [RemoteInput::Release] {
            return channels
                .send_control(Message {
                    kind: wire::INPUT_RELEASE,
                    body: vec![],
                })
                .await;
        }
        self.sequence += 1;
        let packet = input::Packet {
            sequence: self.sequence,
            deadline_ms: self
                .clock
                .host_now(now)
                .saturating_add(input_budget(&events)),
            events,
        };
        channels
            .send_control(Message::json(wire::INPUT, &packet)?)
            .await
    }
}

fn input_budget(events: &[RemoteInput]) -> u64 {
    // Text injection yields every 16 Unicode scalars. Budget the whole batch,
    // including separate short texts, rather than timing every batch as a key.
    let slices: u64 = events
        .iter()
        .filter_map(|event| match event {
            RemoteInput::Text { text, .. } => Some(text),
            _ => None,
        })
        .map(|text| text.chars().count().div_ceil(16) as u64)
        .sum();
    1000 + slices * 4
}

#[cfg(test)]
mod input_budget_tests {
    use super::*;

    #[test]
    fn text_budget_covers_unicode_and_every_event_in_a_batch() {
        let text = RemoteInput::Text {
            text: "a".repeat(input::TEXT_LIMIT).into(),
            id: None,
        };
        assert_eq!(input_budget(std::slice::from_ref(&text)), 3048);
        assert_eq!(input_budget(&[text.clone(), text]), 5096);
        assert_eq!(
            input_budget(&[RemoteInput::Text {
                text: "😀".repeat(16).into(),
                id: None
            }]),
            1004
        );
        assert_eq!(
            input_budget(&[RemoteInput::Key {
                code: 65,
                down: true,
                extended: false
            }]),
            1000
        );
    }
}
