//! VpnService owns the descriptor and Android Keystore. The core owns the session.
use super::*;
use crate::mobile::{execute, response, storage_account};
use netgo_core::{
    Client,
    network::{AsyncDevice, TunFactory, TunSettings},
    vault::Vault,
};
use std::sync::{RwLock, atomic::AtomicBool};

struct Handle {
    client: Arc<Client>,
    calls: RwLock<()>,
    closing: AtomicBool,
}
static CLIENTS: Registry<Handle> = Registry::new();

impl Vault for Java {
    fn read(&self, scope: &str) -> Result<Option<Vec<u8>>> {
        let bytes = self
            .call(|env, platform| {
                let key = env.new_string(storage_account(scope).to_string_lossy())?;
                let value = env
                    .call_method(
                        platform,
                        jni_str!("readKey"),
                        jni_sig!("(Ljava/lang/String;)[B"),
                        &[(&key).into()],
                    )?
                    .l()?;
                let array = env.cast_local::<JByteArray>(value)?;
                bounded_bytes(env, &array, 65_536)
            })
            .ok()
            .flatten()
            .ok_or(Error::Invalid("platform_storage_failed"))?;
        Ok((!bytes.is_empty()).then_some(bytes))
    }
    fn write(&self, scope: &str, bytes: &[u8]) -> Result<()> {
        self.call(|env, platform| {
            let key = env.new_string(storage_account(scope).to_string_lossy())?;
            let data = env.byte_array_from_slice(bytes)?;
            env.call_method(
                platform,
                jni_str!("writeKey"),
                jni_sig!("(Ljava/lang/String;[B)V"),
                &[(&key).into(), (&data).into()],
            )?;
            Ok(())
        })
        .map_err(|_| Error::Invalid("platform_storage_failed"))
    }
}

#[async_trait::async_trait]
impl TunFactory for Java {
    async fn open(&self, settings: &TunSettings) -> Result<Arc<AsyncDevice>> {
        let json = serde_json::to_vec(settings)?;
        let fd = self
            .call(|env, platform| {
                let bytes = env.byte_array_from_slice(&json)?;
                env.call_method(
                    platform,
                    jni_str!("configureNative"),
                    jni_sig!("([B)J"),
                    &[(&bytes).into()],
                )?
                .j()
            })
            .ok()
            .and_then(|fd| i32::try_from(fd).ok())
            .filter(|&fd| fd >= 0)
            .ok_or(Error::Invalid("native_vpn_configuration_failed"))?;
        // SAFETY: VpnService hands off a detached ParcelFileDescriptor to this device.
        Ok(Arc::new(unsafe { AsyncDevice::from_fd(fd)? }))
    }
    async fn configure(&self, _: &mut TunSettings, _: &AsyncDevice) -> Result<()> {
        // VpnService establishes its routes and DNS atomically with the descriptor.
        Ok(())
    }
    async fn close(&self, _: &mut TunSettings, _: &AsyncDevice) -> Result<()> {
        Ok(())
    }
    fn protect_socket(&self, fd: i32) -> Result<()> {
        if self
            .call(|env, platform| {
                env.call_method(
                    platform,
                    jni_str!("protectSocket"),
                    jni_sig!("(I)Z"),
                    &[JValue::Int(fd)],
                )?
                .z()
            })
            .unwrap_or(false)
        {
            Ok(())
        } else {
            Err(Error::Invalid("socket_protection_failed"))
        }
    }
}

#[unsafe(no_mangle)]
extern "system" fn Java_org_netgo_runtime_Client_00024Companion_createNative(
    mut env: EnvUnowned,
    _: JObject,
    root: JString,
    platform: JObject,
) -> i64 {
    env.with_env(|env| -> JniResult<_> {
        let platform = Arc::new(Java::new(env, &platform)?);
        let Ok(client) = Client::new(root.try_to_string(env)?.into(), platform.clone(), platform)
        else {
            return Ok(0);
        };
        Ok(CLIENTS.insert(Arc::new(Handle {
            client,
            calls: RwLock::new(()),
            closing: AtomicBool::new(false),
        })))
    })
    .resolve::<ThrowRuntimeExAndDefault>()
}

impl Handle {
    fn execute(
        &self,
        env: &Env,
        input: &JByteArray,
        activity: &JObject,
    ) -> Result<serde_json::Value> {
        let _call = self.calls.read().map_err(|_| Error::Cancelled)?;
        if self.closing.load(Ordering::Acquire) {
            return Err(Error::Invalid("client_closed"));
        }
        let json = bounded_bytes(env, input, netgo_core::client::MAX_ENVELOPE)
            .ok()
            .flatten()
            .ok_or(Error::Invalid("request_too_large"))?;
        let json = zeroize::Zeroizing::new(json);
        if activity.is_null() {
            return execute(&self.client, &json, None);
        }
        let probe = Java::new(env, activity).map_err(|_| Error::Cancelled)?;
        execute(
            &self.client,
            &json,
            Some(&|| {
                !self.closing.load(Ordering::Acquire)
                    && probe
                        .call(|env, object| {
                            env.call_method(
                                object,
                                jni_str!("controlActive"),
                                jni_sig!("()Z"),
                                &[],
                            )?
                            .z()
                        })
                        .unwrap_or(false)
            }),
        )
    }
}

#[unsafe(no_mangle)]
extern "system" fn Java_org_netgo_runtime_Client_executeNative<'a>(
    mut env: EnvUnowned<'a>,
    _: JObject,
    id: i64,
    input: JByteArray,
    activity: JObject,
) -> JByteArray<'a> {
    env.with_env(|env| {
        let result = CLIENTS
            .get(id)
            .ok_or(Error::Invalid("client_closed"))
            .and_then(|handle| handle.execute(env, &input, &activity));
        env.byte_array_from_slice(response(result).to_string().as_bytes())
    })
    .resolve::<ThrowRuntimeExAndDefault>()
}

#[unsafe(no_mangle)]
extern "system" fn Java_org_netgo_runtime_Client_cancelNative(
    mut env: EnvUnowned,
    _: JObject,
    id: i64,
) {
    env.with_env(|_| -> JniResult<()> {
        if let Some(handle) = CLIENTS.get(id) {
            handle.client.cancel();
        }
        Ok(())
    })
    .resolve::<ThrowRuntimeExAndDefault>()
}

#[unsafe(no_mangle)]
extern "system" fn Java_org_netgo_runtime_Client_closeNative<'a>(
    mut env: EnvUnowned<'a>,
    _: JObject,
    id: i64,
) -> JString<'a> {
    env.with_env(|env| {
        if let Some(handle) = CLIENTS.get(id) {
            handle.closing.store(true, Ordering::Release);
            handle.client.cancel();
            let _exclusive = handle.calls.write().unwrap_or_else(|err| err.into_inner());
            // Keep the callback object alive on failure, permitting a shutdown retry.
            if netgo_core::runtime()
                .block_on(handle.client.disconnect())
                .is_err()
            {
                return env.new_string("engine_cleanup_failed");
            }
            CLIENTS.remove(id);
        }
        env.new_string("")
    })
    .resolve::<ThrowRuntimeExAndDefault>()
}
