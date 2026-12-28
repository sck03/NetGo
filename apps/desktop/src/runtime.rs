//! UI-independent session ownership. Native callbacks publish state through a watch channel.
use libloading::Library;
use netgo_core::{
    remote::{
        callbacks::{ClientOptions, HostOptions},
        device::{Device, DeviceOptions},
        engine::{Host, HostMode, Viewer, ViewerMode},
        input::InputQueue,
    },
    rpc::AgentClient,
    vault::{NativeVault, Vault},
};
use netgo_domain::{CAP_VIEW, Error, Result, crypto};
use serde_json::{Value, json};
use std::{
    collections::VecDeque,
    ffi::{CStr, c_char, c_void},
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};
use tokio::sync::watch;

pub struct Frame {
    pub width: u32,
    pub height: u32,
    pub sequence: u64,
    pub bytes: Mutex<Option<Vec<u8>>>,
}
#[derive(Clone, Default)]
pub struct SessionState {
    pub status: String,
    pub capabilities: u32,
    pub frame: Option<Arc<Frame>>,
    pub finished: bool,
    pub consent: Option<(u64, String, u32)>,
}
mod callbacks;
mod media;
mod platform;

use callbacks::{active, client_options, host_options, select_access};
pub use media::Display;
use media::Media;
use platform::{DeviceStore, MemoryVault, hostname, read_device, startup, write_device};
pub struct Runtime {
    pub root: PathBuf,
    pub agent: AgentClient,
    pub device: Arc<Device>,
    _store: Arc<DeviceStore>,
}
impl Runtime {
    pub fn new(root: PathBuf, smoke: bool) -> Result<Arc<Self>> {
        std::fs::create_dir_all(&root)?;
        let vault: Arc<dyn Vault> = if smoke {
            Arc::new(MemoryVault::default())
        } else {
            Arc::new(NativeVault::new(root.join("vault")))
        };
        let store = Arc::new(DeviceStore {
            vault,
            root: root.clone(),
        });
        let device = Arc::new(Device::new(DeviceOptions {
            struct_size: std::mem::size_of::<DeviceOptions>() as u32,
            abi_version: 1,
            context: Arc::as_ptr(&store).cast_mut().cast(),
            read: Some(read_device),
            write: Some(write_device),
            startup: if smoke { None } else { Some(startup) },
        })?);
        Ok(Arc::new(Self {
            agent: AgentClient {
                endpoint: netgo_core::rpc::endpoint(&root),
                token_file: root.join("agent.token"),
            },
            root,
            device,
            _store: store,
        }))
    }
    pub async fn execute(&self, request: Value) -> Result<Value> {
        self.agent.execute(request).await
    }
    pub fn device_code(&self) -> String {
        self.device.identity.code.to_str().unwrap_or("").into()
    }
    pub fn context(self: &Arc<Self>, site: Option<String>) -> Arc<Context> {
        let (state, _) = watch::channel(SessionState::default());
        Arc::new(Context {
            runtime: self.clone(),
            site,
            stop: AtomicBool::new(false),
            state,
            input: InputQueue::default(),
            media: Mutex::new(None),
            events: Mutex::default(),
            access: Mutex::default(),
        })
    }
    pub fn view(
        self: &Arc<Self>,
        invitation: &str,
        site: Option<(String, String)>,
        caps: u32,
    ) -> Result<RemoteJob> {
        let context = self.context(site.as_ref().map(|v| v.0.clone()));
        let options = client_options(&context, caps);
        let mode = if let Some((site, host)) = site {
            ViewerMode::Site { site, host }
        } else {
            let (endpoint, key) = netgo_core::remote::device::parse_invitation(invitation)?;
            if key == self.device.identity.key.verifying_key().to_bytes() {
                return Err(Error::Invalid("cannot_connect_this_device"));
            }
            ViewerMode::Direct {
                identity: self.device.identity.clone(),
                endpoint,
                key,
            }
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
        Media::displays()
    }

    pub fn share(
        self: &Arc<Self>,
        address: &str,
        site: Option<String>,
        caps: u32,
        unattended: bool,
        quality: u32,
        display: u64,
    ) -> Result<RemoteJob> {
        let context = self.context(site.clone());
        let options = host_options(&context, caps, unattended);
        let mode = if let Some(site) = site {
            HostMode::Site {
                select: Some(select_access),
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
                select: Some(select_access),
            }
        };
        let directory = self.root.join("exchange");
        std::fs::create_dir_all(&directory)?;
        let host = Arc::new(Mutex::new(None::<Arc<Host>>));
        let worker = host.clone();
        let owned = context.clone();
        let thread = std::thread::spawn(move || {
            let result = (|| -> Result<()> {
                let mut actual = caps;
                let pointer = Arc::as_ptr(&owned).cast_mut().cast();
                let prepared = owned.with_media(|media| unsafe {
                    if (media.configure)(media.handle, quality, display) != 0 {
                        return -1;
                    }
                    (media.prepare)(media.handle, caps, Some(active), pointer, &mut actual)
                })?;
                if prepared != 0 || !netgo_domain::capabilities_valid(actual) || actual & !caps != 0
                {
                    return Err(Error::Unavailable("remote_capture_unavailable"));
                }
                let mut options = options;
                options.capabilities = actual;
                let host = Host::new(options, mode, directory.to_string_lossy().into_owned())?;
                if owned.stop.load(Ordering::Acquire) {
                    host.stop.cancel();
                    return Ok(());
                }
                *worker
                    .lock()
                    .map_err(|_| Error::Invalid("sharing_failed"))? = Some(host.clone());
                netgo_core::runtime().block_on(host.run())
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
    pub stop: AtomicBool,
    pub state: watch::Sender<SessionState>,
    pub input: InputQueue,
    media: Mutex<Option<Media>>,
    events: Mutex<VecDeque<Value>>,
    access: Mutex<AccessRequest>,
}
impl Context {
    fn with_media<T>(&self, operation: impl FnOnce(&mut Media) -> T) -> Result<T> {
        let mut media = self
            .media
            .lock()
            .map_err(|_| Error::Unavailable("platform_media_unavailable"))?;
        if media.is_none() {
            *media = Some(Media::new()?);
        }
        Ok(operation(media.as_mut().expect("created")))
    }
    pub fn decide(&self, id: u64, caps: u32, days: u32) {
        if let Ok(mut access) = self.access.lock()
            && access.id == id
            && access.choice.is_none()
        {
            access.choice = Some((caps, days));
        }
    }
    pub fn take_events(&self) -> VecDeque<Value> {
        self.events
            .lock()
            .map(|mut pending| std::mem::take(&mut *pending))
            .unwrap_or_default()
    }
    pub fn report_input_error(&self, error: Error) {
        if let Ok(mut events) = self.events.lock()
            && events.len() < 128
        {
            events.push_back(json!({"action":"input","error":error.to_string()}));
        }
        self.state.send_modify(|_| {});
    }
    fn finish(&self, result: Result<()>) {
        self.media.lock().ok().and_then(|mut media| media.take());
        self.state.send_modify(|state| {
            state.finished = true;
            state.consent = None;
            state.frame = None;
            state.capabilities = 0;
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
    pub fn command(&self, request: Value) -> Result<()> {
        match &self.owner {
            Owner::Viewer(viewer) => viewer.command(request),
            _ => Err(Error::Invalid("viewer_required")),
        }
    }
    pub fn stop(&self) {
        self.context.stop.store(true, Ordering::Release);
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
            std::thread::spawn(move || {
                let _ = thread.join();
            });
        }
    }
}
