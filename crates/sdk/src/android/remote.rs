//! Direct and site viewers use the same authorization, input and playback paths.
use super::*;
use crate::remote::ViewerInput;
use netgo_core::remote::{
    device::Identity,
    engine::{Viewer, ViewerMode},
    files,
    input::{self, InputQueue},
    ports::{Controller, Endpoint, cleanup_timeout_ms},
};
use netgo_domain::{MAX_CONTROL_BODY_BYTES, media::Codec};
use serde_json::Value;
use std::sync::{OnceLock, atomic::AtomicBool};

static IDENTITY: OnceLock<Arc<Identity>> = OnceLock::new();
static SESSIONS: Registry<Session> = Registry::new();

struct Session {
    viewer: Arc<Viewer>,
    callbacks: Arc<Callbacks>,
}
struct Callbacks {
    java: Java,
    caps: u32,
    active: AtomicBool,
    input: ViewerInput,
}

impl Endpoint for Callbacks {
    fn capabilities(&self) -> u32 {
        self.caps
    }
    fn active(&self) -> bool {
        self.active.load(Ordering::Acquire)
    }
    fn status(&self, code: &str) {
        let _ = self.java.call(|env, object| {
            let value = env.new_string(code)?;
            env.call_method(
                object,
                jni_str!("onStatus"),
                jni_sig!("(Ljava/lang/String;)V"),
                &[(&value).into()],
            )?;
            Ok(())
        });
    }
    fn control(&self, method: &str, path: &str, body: Option<Value>, key: &str) -> Result<Value> {
        let timeout = cleanup_timeout_ms(method, path);
        let json = body.map(|value| value.to_string()).unwrap_or_default();
        let bytes = tokio::task::block_in_place(|| {
            self.java.call(|env, object| {
                let method = env.new_string(method)?;
                let path = env.new_string(path)?;
                let body = env.byte_array_from_slice(json.as_bytes())?;
                let key = env.new_string(key)?;
                let value = env
                    .call_method(
                        object,
                        jni_str!("control"),
                        jni_sig!("(Ljava/lang/String;Ljava/lang/String;[BLjava/lang/String;I)[B"),
                        &[
                            (&method).into(),
                            (&path).into(),
                            (&body).into(),
                            (&key).into(),
                            JValue::Int(timeout),
                        ],
                    )?
                    .l()?;
                let array = env.cast_local::<JByteArray>(value)?;
                bounded_bytes(env, &array, 1_048_576)
            })
        })
        .ok()
        .flatten()
        .ok_or(Error::Unavailable("remote_control_failed"))?;
        let value: Value = serde_json::from_slice(&bytes)
            .map_err(|_| Error::Unavailable("remote_control_failed"))?;
        if let Some(code) = value["error"].as_str() {
            return Err(Error::remote(code));
        }
        Ok(value)
    }
}

impl Controller for Callbacks {
    fn event(&self, value: &Value) {
        if !self.input.forward(value) {
            return;
        }
        let _ = self.java.call(|env, object| {
            let bytes = env.byte_array_from_slice(value.to_string().as_bytes())?;
            env.call_method(
                object,
                jni_str!("onEvent"),
                jni_sig!("([B)V"),
                &[(&bytes).into()],
            )?;
            Ok(())
        });
    }
    fn sign(&self, message: &[u8]) -> Result<[u8; 64]> {
        self.java
            .call(|env, object| {
                let bytes = env.byte_array_from_slice(message)?;
                let result = env
                    .call_method(
                        object,
                        jni_str!("sign"),
                        jni_sig!("([B)[B"),
                        &[(&bytes).into()],
                    )?
                    .l()?;
                let array = env.cast_local::<JByteArray>(result)?;
                bounded_bytes(env, &array, 64)
            })
            .ok()
            .flatten()
            .and_then(|bytes| bytes.try_into().ok())
            .ok_or(Error::Forbidden)
    }
    fn input(&self) -> &InputQueue {
        &self.input.queue
    }
    fn supports_av1(&self) -> bool {
        self.java
            .call(|env, object| {
                env.call_method(object, jni_str!("supportsAv1"), jni_sig!("()Z"), &[])?
                    .z()
            })
            .unwrap_or(false)
    }
    fn format(&self, width: u32, height: u32, fps: u32, caps: u32, codec: Codec) -> Result<()> {
        let args = [width, height, fps, caps, codec as u32].map(|v| JValue::Int(v as i32));
        if self.active()
            && self
                .java
                .call(|env, object| {
                    env.call_method(object, jni_str!("onFormat"), jni_sig!("(IIIII)Z"), &args)?
                        .z()
                })
                .unwrap_or(false)
        {
            Ok(())
        } else {
            Err(Error::Unavailable("remote_decoder_unavailable"))
        }
    }
    fn video(&self, bytes: &mut Vec<u8>, time: i64) -> Result<bool> {
        // Do not copy a frame across JNI until there is room in MediaCodec's feed queue.
        match self.java.call(|env, object| {
            let state = env
                .call_method(object, jni_str!("onVideoReady"), jni_sig!("()I"), &[])?
                .i()?;
            if state != 0 {
                return Ok(state);
            }
            let bytes = env.byte_array_from_slice(bytes)?;
            env.call_method(
                object,
                jni_str!("onVideo"),
                jni_sig!("([BJ)I"),
                &[(&bytes).into(), JValue::Long(time)],
            )?
            .i()
        }) {
            Ok(0) => Ok(true),
            Ok(1) => Ok(false),
            _ => Err(Error::Unavailable("remote_decoder_failed")),
        }
    }
    fn audio(&self, bytes: Vec<u8>) {
        let _ = self.java.call(|env, object| {
            let bytes = env.byte_array_from_slice(&bytes)?;
            env.call_method(
                object,
                jni_str!("onAudio"),
                jni_sig!("([B)Z"),
                &[(&bytes).into()],
            )?
            .z()
        });
    }
}

impl Session {
    fn run(&self, id: i64) {
        let _ = netgo_core::runtime().block_on(self.viewer.run());
        self.callbacks.active.store(false, Ordering::Release);
        SESSIONS.remove(id);
        let _ = self.callbacks.java.call(|env, object| {
            env.call_method(object, jni_str!("onClosed"), jni_sig!("()V"), &[])?;
            Ok(())
        });
    }
}

#[unsafe(no_mangle)]
extern "system" fn Java_org_netgo_client_NativeRemote_startNative(
    mut env: EnvUnowned,
    object: JObject,
    site: JString,
    host: JString,
    caps: i32,
    direct: bool,
    password: JByteArray,
) -> i64 {
    env.with_env(|env| -> JniResult<_> {
        let site = site.try_to_string(env)?;
        let host = host.try_to_string(env)?;
        if site.is_empty() != direct || site.len() > 63 || host.is_empty() || host.len() > 128 {
            return Ok(0);
        }
        let mode = if direct {
            let Some(identity) = IDENTITY.get().cloned() else {
                return Ok(0);
            };
            let Ok(mode) = ViewerMode::direct(identity, &host) else {
                return Ok(0);
            };
            mode
        } else {
            ViewerMode::Site { site, host }
        };
        let callbacks = Arc::new(Callbacks {
            java: Java::new(env, &object)?,
            caps: caps as u32,
            active: AtomicBool::new(true),
            input: ViewerInput::default(),
        });
        let Some(secret) = bounded_bytes(
            env,
            &password,
            netgo_core::remote::device::MAX_ACCESS_PASSWORD_BYTES,
        )?
        else {
            return Ok(0);
        };
        let secret = zeroize::Zeroizing::new(secret);
        let Ok(viewer) = Viewer::with_access(callbacks.clone(), mode, &secret) else {
            return Ok(0);
        };
        let session = Arc::new(Session { viewer, callbacks });
        let id = SESSIONS.insert(session.clone());
        if std::thread::Builder::new()
            .name("netgo-viewer".into())
            .spawn(move || session.run(id))
            .is_err()
        {
            SESSIONS.remove(id);
            return Ok(0);
        }
        Ok(id)
    })
    .resolve::<ThrowRuntimeExAndDefault>()
}

#[unsafe(no_mangle)]
extern "system" fn Java_org_netgo_client_NativeRemote_cancelNative(
    mut env: EnvUnowned,
    _: JObject,
    id: i64,
) {
    env.with_env(|_| -> JniResult<_> {
        if let Some(session) = SESSIONS.get(id) {
            session.callbacks.active.store(false, Ordering::Release);
            session.viewer.stop.cancel();
        }
        Ok(())
    })
    .resolve::<ThrowRuntimeExAndDefault>()
}

fn submit(
    mut env: EnvUnowned,
    id: i64,
    data: JByteArray,
    limit: usize,
    send: impl FnOnce(&Session, &[u8]) -> Result<()>,
) -> bool {
    env.with_env(|env| -> JniResult<_> {
        let Some(session) = SESSIONS.get(id).filter(|v| v.callbacks.active()) else {
            return Ok(false);
        };
        let Some(bytes) = bounded_bytes(env, &data, limit)? else {
            return Ok(false);
        };
        Ok(send(&session, &bytes).is_ok())
    })
    .resolve::<ThrowRuntimeExAndDefault>()
}

#[unsafe(no_mangle)]
extern "system" fn Java_org_netgo_client_NativeRemote_inputNative(
    env: EnvUnowned,
    _: JObject,
    id: i64,
    data: JByteArray,
) -> bool {
    submit(env, id, data, input::BATCH_LIMIT, |session, bytes| {
        session
            .callbacks
            .input
            .queue
            .push(serde_json::from_slice(bytes)?)
    })
}
#[unsafe(no_mangle)]
extern "system" fn Java_org_netgo_client_NativeRemote_commandNative(
    env: EnvUnowned,
    _: JObject,
    id: i64,
    data: JByteArray,
) -> bool {
    submit(env, id, data, MAX_CONTROL_BODY_BYTES, |session, bytes| {
        session.viewer.command(serde_json::from_slice(bytes)?)
    })
}

#[unsafe(no_mangle)]
extern "system" fn Java_org_netgo_client_NativeRemote_00024Companion_initializeIdentityNative(
    mut env: EnvUnowned,
    _: JObject,
    seed: JByteArray,
) -> bool {
    env.with_env(|env| -> JniResult<_> {
        let Some(bytes) = bounded_bytes(env, &seed, 32)? else {
            return Ok(false);
        };
        let bytes = zeroize::Zeroizing::new(bytes);
        let Ok(seed) = bytes.as_slice().try_into() else {
            return Ok(false);
        };
        let candidate = Identity::new(seed);
        Ok(IDENTITY.get_or_init(|| candidate.clone()).code == candidate.code)
    })
    .resolve::<ThrowRuntimeExAndDefault>()
}
#[unsafe(no_mangle)]
extern "system" fn Java_org_netgo_client_NativeRemote_00024Companion_deviceCodeNative<'a>(
    mut env: EnvUnowned<'a>,
    _: JObject,
) -> JString<'a> {
    env.with_env(|env| {
        env.new_string(
            IDENTITY
                .get()
                .and_then(|v| v.code.to_str().ok())
                .unwrap_or(""),
        )
    })
    .resolve::<ThrowRuntimeExAndDefault>()
}
#[unsafe(no_mangle)]
extern "system" fn Java_org_netgo_client_NativeRemote_00024Companion_invitationAddressNative<'a>(
    mut env: EnvUnowned<'a>,
    _: JObject,
    invitation: JString,
) -> JString<'a> {
    env.with_env(|env| -> JniResult<_> {
        let value = invitation.try_to_string(env)?;
        match IDENTITY
            .get()
            .and_then(|identity| identity.destination(&value).ok())
        {
            Some((address, _)) => env.new_string(address.ip().to_string()),
            None => Ok(JString::default()),
        }
    })
    .resolve::<ThrowRuntimeExAndDefault>()
}
#[unsafe(no_mangle)]
extern "system" fn Java_org_netgo_client_NativeRemote_00024Companion_fileNameValidNative(
    mut env: EnvUnowned,
    _: JObject,
    name: JByteArray,
) -> bool {
    env.with_env(|env| -> JniResult<_> {
        Ok(bounded_bytes(env, &name, 240)?
            .is_some_and(|bytes| std::str::from_utf8(&bytes).is_ok_and(files::valid_name)))
    })
    .resolve::<ThrowRuntimeExAndDefault>()
}
#[unsafe(no_mangle)]
extern "system" fn Java_org_netgo_client_NativeRemote_00024Companion_textLimitNative(
    _: EnvUnowned,
    _: JObject,
) -> i32 {
    input::TEXT_LIMIT as i32
}
