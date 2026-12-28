//! A single capture owner. Only explicit shutdown can interrupt an accepted handshake.
use super::*;

const HOST_PATH: &str = "/netgo/v3/remote/host";

struct SiteRegistration {
    options: Arc<HostOptions>,
    identity: Value,
}

impl SiteRegistration {
    fn monitor(&self) -> Monitor<()> {
        let options = self.options.clone();
        let identity = self.identity.clone();
        Monitor::start(move || {
            control(
                options.control,
                options.context,
                "POST",
                "/netgo/v3/remote/host/heartbeat",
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
        let _ = control(
            self.options.control,
            self.options.context,
            "DELETE",
            HOST_PATH,
            Some(self.identity.take()),
            "",
        );
    }
}

impl Host {
    pub fn new(options: HostOptions, mode: HostMode, directory: String) -> Result<Arc<Self>> {
        if !capabilities_valid(options.capabilities)
            || options.open.is_none()
            || options.poll.is_none()
            || options.close.is_none()
            || options.active.is_none()
        {
            return Err(Error::Invalid("remote_invalid_options"));
        }
        Ok(Arc::new(Self {
            options: Arc::new(options),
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
                let context = control(
                    self.options.control,
                    self.options.context,
                    "CONTEXT",
                    "",
                    None,
                    "",
                )?;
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
            control(
                self.options.control,
                self.options.context,
                "PUT",
                HOST_PATH,
                Some(json!({
                    "id":id, "name":name, "platform":platform, "boot":boot,
                    "transport_key":identity.code.to_str().unwrap_or(""), "enabled":true,
                    "capabilities":self.options.capabilities, "require_consent":self.options.unattended==0,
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
        let mut reservation = Reservation::host(&self.options);
        let negotiated = tokio::select! {
            _ = self.stop.cancelled() => return Ok(()),
            outcome = self.authorize_peer(&mut connection, boot, &mut reservation) => outcome,
        };
        let (gate, mut auth) = match negotiated {
            Ok(ready) => ready,
            Err(error) => {
                reservation.close();
                if matches!(error, Error::Unavailable("remote_consent_denied")) {
                    reject(&mut connection, &error).await;
                }
                return Err(error);
            }
        };
        let caps = gate.caps.load(Ordering::Acquire);
        let (mut width, mut height, mut fps) = (0, 0, 0);
        if !gate.allows(CAP_VIEW) {
            return Err(Error::Forbidden);
        }
        if tokio::task::block_in_place(|| unsafe {
            self.options.open.expect("validated")(
                self.options.context,
                caps,
                &mut width,
                &mut height,
                &mut fps,
            )
        }) != 0
        {
            self.close_capture();
            reservation.reason = "capture_failed";
            reservation.close();
            let error = Error::Unavailable("remote_capture_unavailable");
            reject(&mut connection, &error).await;
            return Err(error);
        }
        let result = async {
            check_format(width, height, fps)?;
            if !self.options.active() || !gate.allows(CAP_VIEW) {
                return Err(Error::Cancelled);
            }
            self.activate(&mut auth, &gate)?;
            reservation.reason = "host_closed";
            self.media_session(connection, gate.clone(), auth, (width, height, fps), boot)
                .await
        }
        .await;
        gate.set(0, 0);
        gate.stop.cancel();
        release_input(&self.options);
        self.close_capture();
        result
    }

    fn close_capture(&self) {
        if let Some(close) = self.options.close {
            tokio::task::block_in_place(|| unsafe { close(self.options.context) });
        }
    }

    async fn media_session(
        &self,
        mut connection: wire::Connection,
        gate: Arc<Gate>,
        mut auth: Option<Authorization>,
        mut format: (u32, u32, u32),
        boot: &str,
    ) -> Result<()> {
        wire::send(&mut connection.stream, &format_message(format, &gate)?).await?;
        let output_gate = gate.clone();
        let mut channels = Channels::authorized(
            connection.stream,
            Arc::new(move |message| message_allowed(&output_gate, message)),
        );
        let (commands, requests) = std::sync::mpsc::sync_channel::<TransferPacket>(9);
        let options = self.options.clone();
        let worker_gate = gate.clone();
        let directory = self.directory.clone();
        let high = channels.urgent.clone();
        let bulk = channels.bulk.clone();
        let worker = std::thread::spawn(move || {
            host_commands(options, worker_gate, directory, requests, high, bulk)
        });
        let mut monitor = None;
        if let Some(initial) = auth.clone() {
            let options = self.options.clone();
            monitor = Some(Monitor::<Authorization>::start(move || {
                serde_json::from_value(control(
                    options.control,
                    options.context,
                    "GET",
                    &format!("/netgo/v3/remote/sessions/{}", initial.session.id),
                    None,
                    "",
                )?)
                .map(Some)
                .map_err(Into::into)
            }));
        }
        let mut ticker = tokio::time::interval(Duration::from_millis(5));
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let mut packet = vec![0; wire::MAX_PICTURE];
        let mut last_input = 0u64;
        let mut last_rx = crate::clock::millis();
        let mut picture_task: Option<tokio::task::JoinHandle<Result<Vec<u8>>>> = None;
        let result = async {
            loop {
                tokio::select! {
                    _ = gate.stop.cancelled() => break Ok(()),
                    update = Monitor::next(&mut monitor) => match update.ok_or(Error::Cancelled)? {
                        Ok(fresh) => {
                            let previous = auth.as_ref().ok_or(Error::Protocol)?;
                            if fresh.session.host_boot != boot || fresh.session.id != previous.session.id
                                || fresh.session.binding != previous.session.binding
                                || fresh.session.capabilities & !previous.session.capabilities != 0 {
                                break Err(Error::Forbidden);
                            }
                            let changed = gate.renew(fresh.session.capabilities, deadline(&fresh)?)?;
                            auth = Some(fresh);
                            if changed {
                                release_input(&self.options);
                                channels.send_control(format_message(format, &gate)?).await?;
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
                                let receipts = apply_input(&self.options, &gate, message.value()?, &mut last_input).await?;
                                channels.send_control(Message::json(wire::INPUT_RESULT, &receipts)?).await?;
                            }
                            wire::INPUT_RELEASE => release_input(&self.options),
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
                        if let Some(task) = picture_task.as_ref() {
                            if !task.is_finished() { continue; }
                            packet = picture_task.take().expect("completed").await.map_err(|_| Error::Cancelled)??;
                        }
                        let (kind, length) = self.poll_capture(&mut packet)?;
                        if length == 0 || !gate.allows(CAP_VIEW) { continue; }
                        match kind {
                            wire::VIDEO => {
                                let buffer = std::mem::take(&mut packet);
                                let queue = channels.bulk.clone();
                                picture_task = Some(crate::runtime().spawn(async move {
                                    wire::send_picture(&queue, &buffer[..length]).await?;
                                    Ok(buffer)
                                }));
                            }
                            wire::AUDIO if length <= 3840 && length.is_multiple_of(4) => {
                                if gate.allows(CAP_AUDIO) {
                                    let _ = channels.bulk.try_send(Message {kind, body:packet[..length].to_vec()});
                                }
                            }
                            wire::ACCEPTED => {
                                let mut value: Value = serde_json::from_slice(&packet[..length])?;
                                format = video_dimensions(&value)?;
                                value["capabilities"] = gate.caps.load(Ordering::Acquire).into();
                                channels.send_control(Message::json(wire::ACCEPTED, &value)?).await?;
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
        if let Some(task) = picture_task {
            task.abort();
            let _ = task.await;
        }
        channels.stop().await;
        let _ = tokio::task::block_in_place(|| worker.join());
        drop(monitor);
        result
    }
    fn poll_capture(&self, buffer: &mut [u8]) -> Result<(u32, usize)> {
        let mut kind = 0;
        let mut length = 0;
        let poll = self.options.poll.expect("validated");
        let result = tokio::task::block_in_place(|| unsafe {
            poll(
                self.options.context,
                &mut kind,
                buffer.as_mut_ptr(),
                buffer.len(),
                &mut length,
            )
        });
        if result != 0 || length > buffer.len() {
            return Err(Error::Unavailable("remote_capture_unavailable"));
        }
        Ok((kind, length))
    }

    fn keyframe(&self, gate: &Gate) {
        if gate.allows(CAP_VIEW)
            && let Some(request) = self.options.request_keyframe
        {
            unsafe { request(self.options.context) };
        }
    }
}

fn format_message((width, height, fps): (u32, u32, u32), gate: &Gate) -> Result<Message> {
    Message::json(
        wire::ACCEPTED,
        &json!({
            "width":width, "height":height, "fps":fps,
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
    options: &HostOptions,
    gate: &Arc<Gate>,
    value: Value,
    last_input: &mut u64,
) -> Result<Value> {
    if !gate.allows(CAP_INPUT) {
        return Err(Error::Forbidden);
    }
    let sequence = value["sequence"].as_u64().unwrap_or(0);
    let expires = value["deadline_ms"].as_u64().unwrap_or(0);
    if sequence <= *last_input || !input::valid_batch(&value["events"]) {
        return Err(Error::Invalid("remote_invalid_input"));
    }
    *last_input = sequence;
    let mut receipts = Vec::new();
    for event in value["events"].as_array().expect("validated") {
        let mut error = None;
        if expires <= crate::clock::millis() {
            error = Some("remote_input_interrupted");
        } else if let Some(callback) = options.input {
            let context = ActiveContext {
                gate: gate.clone(),
                cap: CAP_INPUT,
            };
            let text = cstring(&event.to_string());
            loop {
                if !gate.allows(CAP_INPUT) || crate::clock::millis() >= expires {
                    error = Some("remote_input_interrupted");
                    break;
                }
                let result = tokio::task::block_in_place(|| unsafe {
                    callback(
                        options.context,
                        text.as_ptr(),
                        text.as_bytes().len(),
                        Some(active),
                        (&context as *const ActiveContext).cast_mut().cast(),
                    )
                });
                if result == 2 {
                    tokio::time::sleep(Duration::from_millis(2)).await;
                    continue;
                }
                if result != 0 {
                    error = Some("remote_input_interrupted");
                }
                break;
            }
        } else {
            error = Some("remote_input_unsupported");
        }
        if error.is_some() {
            release_input(options);
        }
        receipts.push(input::receipt(event, error));
    }

    Ok(receipts.into())
}
