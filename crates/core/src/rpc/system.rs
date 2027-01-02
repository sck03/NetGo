//! Optional Windows network-only service. No desktop or input APIs are used.
use super::{AgentClient, AgentServer};
use netgo_domain::{Error, Result};
use std::{os::windows::io::AsRawHandle, path::PathBuf};
use tokio::net::windows::named_pipe::{NamedPipeClient, NamedPipeServer, ServerOptions};
use windows_service::{
    service::{Service, ServiceAccess, ServiceState},
    service_manager::{ServiceManager, ServiceManagerAccess},
};
use windows_sys::Win32::{
    Foundation::{ERROR_PIPE_BUSY, LocalFree},
    Security::{
        Authorization::{ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION},
        SECURITY_ATTRIBUTES,
    },
    System::Pipes::{GetNamedPipeClientSessionId, GetNamedPipeServerProcessId},
    System::RemoteDesktop::{
        WTSActive, WTSConnectState, WTSFreeMemory, WTSQuerySessionInformationW,
    },
};

pub const NAME: &str = "NetGoNetwork";
pub(super) const ENDPOINT: &str = r"\\.\pipe\NetGo-Network-v5";
const UNAVAILABLE: Error = Error::Unavailable("network_service_unavailable");

fn valid_user_sid(sid: &str) -> bool {
    (sid.starts_with("S-1-5-21-") || sid.starts_with("S-1-12-1-"))
        && sid.len() <= 96
        && sid.split('-').count() == 8
        && sid.split('-').skip(1).all(|v| {
            !v.is_empty() && v.bytes().all(|n| n.is_ascii_digit()) && v.parse::<u32>().is_ok()
        })
}

/// Bind the service to one interactive session at a time. A different login
/// logging off must not tear down the current owner's tunnel.
#[derive(Default, Clone)]
pub struct Session(std::sync::Arc<SessionState>);
#[derive(Default)]
struct SessionState {
    id: std::sync::atomic::AtomicU32,
    lost: tokio::sync::Notify,
}
impl Session {
    fn attach(&self, id: u32) -> bool {
        use std::sync::atomic::Ordering;
        id != 0
            && id != u32::MAX
            && match self
                .0
                .id
                .compare_exchange(0, id, Ordering::AcqRel, Ordering::Acquire)
            {
                Ok(_) => true,
                Err(current) => current == id,
            }
    }

    pub fn disconnected(&self, id: u32) {
        use std::sync::atomic::Ordering;
        if id != 0
            && id != u32::MAX
            && self
                .0
                .id
                .compare_exchange(id, u32::MAX, Ordering::AcqRel, Ordering::Acquire)
                .is_ok()
        {
            self.0.lost.notify_one();
        }
    }

    pub(super) async fn lost(&self) {
        self.0.lost.notified().await;
    }

    pub(super) fn reset(&self) {
        self.0.id.store(0, std::sync::atomic::Ordering::Release);
    }
}

pub struct Owner {
    pub(super) sid: String,
    pub(super) session: Session,
}

impl Owner {
    pub(super) fn accepts(&self, pipe: &NamedPipeServer) -> bool {
        let mut id = 0;
        // SAFETY: the connected pipe owns its handle and id is a valid output slot.
        let ok = unsafe { GetNamedPipeClientSessionId(pipe.as_raw_handle(), &mut id) };
        ok != 0 && interactive(id) && self.session.attach(id)
    }
}

fn interactive(id: u32) -> bool {
    let mut data = std::ptr::null_mut();
    let mut bytes = 0;
    // SAFETY: on success the WTS API returns a buffer containing the session
    // state enum. Check the returned size and free the buffer on all successes.
    unsafe {
        if WTSQuerySessionInformationW(
            std::ptr::null_mut(),
            id,
            WTSConnectState,
            &mut data,
            &mut bytes,
        ) == 0
        {
            return false;
        }
        let active = !data.is_null()
            && bytes as usize >= std::mem::size_of::<i32>()
            && data.cast::<i32>().read_unaligned() == WTSActive;
        WTSFreeMemory(data.cast());
        active
    }
}

/// Installer writes the owner marker next to the two executables in Program
/// Files. State and the read-only IPC token have separate ACLs in ProgramData.
pub struct Installation {
    root: PathBuf,
    owner: String,
}

impl Installation {
    pub fn discover() -> Result<Option<Self>> {
        let executable = std::env::current_exe()?;
        let parent = executable
            .parent()
            .ok_or(Error::Invalid("invalid_application_path"))?;
        let owner = match std::fs::read_to_string(parent.join("network-service.owner")) {
            Ok(text) => text.trim().to_owned(),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e.into()),
        };
        if !valid_user_sid(&owner) {
            return Err(Error::Invalid("network_service_owner_invalid"));
        }
        let root = PathBuf::from(std::env::var_os("ProgramData").ok_or(UNAVAILABLE)?).join(NAME);
        Ok(Some(Self { root, owner }))
    }

    pub fn client(&self) -> AgentClient {
        AgentClient {
            endpoint: ENDPOINT.to_owned(),
            token_file: self.root.join("Control/agent.token"),
        }
    }

    pub fn server(self, session: Session) -> Result<(AgentServer, PathBuf)> {
        let directory = self.root.join("State");
        let owner = std::fs::read_to_string(directory.join("owner.sid"))?;
        if owner.trim() != self.owner {
            return Err(Error::Invalid("network_service_owner_invalid"));
        }
        let client = self.client();
        Ok((
            AgentServer {
                endpoint: client.endpoint,
                token_file: client.token_file,
                owner_uid: None,
                owner: Some(Owner {
                    sid: self.owner,
                    session,
                }),
            },
            directory,
        ))
    }
}

fn service(access: ServiceAccess) -> Result<Service> {
    ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CONNECT)
        .and_then(|scm| scm.open_service(NAME, access))
        .map_err(|_| UNAVAILABLE)
}

pub fn start() -> Result<()> {
    service(ServiceAccess::START)
        .and_then(|service| service.start::<&str>(&[]).map_err(|_| UNAVAILABLE))
        .map_err(|_| Error::Unavailable("network_service_start_denied"))
}

/// Overlapping status and control calls may arrive between a successful
/// connect and posting the next listener. Retry only that short busy window.
pub(super) async fn connect(endpoint: &str) -> std::io::Result<NamedPipeClient> {
    let options = tokio::net::windows::named_pipe::ClientOptions::new();
    for delay in [1, 2, 4, 8, 16, 32, 64, 100] {
        match options.open(endpoint) {
            Err(error) if error.raw_os_error() == Some(ERROR_PIPE_BUSY as i32) => {
                tokio::time::sleep(std::time::Duration::from_millis(delay)).await;
            }
            result => return result,
        }
    }
    options.open(endpoint)
}

/// Verify the connected endpoint against SCM before transmitting a token.
/// The service is installed as an own-process service, never a shared host.
pub(super) fn verify_server(pipe: &NamedPipeClient) -> Result<()> {
    let mut pid = 0;
    // SAFETY: pipe owns a connected HANDLE, pid is an initialized output slot.
    if unsafe { GetNamedPipeServerProcessId(pipe.as_raw_handle(), &mut pid) } == 0 || pid == 0 {
        return Err(UNAVAILABLE);
    }
    let status = service(ServiceAccess::QUERY_STATUS)?
        .query_status()
        .map_err(|_| UNAVAILABLE)?;
    if status.current_state != ServiceState::Running || status.process_id != Some(pid) {
        return Err(UNAVAILABLE);
    }
    Ok(())
}

pub(super) fn listen(endpoint: &str, owner: Option<&str>, first: bool) -> Result<NamedPipeServer> {
    let mut options = ServerOptions::new();
    options
        .first_pipe_instance(first)
        .reject_remote_clients(true);
    let Some(owner) = owner else {
        return Ok(options.create(endpoint)?);
    };
    if !valid_user_sid(owner) {
        return Err(Error::Invalid("network_service_owner_invalid"));
    }
    let descriptor: Vec<u16> = format!("D:P(A;;GA;;;SY)(A;;GRGW;;;{owner})\0")
        .encode_utf16()
        .collect();
    let mut attributes = SECURITY_ATTRIBUTES {
        nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
        bInheritHandle: 0,
        lpSecurityDescriptor: std::ptr::null_mut(),
    };
    // SAFETY: SDDL has a single validated numeric user SID and a trailing NUL.
    // Windows allocates a self-relative descriptor that we release after CreateNamedPipe.
    unsafe {
        if ConvertStringSecurityDescriptorToSecurityDescriptorW(
            descriptor.as_ptr(),
            SDDL_REVISION,
            &mut attributes.lpSecurityDescriptor,
            std::ptr::null_mut(),
        ) == 0
        {
            return Err(std::io::Error::last_os_error().into());
        }
        let pipe = options.create_with_security_attributes_raw(
            endpoint,
            std::ptr::from_mut(&mut attributes).cast(),
        );
        LocalFree(attributes.lpSecurityDescriptor);
        Ok(pipe?)
    }
}

#[tokio::test]
async fn session_switch_releases_only_the_active_session() {
    let session = Session::default();
    assert!(!session.attach(0));
    assert!(session.attach(12));
    assert!(!session.attach(13));
    session.disconnected(13);
    tokio::select! {
        biased;
        _ = session.lost() => panic!("unrelated logoff"),
        _ = std::future::ready(()) => {}
    }
    session.disconnected(12);
    session.lost().await;
    assert!(!session.attach(12));
    session.disconnected(12);
    session.reset();
    assert!(session.attach(13));
}

#[test]
fn only_numeric_user_sid_can_be_an_ipc_owner() {
    assert!(valid_user_sid("S-1-5-21-123-456-789-1001"));
    assert!(valid_user_sid("S-1-12-1-1-2-3-4"));
    for invalid in [
        "",
        "S-1-5-18",
        "S-1-5-32-544",
        "S-1-5-21-123-456-789-1001)",
        "S-1-12-1-1-2-3-99999999999",
    ] {
        assert!(!valid_user_sid(invalid));
    }
}
