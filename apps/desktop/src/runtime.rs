//! UI-independent session ownership. Sessions publish state through a watch channel.
use crate::Edition;
use netgo_core::{
    client::ClientRequest,
    remote::{
        device::Device,
        engine::{Host, HostMode, Viewer, ViewerMode},
        input::InputQueue,
        ports::{Allowed, Controller, Endpoint, Sharer},
    },
    rpc::AgentClient,
    vault::{NativeVault, Vault},
};
use netgo_domain::{CAP_AUDIO, CAP_INPUT, CAP_VIEW, Error, Result, crypto};
use serde_json::{Value, json};
use std::{
    collections::VecDeque,
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};
use tokio::sync::watch;

mod frames;
use frames::Frames;
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum SoundState {
    #[default]
    On,
    Muted,
    Unavailable,
}

#[derive(Clone, Default)]
pub struct SessionState {
    pub status: String,
    pub capabilities: u32,
    pub capturing: bool,
    pub sound: SoundState,
    pub input: InputFeedback,
    pub finished: bool,
    pub consent: Option<(u64, String, u32, u64)>,
    pub consent_error: Option<&'static str>,
}
#[derive(Clone, Default, PartialEq, Eq)]
pub struct InputFeedback {
    pub failures: std::collections::BTreeMap<&'static str, String>,
    pub confirmed: bool,
}
impl SessionState {
    fn input_result(&mut self, value: &Value) -> bool {
        if value["action"] != "input" {
            return false;
        }
        let kind = match value["type"].as_str() {
            Some("move") => "指针",
            Some("button") => "鼠标按键",
            Some("wheel") => "滚轮",
            Some("key") => "键盘",
            Some("text") => "文字",
            Some("release") => "释放按键",
            _ => return false,
        };
        if value["skipped"] == true {
            return false;
        }
        if let Some(error) = value["error"].as_str().filter(|error| !error.is_empty()) {
            if self.input.failures.get(kind).is_some_and(|v| v == error) {
                return false;
            }
            self.input.failures.insert(kind, error.into());
            return true;
        }
        if value["done"] != true || value["ignored"] == true {
            return false;
        }
        let recovered = self.input.failures.remove(kind).is_some();
        if value["type"] == "release" {
            return recovered;
        }
        let first = !std::mem::replace(&mut self.input.confirmed, true);
        first || recovered
    }
}
mod callbacks;
mod platform;
mod recovery;
mod startup;

use callbacks::Adapter;
pub use netgo_media::Display;

#[derive(Clone, Copy, Default)]
pub struct ShareSettings {
    pub quality: u32,
    pub display: u64,
    pub prefer_av1: bool,
    pub allow_display_switch: bool,
}
use platform::{DeviceStore, MemoryVault, hostname};
pub struct Runtime {
    pub root: PathBuf,
    agent: Option<AgentClient>,
    pub device: Arc<Device>,
    store: Arc<DeviceStore>,
}
impl Runtime {
    pub fn new(root: PathBuf, edition: Edition, smoke: bool) -> Result<Arc<Self>> {
        std::fs::create_dir_all(&root)?;
        let vault: Arc<dyn Vault> = if smoke {
            Arc::new(MemoryVault::default())
        } else {
            Arc::new(NativeVault::new(root.join("vault")))
        };
        let store = Arc::new(DeviceStore {
            vault,
            startup: startup::LoginStartup::new(&root, edition, smoke)?,
            smoke,
        });
        let device = Arc::new(Device::new(store.clone())?);
        Ok(Arc::new(Self {
            agent: (edition == Edition::Full).then(|| AgentClient {
                endpoint: netgo_core::rpc::endpoint(&root),
                token_file: root.join("agent.token"),
            }),
            root,
            device,
            store,
        }))
    }
    pub fn remote_only(&self) -> bool {
        self.agent.is_none()
    }

    fn network_agent(&self) -> Result<&AgentClient> {
        self.agent
            .as_ref()
            .ok_or(Error::Unavailable("network_service_unavailable"))
    }

    pub async fn execute_request(&self, request: ClientRequest) -> Result<Value> {
        self.network_agent()?.execute_request(request).await
    }
    pub fn login_startup_enabled(&self) -> Result<bool> {
        self.store.startup.enabled(false)
    }
    pub fn set_login_startup(&self, enabled: bool) -> Result<()> {
        let previous = self.store.startup.launch_requested()?;
        self.store.startup.set_launch(enabled)?;
        if !enabled && let Err(error) = self.disable_resume() {
            // Restore the ordinary launch preference if persisting resume fails.
            self.store.startup.set_launch(previous)?;
            return Err(error);
        }
        Ok(())
    }
    pub fn context(self: &Arc<Self>, site: Option<(String, u64)>) -> Arc<Context> {
        let (state, _) = watch::channel(SessionState::default());
        Arc::new(Context {
            runtime: self.clone(),
            site_generation: site.as_ref().map(|v| v.1),
            site: site.map(|v| v.0),
            stop: AtomicBool::new(false),
            state,
            frames: Arc::new(Frames::default()),
            audio: Mutex::default(),
            input: InputQueue::default(),
            #[cfg(all(test, windows))]
            input_sink: Default::default(),
            events: Mutex::default(),
            access: Mutex::default(),
            decision: std::sync::Condvar::new(),
        })
    }
    pub fn view(
        self: &Arc<Self>,
        invitation: &str,
        site: Option<(String, String, u64)>,
        caps: u32,
    ) -> Result<RemoteJob> {
        let context = self.context(site.as_ref().map(|v| (v.0.clone(), v.2)));
        let options = Arc::new(Adapter::viewer(context.clone(), caps));
        let mode = if let Some((site, host, _)) = site {
            ViewerMode::Site { site, host }
        } else {
            ViewerMode::direct(self.device.identity.clone(), invitation)?
        };
        let viewer = Viewer::new(options, mode)?;
        let worker = viewer.clone();
        let owned = context.clone();
        let thread = std::thread::spawn(move || {
            let result = netgo_core::runtime().block_on(worker.run());
            owned.finish(result);
        });
        Ok(RemoteJob {
            context,
            owner: Owner::Viewer(viewer),
            thread: Some(thread),
        })
    }
    pub fn displays() -> Result<Vec<Display>> {
        netgo_media::displays()
    }

    pub fn share(
        self: &Arc<Self>,
        address: &str,
        site: Option<(String, u64)>,
        caps: u32,
        unattended: bool,
        settings: ShareSettings,
    ) -> Result<RemoteJob> {
        let context = self.context(site.clone());
        let mode = if let Some((site, _)) = site {
            HostMode::Site {
                site,
                name: hostname(),
                platform: if cfg!(windows) {
                    "windows"
                } else if cfg!(target_os = "macos") {
                    "macos"
                } else {
                    "linux"
                }
                .into(),
            }
        } else {
            HostMode::Direct {
                identity: self.device.identity.clone(),
                endpoint: std::net::SocketAddr::new(
                    address
                        .parse()
                        .map_err(|_| Error::Invalid("numeric_direct_address_required"))?,
                    29991,
                ),
            }
        };
        let directory = self.root.join("exchange");
        std::fs::create_dir_all(&directory)?;
        let host = Arc::new(Mutex::new(None::<Arc<Host>>));
        let worker = host.clone();
        let owned = context.clone();
        let thread = std::thread::spawn(move || {
            let result = (|| -> Result<()> {
                let options = Arc::new(Adapter::host(owned.clone(), caps, unattended, settings)?);
                let host = Host::new(options, mode, directory.to_string_lossy().into_owned())?;
                {
                    let mut slot = worker
                        .lock()
                        .map_err(|_| Error::Invalid("sharing_failed"))?;
                    if owned.stop.load(Ordering::Acquire) {
                        return Ok(());
                    }
                    *slot = Some(host.clone());
                }
                let result = netgo_core::runtime().block_on(host.run());
                if let Ok(mut slot) = worker.lock() {
                    *slot = None;
                }
                result
            })();
            owned.finish(result);
        });
        Ok(RemoteJob {
            context,
            owner: Owner::Host(host),
            thread: Some(thread),
        })
    }
}
#[derive(Default)]
struct AccessRequest {
    id: u64,
    choice: Option<(u32, u32)>,
}
pub struct Context {
    runtime: Arc<Runtime>,
    pub site: Option<String>,
    site_generation: Option<u64>,
    pub stop: AtomicBool,
    pub state: watch::Sender<SessionState>,
    pub frames: Arc<Frames>,
    audio: Mutex<netgo_media::AudioOutput>,
    pub input: InputQueue,
    #[cfg(all(test, windows))]
    pub input_sink: std::sync::OnceLock<std::sync::mpsc::SyncSender<netgo_domain::RemoteInput>>,
    events: Mutex<VecDeque<Value>>,
    access: Mutex<AccessRequest>,
    decision: std::sync::Condvar,
}
impl Context {
    pub fn toggle_audio(&self) {
        if let Ok(mut output) = self.audio.lock() {
            self.state.send_if_modified(|state| {
                if state.capabilities & CAP_AUDIO == 0 || self.stop.load(Ordering::Acquire) {
                    return false;
                }
                output.mute();
                state.sound = if state.sound == SoundState::On {
                    SoundState::Muted
                } else {
                    SoundState::On
                };
                true
            });
        }
    }

    fn stop_audio(&self) {
        if let Ok(mut output) = self.audio.lock() {
            output.mute();
        }
    }

    // Packet arrival and the session tick both observe asynchronous device failures.
    // Retry only after the user explicitly asks, avoiding an open loop on a missing device.
    fn play_audio(&self, packet: Option<Vec<u8>>) {
        let Ok(mut output) = self.audio.lock() else {
            return;
        };
        {
            let state = self.state.borrow();
            if self.stop.load(Ordering::Acquire)
                || state.capabilities & CAP_AUDIO == 0
                || state.sound != SoundState::On
            {
                return;
            }
        }
        if !output.available() || packet.is_some_and(|bytes| output.push(bytes).is_err()) {
            output.mute();
            self.state
                .send_modify(|state| state.sound = SoundState::Unavailable);
        }
    }

    pub fn decide(&self, id: u64, caps: u32, days: u32) {
        if let Ok(mut access) = self.access.lock()
            && access.id == id
            && access.choice.is_none()
        {
            access.choice = Some((caps, days));
            self.decision.notify_one();
        }
    }
    pub fn take_events(&self) -> VecDeque<Value> {
        self.events
            .lock()
            .map(|mut pending| std::mem::take(&mut *pending))
            .unwrap_or_default()
    }
    pub fn report_input_error(&self, kind: &str, error: Error) {
        let event = json!({"action":"input","type":kind,"error":error.to_string()});
        self.state
            .send_if_modified(|state| state.input_result(&event));
    }
    fn finish(&self, result: Result<()>) {
        self.stop.store(true, Ordering::Release);
        self.stop_audio();
        self.state.send_modify(|state| {
            state.finished = true;
            state.consent = None;
            state.capabilities = 0;
            state.input = InputFeedback::default();
            state.status = match result {
                Ok(()) | Err(Error::Cancelled) => "remote_disconnected".into(),
                Err(Error::Forbidden) => "remote_view_forbidden".into(),
                Err(error) => error.to_string(),
            };
        });
    }
}
enum Owner {
    Viewer(Arc<Viewer>),
    Host(Arc<Mutex<Option<Arc<Host>>>>),
}
pub struct RemoteJob {
    pub context: Arc<Context>,
    owner: Owner,
    thread: Option<std::thread::JoinHandle<()>>,
}
impl RemoteJob {
    pub fn shutdown(mut self) {
        self.stop();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
    pub fn command(&self, request: netgo_core::remote::engine::ViewerCommand) -> Result<()> {
        match &self.owner {
            Owner::Viewer(viewer) => viewer.command(request),
            _ => Err(Error::Invalid("viewer_required")),
        }
    }
    pub fn stop(&self) {
        {
            let _access = self
                .context
                .access
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            self.context.stop.store(true, Ordering::Release);
            self.context.decision.notify_all();
        }
        self.context.stop_audio();
        match &self.owner {
            Owner::Viewer(viewer) => viewer.stop.cancel(),
            Owner::Host(host) => {
                if let Ok(host) = host.lock()
                    && let Some(host) = host.as_ref()
                {
                    host.stop.cancel();
                }
            }
        }
    }
}
impl Drop for RemoteJob {
    fn drop(&mut self) {
        self.stop();
        if let Some(thread) = self.thread.take() {
            // Every UI removal must cancel its session without waiting for
            // capture, codec or network teardown on the event thread.
            netgo_core::runtime().spawn_blocking(move || {
                let _ = thread.join();
            });
        }
    }
}

#[cfg(test)]
mod lifecycle_tests {
    use super::*;

    #[test]
    fn failed_input_remains_visible_until_an_action_succeeds() {
        let mut state = SessionState::default();
        assert!(state.input_result(&json!({
            "action":"input", "type":"button", "done":true, "error":"remote_input_denied"
        })));
        assert_eq!(state.input.failures["鼠标按键"], "remote_input_denied");
        assert!(!state.input_result(&json!({"action":"input", "type":"release", "done":true})));
        assert!(state.input_result(&json!({"action":"input","type":"release","done":true,"error":"remote_input_unavailable"})));
        assert!(state.input_result(&json!({"action":"input","type":"release","done":true})));
        assert!(!state.input.confirmed);
        assert!(
            !state.input_result(&json!({"action":"input","type":"key","done":true,"skipped":true}))
        );
        assert!(!state.input_result(
            &json!({"action":"input", "type":"button", "done":true, "ignored":true})
        ));
        assert!(!state.input_result(&json!({"action":"video.stats", "done":true})));
        assert!(state.input_result(&json!({"action":"input","type":"key","done":true})));
        assert!(!state.input_result(&json!({"action":"input","type":"move","done":true})));
        assert_eq!(state.input.failures["鼠标按键"], "remote_input_denied");
        assert!(state.input_result(&json!({"action":"input", "type":"button", "done":true})));
        assert!(state.input.failures.is_empty());
    }

    #[test]
    fn dropping_a_job_cancels_and_wakes_a_pending_consent_request() {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../.cache/tests/desktop-lifecycle")
            .join(std::process::id().to_string());
        let runtime = Runtime::new(root.clone(), Edition::Full, true).unwrap();
        let context = runtime.context(None);
        let worker = context.clone();
        let (completed, received) = std::sync::mpsc::channel();
        let thread = std::thread::spawn(move || {
            let access = worker.access.lock().unwrap();
            let _access = worker
                .decision
                .wait_while(access, |_| !worker.stop.load(Ordering::Acquire))
                .unwrap();
            completed.send(()).unwrap();
        });
        drop(RemoteJob {
            context: context.clone(),
            owner: Owner::Host(Arc::default()),
            thread: Some(thread),
        });
        received
            .recv_timeout(std::time::Duration::from_secs(2))
            .expect("dropping a session must wake pending consent and stop its worker");
        assert!(context.stop.load(Ordering::Acquire));
        drop(context);
        drop(runtime);
        std::fs::remove_dir_all(root).unwrap();
    }
}
