//! Direct and site handshakes. The media workers start only after approval.
use super::*;

impl Viewer {
    pub(super) async fn establish(
        &self,
        reservation: &mut Reservation<'_>,
    ) -> Result<(wire::Connection, Option<Authorization>, u64)> {
        self.options.status("remote_waiting_consent");
        let mut authorization = None;
        let (endpoint, host_key, identity) = match &self.mode {
            ViewerMode::Direct {
                identity,
                endpoint,
                key,
            } => (*endpoint, *key, Some(identity.clone())),
            ViewerMode::Site { host, .. } => {
                let context = control(
                    self.options.control,
                    self.options.context,
                    "CONTEXT",
                    "",
                    None,
                    "",
                )?;
                let inventory = control(
                    self.options.control,
                    self.options.context,
                    "GET",
                    &format!("/netgo/v3/remote?host_id={host}"),
                    None,
                    "",
                )?;
                let generation = inventory["next_generation"]
                    .as_u64()
                    .ok_or(Error::Invalid("remote_generation_invalid"))?;
                let auth: Authorization = serde_json::from_value(control(
                    self.options.control,
                    self.options.context,
                    "POST",
                    "/netgo/v3/remote/sessions",
                    Some(
                        json!({"host_id":host,"generation":generation,"capabilities":self.options.capabilities}),
                    ),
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
                authorization = Some(auth);
                (endpoint, key, None)
            }
        };
        let mut connection = tokio::time::timeout(
            Duration::from_secs(12),
            wire::Connection::connect(endpoint, host_key, identity.as_ref().map(|v| &v.key)),
        )
        .await
        .map_err(|_| Error::Unavailable("remote_connect_failed"))??;
        let hello = if let Some(auth) = &authorization {
            json!({"wire_version":REMOTE_WIRE_VERSION,"capabilities":self.options.capabilities,"session_id":auth.session.id})
        } else {
            json!({"wire_version":REMOTE_WIRE_VERSION,"capabilities":self.options.capabilities})
        };
        wire::send(&mut connection.stream, &Message::json(wire::HELLO, &hello)?).await?;
        if let Some(auth) = &authorization {
            let challenge = tokio::time::timeout(
                Duration::from_secs(30),
                wire::receive(&mut connection.stream),
            )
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
            let mut signature = [0; 64];
            let sign = self.options.sign.ok_or(Error::Forbidden)?;
            if tokio::task::block_in_place(|| unsafe {
                sign(
                    self.options.context,
                    message.as_ptr(),
                    message.len(),
                    signature.as_mut_ptr(),
                )
            }) != 0
            {
                return Err(Error::Forbidden);
            }
            wire::send(&mut connection.stream,&Message::json(wire::PROOF,&json!({"challenge":crypto::encode(&challenge),"channel":crypto::encode(&connection.channel),"signature":crypto::encode(&signature)}))?).await?;
        }
        let accepted = tokio::time::timeout(
            Duration::from_secs(35),
            wire::receive(&mut connection.stream),
        )
        .await
        .map_err(|_| Error::Unavailable("remote_handshake_timeout"))??;
        if accepted.kind == wire::CLOSE {
            return Err(match accepted.value()?["error"].as_str() {
                Some("remote_consent_denied") => Error::Unavailable("remote_consent_denied"),
                Some("remote_capture_unavailable") => {
                    Error::Unavailable("remote_capture_unavailable")
                }
                _ => Error::Forbidden,
            });
        }
        if accepted.kind != wire::ACCEPTED {
            return Err(Error::Forbidden);
        }
        let accepted = accepted.value()?;
        let caps = capabilities(&accepted)?;
        let (width, height, fps) = video_dimensions(&accepted)?;
        if !capabilities_valid(caps)
            || caps & !self.options.capabilities != 0
            || authorization
                .as_ref()
                .is_some_and(|auth| caps & !auth.session.capabilities != 0)
        {
            return Err(Error::Invalid("remote_invalid_format"));
        }
        if tokio::task::block_in_place(|| unsafe {
            self.options.format.expect("validated")(self.options.context, width, height, fps, caps)
        }) != 0
        {
            reservation.reason = "decoder_failed";
            return Err(Error::Unavailable("remote_decoder_unavailable"));
        }
        self.gate.set(
            caps,
            authorization
                .as_ref()
                .map(deadline)
                .transpose()?
                .unwrap_or(u64::MAX),
        );
        reservation.reason = "controller_closed";
        Ok((
            connection,
            authorization,
            accepted["input_clock_ms"].as_u64().unwrap_or(0),
        ))
    }
}
fn sha256(bytes: &[u8]) -> [u8; 32] {
    use sha2::Digest;
    sha2::Sha256::digest(bytes).into()
}

impl Host {
    pub(super) async fn authorize_peer(
        &self,
        connection: &mut wire::Connection,
        boot: &str,
        reservation: &mut Reservation<'_>,
    ) -> Result<(Arc<Gate>, Option<Authorization>)> {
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
        let gate = Gate::new(self.stop.child_token());
        let mut auth = None;
        match &self.mode {
            HostMode::Direct { select, .. } => {
                let offered = requested & self.options.capabilities;
                if !capabilities_valid(offered) {
                    return Err(Error::Forbidden);
                }
                let code = cstring(&crypto::encode(&connection.peer));
                let mut expires = 0i64;
                let caps = tokio::task::block_in_place(|| unsafe {
                    if let Some(select) = select {
                        select(self.options.context, code.as_ptr(), offered, &mut expires)
                    } else if self.options.consent.is_some_and(|callback| {
                        callback(self.options.context, code.as_ptr(), offered, &mut expires) == 1
                    }) {
                        offered
                    } else {
                        0
                    }
                });
                if !capabilities_valid(caps) || caps & !offered != 0 {
                    reservation.reason = "declined";
                    return Err(Error::Unavailable("remote_consent_denied"));
                }
                let deadline = if expires == 0 {
                    u64::MAX
                } else {
                    let remaining = expires - now().timestamp();
                    if remaining <= 0 || remaining > 30 * 86400 {
                        return Err(Error::Forbidden);
                    }
                    crate::clock::millis() + remaining as u64 * 1000
                };
                gate.set(caps, deadline);
            }
            HostMode::Site { select, .. } => {
                let id = hello["session_id"].as_str().ok_or(Error::Protocol)?;
                let inspected: Authorization = serde_json::from_value(control(
                    self.options.control,
                    self.options.context,
                    "GET",
                    &format!("/netgo/v3/remote/sessions/{id}"),
                    None,
                    "",
                )?)?;
                if inspected.session.host_boot != boot
                    || inspected.session.capabilities & !self.options.capabilities != 0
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
                    Duration::from_secs(10),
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
                let accepted: Authorization = serde_json::from_value(control(
                    self.options.control,
                    self.options.context,
                    "POST",
                    &format!("/netgo/v3/remote/sessions/{id}/consume"),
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
                let offered = accepted.session.capabilities;
                if !capabilities_valid(offered)
                    || offered & !(requested & self.options.capabilities) != 0
                    || claims.capabilities != offered
                {
                    return Err(Error::Forbidden);
                }
                let caps = if accepted.session.require_consent || self.options.unattended == 0 {
                    let user = cstring(&accepted.session.user_id);
                    tokio::task::block_in_place(|| unsafe {
                        if let Some(select) = select {
                            select(
                                self.options.context,
                                user.as_ptr(),
                                offered,
                                std::ptr::null_mut(),
                            )
                        } else if self.options.consent.is_some_and(|callback| {
                            callback(
                                self.options.context,
                                user.as_ptr(),
                                offered,
                                std::ptr::null_mut(),
                            ) == 1
                        }) {
                            offered
                        } else {
                            0
                        }
                    })
                } else {
                    offered
                };
                if !capabilities_valid(caps) || caps & !offered != 0 {
                    reservation.reason = "declined";
                    return Err(Error::Unavailable("remote_consent_denied"));
                }
                gate.set(caps, deadline(&accepted)?);
                auth = Some(accepted);
            }
        }

        Ok((gate, auth))
    }

    pub(super) fn activate(&self, auth: &mut Option<Authorization>, gate: &Gate) -> Result<()> {
        let Some(accepted) = auth.as_mut() else {
            return Ok(());
        };
        let session = &accepted.session;
        let approved = gate.caps.load(Ordering::Acquire);
        let current: Authorization = serde_json::from_value(control(
            self.options.control,
            self.options.context,
            "POST",
            &format!("/netgo/v3/remote/sessions/{}/activate", session.id),
            Some(serde_json::to_value(RemoteActivation {
                sequence: session.sequence,
                boot: session.host_boot.clone(),
                capabilities: approved,
            })?),
            "",
        )?)?;
        if current.session.id != session.id
            || current.session.binding != session.binding
            || current.session.state != RemotePhase::Active
            || current.session.capabilities != approved
        {
            return Err(Error::Forbidden);
        }
        gate.renew(approved, deadline(&current)?)?;
        *accepted = current;
        Ok(())
    }
}
