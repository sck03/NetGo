//! A single capture owner. Only explicit shutdown can interrupt an accepted handshake.
use super::*;

const HOST_PATH: &str = "/netgo/v5/remote/host";

struct SiteRegistration {
    options: Arc<dyn Sharer>,
    identity: Value,
}

impl SiteRegistration {
    fn monitor(&self) -> Monitor<()> {
        let options = self.options.clone();
        let identity = self.identity.clone();
        Monitor::start(move || {
            options
                .control(
                    "POST",
                    "/netgo/v5/remote/host/heartbeat",
                    Some(identity.clone()),
                    "",
                )
                .map(|_| None)
        })
    }
}

impl Drop for SiteRegistration {
    fn drop(&mut self) {
        // If the site is already unreachable, the heartbeat timeout still applies.
        let _ = self
            .options
            .control("DELETE", HOST_PATH, Some(self.identity.take()), "");
    }
}

impl Host {
    pub fn new(options: Arc<dyn Sharer>, mode: HostMode, directory: String) -> Result<Arc<Self>> {
        if let HostMode::Direct { endpoint, .. } = &mode
            && !crate::remote::device::direct_ip(endpoint.ip())
        {
            return Err(Error::Invalid("numeric_direct_address_required"));
        }
        if !capabilities_valid(options.capabilities()) {
            return Err(Error::Invalid("remote_invalid_options"));
        }
        Ok(Arc::new(Self {
            options,
            mode,
            stop: CancellationToken::new(),
            running: AtomicBool::new(false),
            directory,
        }))
    }
    pub async fn run(self: &Arc<Self>) -> Result<()> {
        if self.running.swap(true, Ordering::AcqRel) {
            return Err(Error::Conflict);
        }
        let result = self.run_inner().await;
        self.running.store(false, Ordering::Release);
        result
    }
    async fn run_inner(self: &Arc<Self>) -> Result<()> {
        let identity = match &self.mode {
            HostMode::Direct { identity, .. } => identity.clone(),
            _ => Identity::new(crypto::random_bytes::<32>()),
        };
        let boot = crypto::encode(&crypto::random_bytes::<16>());
        let (endpoint, site) = match &self.mode {
            HostMode::Direct { endpoint, .. } => (*endpoint, None),
            HostMode::Site { name, platform, .. } => {
                let context = self.options.control("CONTEXT", "", None, "")?;
                let ip = context["lease"]["ip"]
                    .as_str()
                    .ok_or(Error::Forbidden)?
                    .parse()
                    .map_err(|_| Error::Forbidden)?;
                let id = context["device_id"].as_str().ok_or(Error::Forbidden)?;
                (
                    std::net::SocketAddr::new(ip, 29990),
                    Some((id.to_owned(), name, platform)),
                )
            }
        };
        // Drop the heartbeat worker and listener before disabling this exact boot.
        let mut registration = None;
        let listener =
            Arc::new(wire::Listener::bind(endpoint, &identity.key, site.is_none()).await?);
        if let Some((id, name, platform)) = site {
            self.options.control(
                "PUT",
                HOST_PATH,
                Some(json!({
                    "id":id, "name":name, "platform":platform, "boot":boot,
                    "transport_key":identity.code.to_str().unwrap_or(""), "enabled":true,
                    "capabilities":self.options.capabilities(), "require_consent":!self.options.unattended(),
                    "port":listener.address()?.port(), "revision":1, "last_seen":now()
                })),
                "",
            )?;
            registration = Some(SiteRegistration {
                options: self.options.clone(),
                identity: json!({"id":id, "boot":boot}),
            });
        }
        let mut monitor = registration.as_ref().map(SiteRegistration::monitor);
        self.options.status("remote_host_ready");
        let mut ticker = tokio::time::interval(Duration::from_millis(100));
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            let accepting = listener.accept();
            tokio::pin!(accepting);
            let accepted = loop {
                tokio::select! {
                    _ = self.stop.cancelled() => return Ok(()),
                    update = Monitor::next(&mut monitor) => update.ok_or(Error::Cancelled)??,
                    _ = ticker.tick() => self.options.check_active()?,
                    connection = &mut accepting => break connection,
                }
            };
            let result = match accepted {
                Ok(connection) => {
                    // Consent may block in a native dialog. Keep a single independent
                    // responder and never race a second controller for capture.
                    let active = Arc::new(AtomicBool::new(false));
                    let mut busy = tokio::task::JoinSet::new();
                    if matches!(self.mode, HostMode::Direct { .. }) {
                        busy.spawn(report_busy(listener.clone(), active.clone()));
                    }
                    let result = self.session(connection, &boot, &active).await;
                    busy.shutdown().await;
                    result
                }
                Err(error) => {
                    // Avoid spinning on persistent listener errors.
                    tokio::time::sleep(Duration::from_millis(100)).await;
                    Err(error)
                }
            };
            if self.stop.is_cancelled() {
                return Ok(());
            }
            if let Err(error) = result {
                self.options.status(lifecycle::status(&error));
            }
            self.options.status("remote_host_ready");
        }
    }

    async fn session(
        &self,
        mut connection: wire::Connection,
        boot: &str,
        active: &AtomicBool,
    ) -> Result<()> {
        let mut reservation = Reservation::new(self.options.as_ref());
        let negotiated = tokio::select! {
            _ = self.stop.cancelled() => return Ok(()),
            outcome = self.authorize_peer(&mut connection, boot, &mut reservation) => outcome,
        };
        let (gate, mut auth, mut codec) = match negotiated {
            Ok(ready) => ready,
            Err(error) => {
                reservation.close();
                if matches!(
                    error,
                    Error::Unavailable(
                        "remote_consent_denied"
                            | "remote_consent_timeout"
                            | "remote_password_failed"
                            | "remote_password_limited"
                    )
                ) {
                    reject(&mut connection, &error).await;
                }
                return Err(error);
            }
        };
        let caps = gate.caps.load(Ordering::Acquire);
        if !gate.allows(CAP_VIEW) {
            return Err(Error::Forbidden);
        }
        let Ok((width, height, fps)) = tokio::task::block_in_place(|| {
            let opened = self.options.open(caps, codec);
            if opened.is_err() && codec == Codec::Av1 && gate.allows(CAP_VIEW) {
                self.options.close();
                codec = Codec::H264;
                return self.options.open(caps, codec);
            }
            opened
        }) else {
            tokio::task::block_in_place(|| self.options.close());
            reservation.reason = "capture_failed";
            reservation.close();
            let error = Error::Unavailable("remote_capture_unavailable");
            reject(&mut connection, &error).await;
            return Err(error);
        };
        let result = async {
            let format = VideoFormat::new(width, height, fps, codec)?;
            if !self.options.active() || !gate.allows(CAP_VIEW) {
                return Err(Error::Cancelled);
            }
            self.activate(&mut auth, &gate)?;
            active.store(true, Ordering::Release);
            reservation.reason = "host_closed";
            self.media_session(connection, gate.clone(), auth, format, boot)
                .await
        }
        .await;
        gate.set(0, 0);
        gate.stop.cancel();
        tokio::task::block_in_place(|| {
            if self.options.release().is_err() {
                self.options.status("remote_input_unavailable");
            }
            self.options.close();
        });
        result
    }

    async fn media_session(
        &self,
        mut connection: wire::Connection,
        gate: Arc<Gate>,
        mut auth: Option<Authorization>,
        mut format: VideoFormat,
        boot: &str,
    ) -> Result<()> {
        wire::send(
            &mut connection.stream,
            &format_message(format, &gate, None)?,
        )
        .await?;
        if format.codec == Codec::Av1 {
            // Successful discovery is not a guarantee of decoder startup.
            // Negotiate the single fallback before any media is queued.
            let ack = tokio::time::timeout(
                Duration::from_secs(5),
                wire::receive(&mut connection.stream),
            )
            .await
            .map_err(|_| Error::Unavailable("remote_handshake_timeout"))??;
            if ack.kind != wire::DECODER_READY || !gate.allows(CAP_VIEW) {
                return Err(Error::Protocol);
            }
            match ack.body.as_slice() {
                [1] => {}
                [0] => {
                    let (w, h, fps) = tokio::task::block_in_place(|| {
                        self.options.close();
                        self.options
                            .open(gate.caps.load(Ordering::Acquire), Codec::H264)
                    })?;
                    format = VideoFormat::new(w, h, fps, Codec::H264)?;
                    if !gate.allows(CAP_VIEW) {
                        return Err(Error::Cancelled);
                    }
                    wire::send(
                        &mut connection.stream,
                        &format_message(format, &gate, None)?,
                    )
                    .await?;
                }
                _ => return Err(Error::Protocol),
            }
        }
        let output_gate = gate.clone();
        let mut channels = Channels::authorized(
            connection.stream,
            Arc::new(move |message| message_allowed(&output_gate, message)),
        );
        let (commands, requests) =
            std::sync::mpsc::sync_channel::<TransferPacket>(transfers::WINDOW + 1);
        let options = self.options.clone();
        let worker_gate = gate.clone();
        let directory = self.directory.clone();
        let high = channels.urgent.clone();
        let bulk = channels.files.clone();
        let worker = std::thread::spawn(move || {
            host_commands(options, worker_gate, directory, requests, high, bulk)
        });
        let mut inputs = host_input::HostInput::start(
            self.options.clone(),
            gate.clone(),
            channels.urgent.clone(),
        );
        let mut monitor = None;
        if let Some(id) = auth.as_ref().map(|initial| initial.session.id.clone()) {
            let options = self.options.clone();
            monitor = Some(Monitor::start(move || {
                let requested_at = crate::clock::millis();
                let current: Authorization = serde_json::from_value(options.control(
                    "GET",
                    &format!("/netgo/v5/remote/sessions/{id}"),
                    None,
                    "",
                )?)?;
                let until = deadline(&current, requested_at)?;
                Ok(Some((current, until)))
            }));
        }
        let capture_signal = self.options.capture_signal();
        let period = if capture_signal.is_some() { 100 } else { 5 };
        let mut ticker = tokio::time::interval(Duration::from_millis(period));
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let mut scratch = Vec::new();
        let mut last_rx = crate::clock::millis();
        let mut needs_keyframe = true;
        let mut requested_at = None;
        let mut settings = None;
        let mut configuration: picture::Configuration = None;
        let mut automatic = false;
        let mut adaptive = picture::Adaptive::new(last_rx);
        let result = async {
            settings = picture::send(self.options.as_ref(), &gate, &channels).await?;
            loop {
                tokio::select! {
                    _ = gate.stop.cancelled() => break Ok(()),
                    configured = picture::completed(&mut configuration) => {
                        configuration = None;
                        match configured {
                            Ok(()) => {
                                settings = picture::send(self.options.as_ref(), &gate, &channels).await?;
                                needs_keyframe = true;
                            }
                            Err(error) if !automatic => {
                                channels.send_control(Message::json(wire::SETTINGS, &picture::failure(&error))?).await?;
                            }
                            Err(_) => {}
                        }
                        if !automatic { adaptive = picture::Adaptive::new(crate::clock::millis()); }
                    },
                    update = Monitor::next(&mut monitor) => match update.ok_or(Error::Cancelled)? {
                        Ok((fresh, until)) => {
                            let previous = auth.as_ref().ok_or(Error::Protocol)?;
                            if fresh.session.host_boot != boot || fresh.session.id != previous.session.id
                                || fresh.session.binding != previous.session.binding
                                || fresh.session.state != RemotePhase::Active
                                || fresh.session.sequence < previous.session.sequence
                                || fresh.session.capabilities & !previous.session.capabilities != 0 {
                                break Err(Error::Forbidden);
                            }
                            self.update_permissions(&gate, &inputs, &channels, &mut settings,
                                fresh.session.capabilities, until).await?;
                            auth = Some(fresh);
                        }
                        Err(Error::Unauthorized | Error::Forbidden | Error::NotFound) => break Err(Error::Forbidden),
                        Err(_) => {}
                    },
                    incoming = channels.incoming.recv() => {
                        let message = incoming.ok_or(Error::Cancelled)??;
                        last_rx = crate::clock::millis();
                        match message.kind {
                            wire::PING if message.body.len() == 1 => {
                                let mut body = message.body;
                                body.extend_from_slice(&last_rx.to_be_bytes());
                                let _ = channels.urgent.try_send(Message {kind:wire::PING, body});
                            }
                            wire::INPUT => {
                                let packet = input::Packet::decode(&message.body)?;
                                if let Some(receipts) = inputs.enqueue(packet, configuration.is_some() && !automatic)? {
                                    channels.send_control(Message::json(wire::INPUT_RESULT, &receipts)?).await?;
                                }
                            }
                            wire::INPUT_RELEASE => inputs.release(),
                            wire::KEYFRAME => self.keyframe(&gate),
                            wire::DECODER_READY if format.codec == Codec::Av1 && message.body == [0] => {
                                // Stop configuration before replacing its capture owner.
                                inputs.release();
                                if let Some(task) = configuration.take()
                                    && let Err(error) = task.await.unwrap_or(Err(Error::Cancelled))
                                    && !automatic {
                                    channels.send_control(Message::json(wire::SETTINGS, &picture::failure(&error))?).await?;
                                }
                                let (w, h, fps) = tokio::task::block_in_place(|| {
                                    self.options.close();
                                    if !gate.allows(CAP_VIEW) { return Err(Error::Cancelled); }
                                    self.options.open(gate.caps.load(Ordering::Acquire), Codec::H264)
                                })?;
                                format = VideoFormat::new(w, h, fps, Codec::H264)?;
                                needs_keyframe = true;
                                requested_at = None;
                                // Use the picture FIFO so no new format can overtake
                                // fragments belonging to an already queued AV1 frame.
                                let display = tokio::task::block_in_place(|| self.options.picture_settings())?.map(|s| s.display);
                                channels.video.send_timeout(format_message(format, &gate, display)?, Duration::from_secs(3)).await
                                    .map_err(|_| Error::Unavailable("remote_transport_timeout"))?;
                                settings = picture::send(self.options.as_ref(), &gate, &channels).await?;
                                adaptive = picture::Adaptive::new(crate::clock::millis());
                            }
                            wire::CONFIGURE => {
                                let requested = picture::parse_config(message.value()?);
                                let checked = requested.and_then(|config| {
                                    if configuration.is_some() { return Err(Error::Capacity("remote_command_busy")); }
                                    if !gate.allows(picture::required(config)) { return Err(Error::Forbidden); }
                                    let settings = settings.as_ref().ok_or(Error::Unavailable("remote_capture_unavailable"))?;
                                    if config.display.is_some_and(|id| !settings.can_switch_display || !settings.displays.iter().any(|d|d.id == id)) {
                                        return Err(Error::Forbidden);
                                    }
                                    Ok(config)
                                });
                                match checked {
                                    Ok(config) => {
                                        inputs.release();
                                        automatic = false;
                                        configuration = Some(picture::start(self.options.clone(), gate.clone(), config, None));
                                    }
                                    Err(error) => channels.send_control(Message::json(wire::SETTINGS, &picture::failure(&error))?).await?,
                                }
                            }
                            wire::COMMAND | wire::FILE_WRITE => enqueue_command(&commands, &channels, message).await?,
                            wire::RENEW => check_renewal(auth.as_ref().ok_or(Error::Protocol)?, &message.value()?)?,
                            wire::CLOSE => break lifecycle::closed(&message),
                            _ => break Err(Error::Invalid("remote_unexpected_message")),
                        }
                    },
                    _ = async {
                        match &capture_signal {
                            Some(signal) => tokio::select! {
                                _ = signal.notified() => {},
                                _ = ticker.tick() => {},
                            },
                            None => { ticker.tick().await; }
                        }
                    } => {
                        self.options.check_active()?;
                        if !gate.allows(CAP_VIEW) { break Err(Error::Cancelled); }
                        let available = self.options.capabilities();
                        if gate.caps.load(Ordering::Acquire) & !available != 0 {
                            self.update_permissions(&gate, &inputs, &channels, &mut settings,
                                available, gate.deadline.load(Ordering::Acquire)).await?;
                        }
                        if crate::clock::millis().saturating_sub(last_rx) > 15000 {
                            break Err(Error::Unavailable("remote_heartbeat_timeout"));
                        }
                        if configuration.is_none() && let Some(settings) = settings.as_ref().filter(|s| s.quality == 0)
                            && let Some(quality) = adaptive.next(crate::clock::millis(), settings.active_quality) {
                        // Normalized coordinates still refer to the same display.
                            automatic = true;
                            configuration = Some(picture::start(self.options.clone(), gate.clone(), PictureConfig::default(), Some(quality)));
                        }
                        if needs_keyframe && channels.video.capacity() > 0 {
                            let now = crate::clock::millis();
                            if requested_at.is_none_or(|at|now.saturating_sub(at) >= 750) {
                                self.keyframe(&gate);
                                requested_at = Some(now);
                            }
                        }
                        let packet = tokio::task::block_in_place(|| poll_capture(
                            self.options.as_ref(), &mut scratch, capture_signal.as_deref()
                        ))?;
                        let Some(packet) = packet else { continue };
                        if !gate.allows(CAP_VIEW) {continue;}
                        match packet {
                            Capture::Video(body) if !body.is_empty() && body.len() <= wire::MAX_PICTURE => {
                                let Ok(permit) = channels.video.try_reserve() else {
                                    adaptive.observe(true);
                                    needs_keyframe = true;
                                    continue;
                                };
                                adaptive.observe(false);
                                if !format.accepts(&body, needs_keyframe)? {
                                    continue;
                                }
                                needs_keyframe = false;
                                requested_at = None;
                                permit.send(Message {kind: wire::CAPTURE_VIDEO, body});
                            }
                            Capture::Audio(body) if !body.is_empty() && body.len() <= MAX_PCM && body.len().is_multiple_of(4) => {
                                if gate.allows(CAP_AUDIO) && let Ok(permit) = channels.audio.try_reserve() {
                                    permit.send(Message {kind: wire::AUDIO, body});
                                }
                            }
                            Capture::Format(w, h, fps, display) => {
                                format = VideoFormat::new(w,h,fps,format.codec)?;
                                needs_keyframe = true;
                                channels.video.send_timeout(format_message(format, &gate, display)?, Duration::from_secs(3)).await
                                    .map_err(|_| Error::Unavailable("remote_transport_timeout"))?;
                            }
                            _ => break Err(Error::Invalid("remote_invalid_media")),
                        }
                    }
                }
            }
        }.await;
        let reason = result
            .as_ref()
            .err()
            .filter(|error| !matches!(error, Error::Cancelled))
            .map(lifecycle::status);
        // Layout invalidation is local: the capture owner has already stopped.
        // Flush its reason before interrupting a possibly partial media frame.
        // Permission loss still revokes the gate immediately below.
        if matches!(
            reason,
            Some("remote_display_changed" | "remote_screen_denied" | "remote_desktop_locked")
        ) && gate.allows(CAP_VIEW)
        {
            channels.close(reason).await;
        }
        gate.set(0, 0);
        gate.stop.cancel();
        if let Some(task) = configuration {
            let _ = task.await;
        }
        drop(commands);
        channels.stop_with_reason(reason).await;
        inputs.join().await;
        let _ = tokio::task::block_in_place(|| worker.join());
        drop(monitor);
        result
    }

    /// Apply site and local revocations in the same order. Invalidate input
    /// before waiting for the control channel, even under backpressure.
    async fn update_permissions(
        &self,
        gate: &Gate,
        inputs: &host_input::HostInput,
        channels: &Channels,
        settings: &mut Option<PictureSettings>,
        available: u32,
        until: u64,
    ) -> Result<()> {
        let had_input = gate.allows(CAP_INPUT);
        if gate.renew(available, until)? {
            if had_input && !gate.allows(CAP_INPUT) {
                inputs.release();
            }
            let caps = gate.caps.load(Ordering::Acquire);
            channels
                .send_control(Message {
                    kind: wire::PERMISSIONS,
                    body: caps.to_be_bytes().to_vec(),
                })
                .await?;
            *settings = picture::send(self.options.as_ref(), gate, channels).await?;
        }
        Ok(())
    }

    fn keyframe(&self, gate: &Gate) {
        if gate.allows(CAP_VIEW) {
            self.options.keyframe();
        }
    }
}

fn poll_capture(
    options: &dyn Sharer,
    scratch: &mut Vec<u8>,
    signal: Option<&tokio::sync::Notify>,
) -> Result<Option<Capture>> {
    let packet = options.poll(scratch)?;
    // Notify coalesces permits. Drain one packet per select iteration so a
    // burst stays responsive to control, then stop waking as soon as it is empty.
    if packet.is_some()
        && let Some(signal) = signal
    {
        signal.notify_one();
    }
    Ok(packet)
}

fn format_message(
    VideoFormat {
        width,
        height,
        fps,
        codec,
    }: VideoFormat,
    gate: &Gate,
    display: Option<u64>,
) -> Result<Message> {
    Message::json(
        wire::ACCEPTED,
        &json!({
            "width":width, "height":height, "fps":fps,"codec":codec, "display":display,
            "capabilities":gate.caps.load(Ordering::Acquire), "input_clock_ms":crate::clock::millis()
        }),
    )
}

fn check_renewal(previous: &Authorization, value: &Value) -> Result<()> {
    let signed = crypto::decode(value["ticket"].as_str().ok_or(Error::Protocol)?)?;
    let site = VerifyingKey::from_bytes(&crypto::fixed(&previous.site_key)?)
        .map_err(|_| Error::Forbidden)?;
    let claims = ticket::verify(&site, &signed)?;
    if claims.session != crypto::fixed::<16>(&previous.session.id)?
        || claims.binding != crypto::fixed::<32>(&previous.session.binding)?
        || claims.sequence < previous.session.sequence
        || claims.capabilities & !previous.session.capabilities != 0
    {
        return Err(Error::Forbidden);
    }
    Ok(())
}

async fn enqueue_command(
    commands: &std::sync::mpsc::SyncSender<TransferPacket>,
    channels: &Channels,
    message: Message,
) -> Result<()> {
    let request = TransferPacket::request(message)?;
    let id = request.meta["id"].as_u64().ok_or(Error::Protocol)?;
    match commands.try_send(request) {
        Ok(()) => Ok(()),
        Err(std::sync::mpsc::TrySendError::Full(_)) => {
            channels
                .send_control(Message::json(
                    wire::RESPONSE,
                    &json!({"id":id,"error":"remote_command_busy"}),
                )?)
                .await
        }
        Err(std::sync::mpsc::TrySendError::Disconnected(_)) => Err(Error::Cancelled),
    }
}

async fn report_busy(listener: Arc<wire::Listener>, active: Arc<AtomicBool>) {
    loop {
        let Ok(mut connection) = listener.accept().await else {
            tokio::time::sleep(Duration::from_millis(100)).await;
            continue;
        };
        let hello = tokio::time::timeout(
            Duration::from_secs(2),
            wire::receive(&mut connection.stream),
        )
        .await;
        if let Ok(Ok(message)) = hello
            && message.kind == wire::HELLO
            && message
                .value()
                .is_ok_and(|v| v["wire_version"] == REMOTE_WIRE_VERSION)
        {
            let status = if active.load(Ordering::Acquire) {
                "remote_host_busy"
            } else {
                "remote_host_approving"
            };
            reject(&mut connection, &Error::Unavailable(status)).await;
        }
    }
}

async fn reject(connection: &mut wire::Connection, error: &Error) {
    if let Ok(message) = Message::json(wire::CLOSE, &json!({"error":lifecycle::status(error)})) {
        let _ = wire::send(&mut connection.stream, &message).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct QueuedCapture(Mutex<VecDeque<Capture>>);

    impl Endpoint for QueuedCapture {
        fn capabilities(&self) -> u32 {
            CAP_VIEW | CAP_AUDIO
        }
        fn active(&self) -> bool {
            true
        }
        fn status(&self, _: &str) {}
        fn control(&self, _: &str, _: &str, _: Option<Value>, _: &str) -> Result<Value> {
            unreachable!()
        }
    }
    impl Sharer for QueuedCapture {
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
            unreachable!()
        }
        fn poll(&self, _: &mut Vec<u8>) -> Result<Option<Capture>> {
            Ok(self.0.lock().unwrap().pop_front())
        }
        fn keyframe(&self) {}
        fn close(&self) {}
        fn apply(
            &self,
            _: &netgo_domain::RemoteInput,
            _: Allowed,
        ) -> Result<netgo_domain::InputOutcome> {
            unreachable!()
        }
        fn release(&self) -> Result<()> {
            Ok(())
        }
        fn clipboard(&self, _: Option<&str>, _: Allowed) -> Result<String> {
            unreachable!()
        }
    }

    #[tokio::test]
    async fn one_capture_notification_drains_a_burst_without_waiting_for_watchdog() {
        let source = QueuedCapture(Mutex::new(
            (1..=3).map(|n| Capture::Audio(vec![n; 4])).collect(),
        ));
        let signal = tokio::sync::Notify::new();
        let mut scratch = Vec::new();
        signal.notify_one();
        for expected in 1..=3 {
            tokio::time::timeout(Duration::from_millis(50), signal.notified())
                .await
                .unwrap();
            let Some(Capture::Audio(bytes)) =
                poll_capture(&source, &mut scratch, Some(&signal)).unwrap()
            else {
                panic!("queued packet")
            };
            assert_eq!(bytes, vec![expected; 4]);
        }
        tokio::time::timeout(Duration::from_millis(50), signal.notified())
            .await
            .unwrap();
        assert!(
            poll_capture(&source, &mut scratch, Some(&signal))
                .unwrap()
                .is_none()
        );
        assert!(
            tokio::time::timeout(Duration::from_millis(1), signal.notified())
                .await
                .is_err()
        );
    }
}
