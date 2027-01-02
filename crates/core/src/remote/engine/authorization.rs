//! Direct and site handshakes. The media workers start only after approval.
use super::*;

// Reserve time for capture startup and the activation round trip.
const ACTIVATE_MARGIN_MS: u64 = 3_000;
fn remaining(until: u64, cap_seconds: u64) -> Result<Duration> {
    let ms = until
        .saturating_sub(crate::clock::millis())
        .min(cap_seconds * 1000);
    if ms == 0 {
        return Err(Error::Unavailable("remote_consent_timeout"));
    }
    Ok(Duration::from_millis(ms))
}

impl Viewer {
    pub(super) async fn establish(
        &self,
        reservation: &mut Reservation<'_>,
    ) -> Result<(
        wire::Connection,
        Option<Authorization>,
        viewer::InputClock,
        VideoFormat,
    )> {
        self.options.status("remote_connecting");
        let mut access = self.access.lock().map_err(|_| Error::Cancelled)?.take();
        let mut authorization = None;
        let mut until = u64::MAX;
        let (endpoint, host_key, identity) = match &self.mode {
            ViewerMode::Direct {
                identity,
                endpoint,
                key,
            } => (*endpoint, *key, Some(identity.clone())),
            ViewerMode::Site { host, .. } => {
                let context = self.options.control("CONTEXT", "", None, "")?;
                let requested_at = crate::clock::millis();
                let auth: Authorization = serde_json::from_value(self.options.control(
                    "POST",
                    "/netgo/v5/remote/sessions",
                    Some(json!({"host_id":host,"capabilities":self.options.capabilities()})),
                    &crypto::id(),
                )?)?;
                reservation.id = Some(auth.session.id.clone());
                if auth.session.state != RemotePhase::Issued
                    || auth.session.controller_id != context["device_id"]
                    || auth.session.host_id != *host
                {
                    return Err(Error::Forbidden);
                }
                let endpoint = auth
                    .endpoint
                    .parse()
                    .map_err(|_| Error::Invalid("remote_invalid_endpoint"))?;
                let key = crypto::fixed::<32>(&auth.host_key)?;
                until = deadline(&auth, requested_at)?;
                authorization = Some(auth);
                (endpoint, key, None)
            }
        };
        let mut connection = tokio::time::timeout(
            remaining(until, 12)?,
            wire::Connection::connect(endpoint, host_key, identity.as_ref().map(|v| &v.key)),
        )
        .await
        .map_err(|_| Error::Unavailable("remote_connect_failed"))??;
        self.options.status("remote_authorizing");
        let mut allow_av1 = self.options.supports_av1();
        let mut hello = json!({"wire_version":REMOTE_WIRE_VERSION,"capabilities":self.options.capabilities(),
            "supports_av1":allow_av1});
        if let Some(auth) = &authorization {
            hello["session_id"] = Value::String(auth.session.id.clone());
        } else {
            hello["password"] = Value::Bool(access.is_some());
        }
        wire::send(&mut connection.stream, &Message::json(wire::HELLO, &hello)?).await?;
        if let Some(auth) = &authorization {
            let challenge =
                tokio::time::timeout(remaining(until, 30)?, wire::receive(&mut connection.stream))
                    .await
                    .map_err(|_| Error::Unavailable("remote_handshake_timeout"))??;
            if challenge.kind != wire::CHALLENGE {
                return Err(Error::Protocol);
            }
            let challenge = crypto::fixed::<32>(
                challenge.value()?["challenge"]
                    .as_str()
                    .ok_or(Error::Protocol)?,
            )?;
            let mut message = b"NetGo remote possession v1\0".to_vec();
            let wire = crypto::decode(&auth.ticket)?;
            message.extend_from_slice(&sha256(&wire));
            message.extend_from_slice(&challenge);
            message.extend_from_slice(&connection.channel);
            let signature = tokio::task::block_in_place(|| self.options.sign(&message))?;
            wire::send(&mut connection.stream,&Message::json(wire::PROOF,&json!({"challenge":crypto::encode(&challenge),"channel":crypto::encode(&connection.channel),"signature":crypto::encode(&signature)}))?).await?;
        }
        // A progress notification must never renew the authorization budget.
        let deadline = tokio::time::Instant::now() + remaining(until, 35)?;
        let mut first = true;
        let mut waiting = false;
        loop {
            let accepted = tokio::time::timeout_at(deadline, wire::receive(&mut connection.stream))
                .await
                .map_err(|_| {
                    Error::Unavailable(if waiting {
                        "remote_consent_timeout"
                    } else {
                        "remote_handshake_timeout"
                    })
                })??;
            if accepted.kind == wire::ACCESS_REQUEST {
                if !first || authorization.is_some() {
                    return Err(Error::Protocol);
                }
                first = false;
                let password = access.take().ok_or(Error::Protocol)?;
                wire::send_access(&mut connection, &password).await?;
                continue;
            }
            if accepted.kind == wire::CONSENT_PENDING {
                if !first || access.is_some() {
                    return Err(Error::Protocol);
                }
                first = false;
                waiting = true;
                self.options.status("remote_waiting_consent");
                continue;
            }
            first = false;
            if accepted.kind == wire::CLOSE {
                return Err(match accepted.value()?["error"].as_str() {
                    Some("remote_consent_denied") => Error::Unavailable("remote_consent_denied"),
                    Some("remote_consent_timeout") => Error::Unavailable("remote_consent_timeout"),
                    Some("remote_password_failed") => Error::Unavailable("remote_password_failed"),
                    Some("remote_password_limited") => {
                        Error::Unavailable("remote_password_limited")
                    }
                    Some("remote_host_approving") => Error::Unavailable("remote_host_approving"),
                    Some("remote_host_busy") => Error::Unavailable("remote_host_busy"),
                    Some("remote_capture_unavailable") => {
                        Error::Unavailable("remote_capture_unavailable")
                    }
                    _ => Error::Forbidden,
                });
            }
            if accepted.kind != wire::ACCEPTED {
                return Err(Error::Forbidden);
            }
            waiting = false;
            let received_at = crate::clock::millis();
            let accepted = accepted.value()?;
            let input_clock = viewer::InputClock::new(
                accepted["input_clock_ms"].as_u64().ok_or(Error::Protocol)?,
                received_at,
            );
            let caps = capabilities(&accepted)?;
            let format = VideoFormat::from_message(&accepted)?;
            let VideoFormat {
                width,
                height,
                fps,
                codec,
            } = format;
            if codec == Codec::Av1 && !allow_av1 {
                return Err(Error::Protocol);
            }
            if !capabilities_valid(caps)
                || caps & !self.options.capabilities() != 0
                || authorization
                    .as_ref()
                    .is_some_and(|auth| caps & !auth.session.capabilities != 0)
            {
                return Err(Error::Invalid("remote_invalid_format"));
            }
            let ready = tokio::task::block_in_place(|| {
                self.options.format(width, height, fps, caps, codec)
            })
            .is_ok();
            if codec == Codec::Av1 {
                wire::send(
                    &mut connection.stream,
                    &Message {
                        kind: wire::DECODER_READY,
                        body: vec![u8::from(ready)],
                    },
                )
                .await?;
                if !ready {
                    allow_av1 = false;
                    continue;
                }
            }
            if !ready {
                reservation.reason = "decoder_failed";
                return Err(Error::Unavailable("remote_decoder_unavailable"));
            }
            remaining(until, 30)?;
            self.gate.set(caps, until);
            reservation.reason = "controller_closed";
            return Ok((connection, authorization, input_clock, format));
        }
    }
}
fn sha256(bytes: &[u8]) -> [u8; 32] {
    use sha2::Digest;
    sha2::Sha256::digest(bytes).into()
}

impl Host {
    async fn announce_prompt(&self, connection: &mut wire::Connection) -> Result<()> {
        self.options.check_active()?;
        if self.options.interactive_consent() {
            wire::send(
                &mut connection.stream,
                &Message {
                    kind: wire::CONSENT_PENDING,
                    body: Vec::new(),
                },
            )
            .await?;
        }
        Ok(())
    }

    fn confirm(
        &self,
        label: &str,
        offered: u32,
        until: u64,
        expires: Option<&mut i64>,
        reservation: &mut Reservation<'_>,
    ) -> Result<u32> {
        let budget = until.saturating_sub(crate::clock::millis()).min(30_000);
        let caps = if budget == 0 {
            0
        } else {
            tokio::task::block_in_place(|| {
                self.options.consent(label, offered, budget as u32, expires)
            })
        };
        if crate::clock::millis() >= until {
            reservation.reason = "consent_timeout";
            return Err(Error::Unavailable("remote_consent_timeout"));
        }
        if !capabilities_valid(caps) || caps & !offered != 0 {
            reservation.reason = "declined";
            return Err(Error::Unavailable("remote_consent_denied"));
        }
        Ok(caps)
    }

    pub(super) async fn authorize_peer(
        &self,
        connection: &mut wire::Connection,
        boot: &str,
        reservation: &mut Reservation<'_>,
    ) -> Result<(Arc<Gate>, Option<Authorization>, Codec)> {
        let hello = tokio::time::timeout(
            Duration::from_secs(5),
            wire::receive(&mut connection.stream),
        )
        .await
        .map_err(|_| Error::Unavailable("remote_handshake_timeout"))??;
        if hello.kind != wire::HELLO {
            return Err(Error::Protocol);
        }
        let hello = hello.value()?;
        if hello["wire_version"] != REMOTE_WIRE_VERSION {
            return Err(Error::Protocol);
        }
        let requested = capabilities(&hello)?;
        let supports_av1 = hello["supports_av1"].as_bool().ok_or(Error::Protocol)?;
        let codec = if supports_av1 && self.options.prefer_av1() {
            Codec::Av1
        } else {
            Codec::H264
        };
        let gate = Gate::new(self.stop.child_token());
        let mut auth = None;
        match &self.mode {
            HostMode::Direct { .. } => {
                let offered = requested & self.options.capabilities();
                if !capabilities_valid(offered) {
                    return Err(Error::Forbidden);
                }
                let peer = crypto::encode(&connection.peer);
                let grant = self
                    .options
                    .direct_device()
                    .map(|device| device.permits(&peer, offered, now().timestamp()))
                    .transpose()?
                    .flatten();
                let (caps, expires, approval) = if let Some(expires) = grant {
                    (offered, expires, DirectApproval::Trusted)
                } else if hello["password"].as_bool().ok_or(Error::Protocol)? {
                    let device = self
                        .options
                        .direct_device()
                        .ok_or(Error::Unavailable("remote_password_failed"))?;
                    wire::send(
                        &mut connection.stream,
                        &Message {
                            kind: wire::ACCESS_REQUEST,
                            body: Vec::new(),
                        },
                    )
                    .await?;
                    let secret = wire::read_access(connection).await?;
                    let caps = tokio::task::block_in_place(|| {
                        device.admit_password(&secret, offered, &gate.stop)
                    })?;
                    (caps, 0, DirectApproval::Password)
                } else {
                    let until = crate::clock::millis() + 30_000;
                    self.announce_prompt(connection).await?;
                    let mut expires = 0;
                    let caps =
                        self.confirm(&peer, offered, until, Some(&mut expires), reservation)?;
                    (caps, expires, DirectApproval::Manual)
                };
                let deadline = if expires == 0 {
                    u64::MAX
                } else {
                    if let Some(device) = self.options.direct_device() {
                        device.track_grant(&peer, caps, expires, &gate.stop)?;
                    }
                    let remaining = expires
                        .saturating_mul(1000)
                        .saturating_sub(now().timestamp_millis());
                    if remaining <= 0 || remaining > 30 * 86400 * 1000 {
                        return Err(Error::Forbidden);
                    }
                    crate::clock::millis() + remaining as u64
                };
                self.options.check_active()?;
                if let Some(device) = self.options.direct_device() {
                    device.record_access(peer, approval, caps)?;
                }
                gate.set(caps, deadline);
            }
            HostMode::Site { .. } => {
                let id = hello["session_id"].as_str().ok_or(Error::Protocol)?;
                let inspected_at = crate::clock::millis();
                let inspected: Authorization = serde_json::from_value(self.options.control(
                    "GET",
                    &format!("/netgo/v5/remote/sessions/{id}"),
                    None,
                    "",
                )?)?;
                if inspected.session.host_boot != boot
                    || inspected.session.state != RemotePhase::Issued
                    || inspected.session.id != id
                    || !capabilities_valid(
                        inspected.session.capabilities & self.options.capabilities(),
                    )
                {
                    return Err(Error::Forbidden);
                }
                let challenge = crypto::random_bytes::<32>();
                wire::send(
                    &mut connection.stream,
                    &Message::json(
                        wire::CHALLENGE,
                        &json!({"challenge":crypto::encode(&challenge)}),
                    )?,
                )
                .await?;
                let proof = tokio::time::timeout(
                    remaining(deadline(&inspected, inspected_at)?, 10)?,
                    wire::receive(&mut connection.stream),
                )
                .await
                .map_err(|_| Error::Unavailable("remote_handshake_timeout"))??;
                if proof.kind != wire::PROOF {
                    return Err(Error::Protocol);
                }
                let proof = proof.value()?;
                if proof["challenge"] != crypto::encode(&challenge)
                    || proof["channel"] != crypto::encode(&connection.channel)
                {
                    return Err(Error::Forbidden);
                }
                let requested_at = crate::clock::millis();
                let mut accepted: Authorization = serde_json::from_value(self.options.control(
                    "POST",
                    &format!("/netgo/v5/remote/sessions/{id}/consume"),
                    Some(json!({"sequence":inspected.session.sequence,"boot":boot,"proof":proof})),
                    "",
                )?)?;
                reservation.id = Some(id.to_owned());
                if accepted.session.state != RemotePhase::Confirming {
                    return Err(Error::Forbidden);
                }
                let claims = ticket::verify(
                    &VerifyingKey::from_bytes(&crypto::fixed(&accepted.site_key)?)
                        .map_err(|_| Error::Forbidden)?,
                    &crypto::decode(&accepted.ticket)?,
                )?;
                if claims.binding != crypto::fixed::<32>(&accepted.session.binding)?
                    || claims.session != crypto::fixed::<16>(id)?
                    || accepted.session.host_boot != boot
                {
                    return Err(Error::Forbidden);
                }
                let ceiling = accepted.session.capabilities;
                let offered = ceiling & self.options.capabilities();
                if !capabilities_valid(offered)
                    || ceiling & !requested != 0
                    || claims.capabilities != ceiling
                {
                    return Err(Error::Forbidden);
                }
                // Anchor once, before entering the platform UI. The callback
                // must never extend a ticket by the amount of time spent in it.
                let until = deadline(&accepted, requested_at)?;
                let manual = accepted.session.require_consent || !self.options.unattended();
                let caps = if manual {
                    self.announce_prompt(connection).await?;
                    self.confirm(
                        &accepted.controller_label,
                        offered,
                        until.saturating_sub(ACTIVATE_MARGIN_MS),
                        None,
                        reservation,
                    )?
                } else {
                    offered
                };
                gate.set(caps, until);
                accepted.session.approval = Some(if manual {
                    RemoteApproval::Manual
                } else {
                    RemoteApproval::Automatic
                });
                auth = Some(accepted);
            }
        }

        Ok((gate, auth, codec))
    }

    pub(super) fn activate(&self, auth: &mut Option<Authorization>, gate: &Gate) -> Result<()> {
        let Some(accepted) = auth.as_mut() else {
            return Ok(());
        };
        let session = &accepted.session;
        let approved = gate.caps.load(Ordering::Acquire);
        let requested_at = crate::clock::millis();
        let current: Authorization = serde_json::from_value(self.options.control(
            "POST",
            &format!("/netgo/v5/remote/sessions/{}/activate", session.id),
            Some(serde_json::to_value(RemoteActivation {
                approval: session.approval.ok_or(Error::Protocol)?,
                sequence: session.sequence,
                boot: session.host_boot.clone(),
                capabilities: approved,
            })?),
            "",
        )?)?;
        if current.session.id != session.id
            || current.session.binding != session.binding
            || current.session.state != RemotePhase::Active
            || current.session.approval != session.approval
            || current.session.capabilities != approved
        {
            return Err(Error::Forbidden);
        }
        gate.renew(approved, deadline(&current, requested_at)?)?;
        *accepted = current;
        Ok(())
    }
}
