extern crate gpui_kit as gpui;
mod runtime;
mod ui;
use clap::Parser;
use gpui_kit::*;
use std::path::PathBuf;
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
    resume_direct: bool,
}
fn default_root(remote: bool) -> PathBuf {
    let name = if remote { "NetGoRemote" } else { "NetGo" };
    #[cfg(windows)]
    {
        return PathBuf::from(std::env::var_os("APPDATA").unwrap_or_else(|| ".".into())).join(name);
    }
    #[cfg(target_os = "macos")]
    {
        return PathBuf::from(std::env::var_os("HOME").unwrap_or_else(|| ".".into()))
            .join("Library/Application Support")
            .join(name);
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
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = Args::parse();
    args.remote_only |= std::env::current_exe()
        .ok()
        .and_then(|path| {
            path.file_stem()
                .map(|name| name.to_string_lossy().into_owned())
        })
        .is_some_and(|name| name == "NetGoRemote" || name == "netgo-remote");
    let root = args
        .data_dir
        .unwrap_or_else(|| default_root(args.remote_only));
    let runtime = runtime::Runtime::new(root, args.smoke)?;
    gpui_kit::application()
        .with_assets(gpui_kit::assets::Assets)
        .run(move |cx| {
            gpui_kit::init(cx);
            gpui_kit::component::Theme::change(gpui_kit::component::ThemeMode::Light, None, cx);
            gpui_kit::component::Theme::global_mut(cx).primary = rgb(0x2563eb).into();
            cx.bind_keys([
                KeyBinding::new("f11", ui::Fullscreen, None),
                KeyBinding::new("ctrl-q", ui::Quit, None),
                KeyBinding::new("cmd-q", ui::Quit, None),
            ]);
            let bounds = WindowBounds::centered(None, size(px(1120.), px(660.)), cx);
            gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(bounds),
                    ..Default::default()
                },
                cx,
                move |window, cx| {
                    cx.new(|cx| {
                        ui::Workspace::new(
                            runtime,
                            args.remote_only,
                            args.resume_direct,
                            window,
                            cx,
                        )
                    })
                },
            )
            .detach_and_log_err(cx);
            cx.activate(true);
        });
    Ok(())
}
