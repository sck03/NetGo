//! SCM adapter for the optional network service. No interactive desktop work.
use netgo_core::rpc::system::{Installation, NAME, Session};
use netgo_domain::{Error, Result};
use std::{ffi::OsString, time::Duration};
use tokio_util::sync::CancellationToken;
use windows_service::{
    define_windows_service,
    service::{
        ServiceControl, ServiceControlAccept, ServiceExitCode, ServiceState, ServiceStatus,
        ServiceType, SessionChangeReason,
    },
    service_control_handler::{self, ServiceControlHandlerResult as Reply, ServiceStatusHandle},
    service_dispatcher,
};

define_windows_service!(entry, run);

pub(super) fn dispatch() -> windows_service::Result<()> {
    service_dispatcher::start(NAME, entry)
}

fn report(handle: ServiceStatusHandle, state: ServiceState, failed: bool) -> Result<()> {
    let pending = matches!(
        state,
        ServiceState::StartPending | ServiceState::StopPending
    );
    let controls_accepted = if state == ServiceState::Running {
        ServiceControlAccept::STOP
            | ServiceControlAccept::PRESHUTDOWN
            | ServiceControlAccept::SESSION_CHANGE
    } else {
        ServiceControlAccept::empty()
    };
    handle
        .set_service_status(ServiceStatus {
            service_type: ServiceType::OWN_PROCESS,
            current_state: state,
            controls_accepted,
            exit_code: if failed {
                ServiceExitCode::ServiceSpecific(1)
            } else {
                ServiceExitCode::Win32(0)
            },
            checkpoint: u32::from(pending),
            wait_hint: Duration::from_secs(if pending { 30 } else { 0 }),
            process_id: None,
        })
        .map_err(|_| Error::Unavailable("network_service_status_failed"))
}

fn run(_: Vec<OsString>) {
    let stop = CancellationToken::new();
    let shutdown = stop.clone();
    let session = Session::default();
    let owner = session.clone();
    let Ok(status) = service_control_handler::register(NAME, move |event| {
        match event {
            ServiceControl::Interrogate => {}
            ServiceControl::Stop | ServiceControl::Preshutdown | ServiceControl::Shutdown => {
                stop.cancel()
            }
            ServiceControl::SessionChange(change) => {
                if matches!(
                    change.reason,
                    SessionChangeReason::SessionLogoff
                        | SessionChangeReason::ConsoleDisconnect
                        | SessionChangeReason::RemoteDisconnect
                ) {
                    owner.disconnected(change.notification.session_id);
                }
            }
            _ => return Reply::NotImplemented,
        }
        Reply::NoError
    }) else {
        return;
    };
    let result = serve(status, shutdown, session);
    let _ = report(status, ServiceState::Stopped, result.is_err());
}

fn serve(status: ServiceStatusHandle, shutdown: CancellationToken, session: Session) -> Result<()> {
    report(status, ServiceState::StartPending, false)?;
    let (server, root) = Installation::discover()?
        .ok_or(Error::Invalid("network_service_owner_invalid"))?
        .server(session)?;
    let client = super::create_client(root)?;
    netgo_core::runtime().block_on(server.run(
        client,
        async {
            shutdown.cancelled().await;
            let _ = report(status, ServiceState::StopPending, false);
        },
        || report(status, ServiceState::Running, false),
    ))
}
