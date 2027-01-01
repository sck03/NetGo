#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]
#[cfg(all(target_os = "macos", not(target_arch = "aarch64")))]
compile_error!("NetGo macOS desktop supports only Apple Silicon (arm64)");

extern crate gpui_kit as gpui;
mod runtime;
mod tray;
mod ui;
use clap::Parser;
use gpui_kit::assets::{Assets, icon_assets};
use gpui_kit::*;
use std::{borrow::Cow, path::PathBuf};

icon_assets!(
    NavigationIcons,
    [
        Link,
        Monitor,
        MonitorUp,
        ArrowRightLeft,
        Network,
        RefreshCw,
        Power,
        ArrowRight,
        ChevronUp,
        ChevronDown,
        Settings,
        X
    ]
);
struct DesktopAssets;
// Keep application/session state alive independently of window visibility.
struct ApplicationOwner {
    _workspace: Entity<ui::Workspace>,
    window: AnyWindowHandle,
}
impl Global for ApplicationOwner {}
impl AssetSource for DesktopAssets {
    fn load(&self, path: &str) -> gpui::Result<Option<Cow<'static, [u8]>>> {
        if path == "netgo.svg" {
            return Ok(Some(Cow::Borrowed(include_bytes!(
                "../../../assets/netgo.svg"
            ))));
        }
        if let Some(svg) = NavigationIcons.load(path)? {
            return Ok(Some(svg));
        }
        Assets.load(path)
    }
    fn list(&self, path: &str) -> gpui::Result<Vec<SharedString>> {
        let mut names = Assets.list(path)?;
        names.extend(NavigationIcons.list(path)?);
        if "netgo.svg".starts_with(path) {
            names.push("netgo.svg".into());
        }
        names.sort();
        names.dedup();
        Ok(names)
    }
}
#[derive(Parser)]
#[command(version, about = "NetGo desktop")]
struct Args {
    #[arg(long)]
    remote_only: bool,
    #[arg(long)]
    data_dir: Option<PathBuf>,
    #[arg(long)]
    smoke: bool,
    #[arg(long)]
    resume_sharing: bool,
    #[arg(long)]
    background: bool,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Edition {
    Full,
    Remote,
}

impl Edition {
    fn resolve(executable: &std::path::Path, remote_only: bool) -> Self {
        let name = executable.file_stem().unwrap_or_default();
        if remote_only
            || name.eq_ignore_ascii_case("NetGoRemote")
            || name.eq_ignore_ascii_case("netgo-remote")
        {
            Self::Remote
        } else {
            Self::Full
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Full => "NetGo",
            Self::Remote => "NetGoRemote",
        }
    }

    fn app_id(self) -> &'static str {
        match self {
            Self::Full => "org.netgo.client",
            Self::Remote => "org.netgo.remote",
        }
    }
}

fn default_root(edition: Edition) -> PathBuf {
    let name = edition.name();
    #[cfg(windows)]
    {
        PathBuf::from(std::env::var_os("APPDATA").unwrap_or_else(|| ".".into())).join(name)
    }
    #[cfg(target_os = "macos")]
    {
        PathBuf::from(std::env::var_os("HOME").unwrap_or_else(|| ".".into()))
            .join("Library/Application Support")
            .join(name)
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let root = std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                PathBuf::from(std::env::var_os("HOME").unwrap_or_else(|| ".".into()))
                    .join(".local/share")
            });
        root.join(name)
    }
}
fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        // Let the focused remote picture receive Tab events before local form traversal.
        KeyBinding::new("tab", NoAction, Some("RemotePicture")),
        KeyBinding::new("shift-tab", NoAction, Some("RemotePicture")),
        KeyBinding::new("f11", ui::Fullscreen, None),
        KeyBinding::new("ctrl-l", ui::SearchDevices, Some("Workspace")),
        KeyBinding::new("cmd-l", ui::SearchDevices, Some("Workspace")),
        KeyBinding::new("ctrl-shift-t", ui::ShowTransfers, Some("Workspace")),
        KeyBinding::new("ctrl-alt-shift-t", ui::ShowTransfers, Some("Viewer")),
        KeyBinding::new("ctrl-alt-shift-z", ui::ReleaseKeys, Some("Viewer")),
        KeyBinding::new("cmd-w", ui::CloseViewer, Some("Viewer")),
        KeyBinding::new("alt-f4", ui::CloseViewer, Some("Viewer")),
        KeyBinding::new("ctrl-q", ui::Quit, Some("Workspace")),
        KeyBinding::new("cmd-q", ui::Quit, Some("Workspace")),
    ]);
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args = Args::parse();
    let edition = Edition::resolve(&std::env::current_exe()?, args.remote_only);
    let root = args.data_dir.unwrap_or_else(|| default_root(edition));
    let runtime = runtime::Runtime::new(root, edition, args.smoke)?;
    let application = gpui_kit::application().with_assets(DesktopAssets);
    application.on_reopen(|cx| {
        if let Some(owner) = cx.try_global::<ApplicationOwner>() {
            let window = owner.window;
            let _ = window.update(cx, |_, window, _cx| {
                tray::restore(window);
                #[cfg(not(windows))]
                _cx.activate(true);
            });
        }
    });
    application.run(move |cx| {
        gpui_kit::init(cx);
        ui::set_theme(ui::is_dark(cx.window_appearance()), None, cx);
        bind_keys(cx);
        let preferred = size(px(1080.), px(720.));
        let initial = cx
            .primary_display()
            .map(|display| {
                let area = display.visible_bounds().size;
                size(
                    preferred.width.min(area.width - px(48.)),
                    preferred.height.min(area.height - px(64.)),
                )
            })
            .unwrap_or(preferred);
        let bounds = WindowBounds::centered(None, initial, cx);
        let opened = gpui_kit::open_window(
            WindowOptions {
                app_id: Some(edition.app_id().into()),
                window_bounds: Some(bounds),
                window_min_size: Some(size(px(780.), px(520.))),
                ..ui::window_options()
            },
            cx,
            move |window, cx| {
                cx.new(|cx| {
                    ui::Workspace::new(runtime, args.resume_sharing, args.background, window, cx)
                })
            },
        );
        cx.spawn(async move |cx| {
            let (window, workspace) = opened.await?;
            cx.update(|cx| {
                cx.set_global(ApplicationOwner {
                    _workspace: workspace,
                    window,
                })
            });
            gpui::Result::<()>::Ok(())
        })
        .detach_and_log_err(cx);
        cx.activate(true);
    });
    Ok(())
}
