//! The session bus connection, portal session and PipeWire fd stay alive until
//! the pipeline reaches NULL. Read-only sharing never requests input access.
use super::*;
use ashpd::desktop::{
    Session,
    remote_desktop::{DeviceType, KeyState, RemoteDesktop, SelectDevicesOptions},
    screencast::{
        CursorMode, IsScreencastSession, Screencast, SelectSourcesOptions, SourceType, Stream,
    },
};
use futures_util::StreamExt;
use std::os::fd::{AsRawFd, OwnedFd};
use tokio::{
    task::JoinHandle,
    time::{sleep, timeout},
};

enum Lease {
    View(Arc<Session<Screencast>>),
    Control(RemoteDesktop, Arc<Session<RemoteDesktop>>),
}
pub(super) struct Grant {
    cast: Screencast,
    session: Lease,
    closed: JoinHandle<()>,
    display: Display,
    controls: bool,
    fd: Option<OwnedFd>,
}

async fn watch<T: IsScreencastSession + Send + Sync + 'static>(
    session: Arc<Session<T>>,
) -> Result<JoinHandle<()>> {
    let (ready, started) = tokio::sync::oneshot::channel();
    let task = tokio::spawn(async move {
        if let Ok(closed) = session.receive_closed().await {
            tokio::pin!(closed);
            let _ = ready.send(());
            closed.next().await;
        }
    });
    started.await.map_err(unavailable)?;
    Ok(task)
}
fn monitor(streams: &[Stream]) -> Result<Display> {
    let [stream] = streams else {
        return Err(capture_error());
    };
    let (width, height) = stream.size().ok_or_else(capture_error)?;
    if width < 2
        || height < 2
        || stream
            .source_type()
            .is_some_and(|s| s != SourceType::MONITOR)
    {
        return Err(capture_error());
    }
    Ok(Display {
        id: u64::from(stream.pipe_wire_node_id()),
        left: 0,
        top: 0,
        width: width as u32,
        height: height as u32,
    })
}

impl Grant {
    pub async fn request(input: bool, allowed: &Allowed) -> Result<Self> {
        let pending = timeout(Duration::from_secs(115), Self::select(input));
        tokio::pin!(pending);
        loop {
            if !allowed() {
                return Err(Error::Cancelled);
            }
            tokio::select! {
                reply=&mut pending=>return reply.map_err(unavailable)?,
                _=sleep(Duration::from_millis(100))=>{}
            }
        }
    }
    async fn select(input: bool) -> Result<Self> {
        let bus = zbus::Connection::session().await.map_err(unavailable)?;
        let cast = Screencast::with_connection(bus.clone())
            .await
            .map_err(unavailable)?;
        let sources = SelectSourcesOptions::default()
            .set_multiple(false)
            .set_sources(SourceType::MONITOR)
            .set_cursor_mode(CursorMode::EMBEDDED);
        let (session, closed, display, controls) =
            if input && let Ok(remote) = RemoteDesktop::with_connection(bus).await {
                let session = Arc::new(
                    remote
                        .create_session(Default::default())
                        .await
                        .map_err(unavailable)?,
                );
                let closed = watch(session.clone()).await?;
                let devices = DeviceType::KEYBOARD | DeviceType::POINTER;
                remote
                    .select_devices(
                        &session,
                        SelectDevicesOptions::default().set_devices(devices),
                    )
                    .await
                    .map_err(unavailable)?
                    .response()
                    .map_err(unavailable)?;
                cast.select_sources(&*session, sources)
                    .await
                    .map_err(unavailable)?
                    .response()
                    .map_err(unavailable)?;
                let selection = remote
                    .start(&session, None, Default::default())
                    .await
                    .map_err(unavailable)?
                    .response()
                    .map_err(unavailable)?;
                let display = monitor(selection.streams())?;
                (
                    Lease::Control(remote, session),
                    closed,
                    display,
                    selection.devices().contains(devices),
                )
            } else {
                let session = Arc::new(
                    cast.create_session(Default::default())
                        .await
                        .map_err(unavailable)?,
                );
                let closed = watch(session.clone()).await?;
                cast.select_sources(&*session, sources)
                    .await
                    .map_err(unavailable)?
                    .response()
                    .map_err(unavailable)?;
                let selection = cast
                    .start(&*session, None, Default::default())
                    .await
                    .map_err(unavailable)?
                    .response()
                    .map_err(unavailable)?;
                (
                    Lease::View(session),
                    closed,
                    monitor(selection.streams())?,
                    false,
                )
            };
        Ok(Self {
            cast,
            session,
            closed,
            display,
            controls,
            fd: None,
        })
    }
    pub fn controls(&self) -> bool {
        self.controls
    }
    pub fn display(&self) -> Display {
        self.display
    }
    pub fn active(&self) -> bool {
        !self.closed.is_finished()
    }
    pub async fn source(&mut self) -> Result<String> {
        let fd = timeout(Duration::from_millis(500), async {
            match &self.session {
                Lease::Control(_, s) => {
                    self.cast
                        .open_pipe_wire_remote(&**s, Default::default())
                        .await
                }
                Lease::View(s) => {
                    self.cast
                        .open_pipe_wire_remote(&**s, Default::default())
                        .await
                }
            }
        })
        .await
        .map_err(unavailable)?
        .map_err(unavailable)?;
        let source = format!(
            "pipewiresrc fd={} path={} do-timestamp=true keepalive-time=250",
            fd.as_raw_fd(),
            self.display.id
        );
        self.fd = Some(fd);
        Ok(source)
    }
    pub fn disconnect(&mut self) {
        self.fd = None;
    }
    // Keep the old PipeWire connection alive until its encoder has reached NULL.
    pub fn take_source(&mut self) -> Option<OwnedFd> {
        self.fd.take()
    }
    pub fn restore_source(&mut self, fd: Option<OwnedFd>) {
        self.fd = fd;
    }
    pub async fn close(&self) {
        let _ = timeout(Duration::from_millis(500), async {
            match &self.session {
                Lease::Control(_, s) => s.close().await,
                Lease::View(s) => s.close().await,
            }
        })
        .await;
        self.closed.abort();
    }
    fn input(&self) -> Result<(&RemoteDesktop, &Session<RemoteDesktop>)> {
        match &self.session {
            Lease::Control(remote, session) if self.controls && self.active() => {
                Ok((remote, session))
            }
            _ => Err(Error::Forbidden),
        }
    }
    async fn key(&self, symbol: u32, down: bool) -> Result<()> {
        let (remote, session) = self.input()?;
        timeout(
            Duration::from_millis(100),
            remote.notify_keyboard_keysym(session, symbol as i32, state(down), Default::default()),
        )
        .await
        .map_err(unavailable)?
        .map_err(unavailable)
    }
    pub async fn character(&self, symbol: u32) -> Result<()> {
        let press = self.key(symbol, true).await;
        press.and(self.key(symbol, false).await)
    }
    pub async fn send(&self, event: &Input) -> Result<()> {
        let (remote, session) = self.input()?;
        let display = self.display;
        if let Input::Key {
            code,
            extended,
            down,
        } = *event
        {
            return self.key(keysym(code, extended)?, down).await;
        }
        timeout(Duration::from_millis(100), async {
            match *event {
                Input::Move { x, y } => {
                    remote
                        .notify_pointer_motion_absolute(
                            session,
                            display.id as u32,
                            f64::from(x) * f64::from(display.width - 1) / 65535.,
                            f64::from(y) * f64::from(display.height - 1) / 65535.,
                            Default::default(),
                        )
                        .await
                }
                Input::Button {
                    button: button @ 1..=3,
                    down,
                } => {
                    remote
                        .notify_pointer_button(
                            session,
                            0x10f + i32::from(button),
                            state(down),
                            Default::default(),
                        )
                        .await
                }
                Input::Wheel { delta, horizontal } => {
                    let amount = f64::from(delta) / 8.;
                    let (dx, dy) = if horizontal {
                        (amount, 0.)
                    } else {
                        (0., -amount)
                    };
                    remote
                        .notify_pointer_axis(session, dx, dy, Default::default())
                        .await
                }
                _ => return Err(unsupported()),
            }
            .map_err(unavailable)
        })
        .await
        .map_err(unavailable)?
    }
}
fn state(down: bool) -> KeyState {
    if down {
        KeyState::Pressed
    } else {
        KeyState::Released
    }
}
