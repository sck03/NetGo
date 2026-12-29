//! A single capture owner. Only explicit shutdown can interrupt an accepted handshake.
use super::*;

const HOST_PATH: &str = "/netgo/v4/remote/host";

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
                    "/netgo/v4/remote/host/heartbeat",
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
        let listener = wire::Listener::bind(endpoint, &identity.key, site.is_none()).await?;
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
                    _ = ticker.tick() => if !self.options.active() { return Ok(()); },
                    connection = &mut accepting => break connection,
                }
            };
            let result = match accepted {
                Ok(connection) => self.session(connection, &boot).await,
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

    async fn session(&self, mut connection: wire::Connection, boot: &str) -> Result<()> {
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
                    Error::Unavailable("remote_consent_denied" | "remote_consent_timeout")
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
            reservation.reason = "host_closed";
            self.media_session(connection, gate.clone(), auth, format, boot)
                .await
        }
        .await;
        gate.set(0, 0);
        gate.stop.cancel();
        tokio::task::block_in_place(|| {
            self.options.release();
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
        wire::send(&mut connection.stream, &format_message(format, &gate)?).await?;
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
                    wire::send(&mut connection.stream, &format_message(format, &gate)?).await?;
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
        let mut monitor = None;
        if let Some(id) = auth.as_ref().map(|initial| initial.session.id.clone()) {
            let options = self.options.clone();
            monitor = Some(Monitor::start(move || {
                let requested_at = crate::clock::millis();
                let current: Authorization = serde_json::from_value(options.control(
                    "GET",
                    &format!("/netgo/v4/remote/sessions/{id}"),
                    None,
                    "",
                )?)?;
                let until = deadline(&current, requested_at)?;
                Ok(Some((current, until)))
            }));
        }
        let mut ticker = tokio::time::interval(Duration::from_millis(5));
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let mut scratch = Vec::new();
        let mut last_input = 0u64;
        let mut last_rx = crate::clock::millis();
        let mut needs_keyframe = true;
        let mut requested_at = None;
        let result = async {
            loop {
                tokio::select! {
                    _ = gate.stop.cancelled() => break Ok(()),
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
                            let had_input = gate.allows(CAP_INPUT);
                            let changed = gate.renew(fresh.session.capabilities, until)?;
                            auth = Some(fresh);
                            if changed {
                                if had_input && !gate.allows(CAP_INPUT) {
                                    tokio::task::block_in_place(|| self.options.release());
                                }
                                let caps = gate.caps.load(Ordering::Acquire);
                                channels.send_control(Message { kind: wire::PERMISSIONS, body: caps.to_be_bytes().to_vec() }).await?;
                            }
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
                                let receipts = apply_input(self.options.as_ref(), &gate, message.value()?, &mut last_input).await?;
                                channels.send_control(Message::json(wire::INPUT_RESULT, &receipts)?).await?;
                            }
                            wire::INPUT_RELEASE => tokio::task::block_in_place(|| self.options.release()),
                            wire::KEYFRAME => self.keyframe(&gate),
                            wire::COMMAND | wire::FILE_WRITE => enqueue_command(&commands, &channels, message).await?,
                            wire::RENEW => check_renewal(auth.as_ref().ok_or(Error::Protocol)?, &message.value()?)?,
                            wire::CLOSE => break Ok(()),
                            _ => break Err(Error::Invalid("remote_unexpected_message")),
                        }
                    },
                    _ = ticker.tick() => {
                        if !self.options.active() || !gate.allows(CAP_VIEW) { break Err(Error::Cancelled); }
                        if crate::clock::millis().saturating_sub(last_rx) > 15000 {
                            break Err(Error::Unavailable("remote_heartbeat_timeout"));
                        }
                        if needs_keyframe && channels.video.capacity() > 0 {
                            let now = crate::clock::millis();
                            if requested_at.is_none_or(|at|now.saturating_sub(at) >= 750) {
                                self.keyframe(&gate);
                                requested_at = Some(now);
                            }
                        }
                        let packet = tokio::task::block_in_place(|| self.options.poll(&mut scratch))?;
                        let Some(packet) = packet else { continue };
                        if !gate.allows(CAP_VIEW) {continue;}
                        match packet {
                            Capture::Video(body) if !body.is_empty() && body.len() <= wire::MAX_PICTURE => {
                                let Ok(permit) = channels.video.try_reserve() else {
                                    needs_keyframe = true;
                                    continue;
                                };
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
                            Capture::Format(w, h, fps) => {
                                format = VideoFormat::new(w,h,fps,format.codec)?;
                                needs_keyframe = true;
                                channels.video.send_timeout(format_message(format, &gate)?, Duration::from_secs(3)).await
                                    .map_err(|_| Error::Unavailable("remote_transport_timeout"))?;
                            }
                            _ => break Err(Error::Invalid("remote_invalid_media")),
                        }
                    }
                }
            }
        }.await;
        gate.set(0, 0);
        gate.stop.cancel();
        drop(commands);
        channels.stop().await;
        let _ = tokio::task::block_in_place(|| worker.join());
        drop(monitor);
        result
    }

    fn keyframe(&self, gate: &Gate) {
        if gate.allows(CAP_VIEW) {
            self.options.keyframe();
        }
    }
}

fn format_message(
    VideoFormat {
        width,
        height,
        fps,
        codec,
    }: VideoFormat,
    gate: &Gate,
) -> Result<Message> {
    Message::json(
        wire::ACCEPTED,
        &json!({
            "width":width, "height":height, "fps":fps,"codec":codec,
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

async fn reject(connection: &mut wire::Connection, error: &Error) {
    if let Ok(message) = Message::json(wire::CLOSE, &json!({"error":lifecycle::status(error)})) {
        let _ = wire::send(&mut connection.stream, &message).await;
    }
}

async fn apply_input(
    options: &dyn Sharer,
    gate: &Arc<Gate>,
    value: Value,
    last_input: &mut u64,
) -> Result<Value> {
    let sequence = value["sequence"].as_u64().unwrap_or(0);
    let expires = value["deadline_ms"].as_u64().unwrap_or(0);
    if sequence <= *last_input || !input::valid_batch(&value["events"]) {
        return Err(Error::Invalid("remote_invalid_input"));
    }
    *last_input = sequence;
    let events = value["events"].as_array().expect("validated");
    // A batch already in flight may arrive after the host lost input access.
    // Acknowledge the interruption without tearing down an authorized picture.
    if !gate.allows(CAP_INPUT) {
        return Ok(Value::Array(
            events
                .iter()
                .map(|event| input::receipt(event, Some("remote_input_interrupted")))
                .collect(),
        ));
    }
    let mut receipts = Vec::with_capacity(events.len());
    let gate = gate.clone();
    let allowed: Allowed =
        Arc::new(move || gate.allows(CAP_INPUT) && crate::clock::millis() < expires);
    for event in events {
        let error = loop {
            if !allowed() {
                break Some("remote_input_interrupted");
            }
            match tokio::task::block_in_place(|| options.apply(event, allowed.clone())) {
                Ok(true) => break None,
                Ok(false) => tokio::time::sleep(Duration::from_millis(2)).await,
                Err(Error::Unavailable("remote_input_unsupported")) => {
                    break Some("remote_input_unsupported");
                }
                Err(_) => break Some("remote_input_interrupted"),
            }
        };
        if error.is_some() {
            tokio::task::block_in_place(|| options.release());
        }
        receipts.push(input::receipt(event, error));
    }

    Ok(receipts.into())
}
