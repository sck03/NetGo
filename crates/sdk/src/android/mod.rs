//! Kotlin bindings. No raw native addresses cross the Java boundary.
#[cfg(feature = "android-vpn")]
mod client;
mod remote;

use jni::{
    Env, EnvUnowned, JValue, JavaVM,
    errors::{Result as JniResult, ThrowRuntimeExAndDefault},
    jni_sig, jni_str,
    objects::{JByteArray, JObject, JString},
    refs::Global,
};
use netgo_domain::{Error, Result};
use std::{
    collections::BTreeMap,
    sync::{
        Arc, Mutex,
        atomic::{AtomicI64, Ordering},
    },
};

struct Registry<T>(Mutex<BTreeMap<i64, Arc<T>>>);

impl<T> Registry<T> {
    const fn new() -> Self {
        Self(Mutex::new(BTreeMap::new()))
    }
    fn insert(&self, value: Arc<T>) -> i64 {
        static NEXT: AtomicI64 = AtomicI64::new(1);
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        self.0
            .lock()
            .unwrap_or_else(|err| err.into_inner())
            .insert(id, value);
        id
    }
    fn get(&self, id: i64) -> Option<Arc<T>> {
        self.0.lock().ok()?.get(&id).cloned()
    }
    fn remove(&self, id: i64) {
        self.0
            .lock()
            .unwrap_or_else(|err| err.into_inner())
            .remove(&id);
    }
}

struct Java {
    vm: JavaVM,
    object: Global<JObject<'static>>,
}
impl Java {
    fn new(env: &Env, object: &JObject) -> JniResult<Self> {
        Ok(Self {
            vm: env.get_java_vm()?,
            object: env.new_global_ref(object)?,
        })
    }
    // attach_current_thread uses a local frame and keeps native workers attached
    // until thread exit. Never leave a pending Java exception on a runtime worker.
    fn call<T>(&self, f: impl FnOnce(&mut Env, &JObject) -> JniResult<T>) -> JniResult<T> {
        self.vm.attach_current_thread(|env| {
            let value = f(env, self.object.as_ref());
            if value.is_err() && env.exception_check() {
                env.exception_clear();
            }
            value
        })
    }
}

fn bounded_bytes(env: &Env, array: &JByteArray, max: usize) -> JniResult<Option<Vec<u8>>> {
    if array.len(env)? > max {
        return Ok(None);
    }
    env.convert_byte_array(array).map(Some)
}
