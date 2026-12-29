use super::*;
use crate::tray::Command;

impl Workspace {
    pub(super) fn initialize_tray(&mut self, cx: &mut Context<Self>) {
        self.login_startup = self.runtime.login_startup_enabled().unwrap_or(false);
        match crate::tray::Tray::new() {
            Ok((tray, mut commands)) => {
                self.tray = Some(tray);
                self.sync_tray();
                cx.spawn(async move |this, cx| {
                    while let Some(command) = commands.recv().await {
                        if this
                            .update(cx, |this, cx| this.tray_command(command, cx))
                            .is_err()
                        {
                            break;
                        }
                    }
                })
                .detach();
            }
            Err(error) => {
                self.message = format!("系统托盘不可用，关闭主窗口后将保留在任务栏：{error}")
            }
        }
    }

    pub(super) fn close_to_tray(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.minimize_on_close {
            crate::tray::hide(window, self.tray.is_some());
        } else {
            self.quit(cx);
        }
    }

    pub(super) fn show_main(&self, cx: &mut Context<Self>) {
        let _ = self.main_window.update(cx, |_, window, cx| {
            crate::tray::restore(window);
            cx.activate(true);
        });
    }

    pub(super) fn sync_tray(&mut self) {
        if let Some(tray) = &mut self.tray {
            tray.sync(self.sharing.is_some(), !self.site_share, self.login_startup);
        }
    }

    pub(super) fn set_login_startup(&mut self, enabled: bool, cx: &mut Context<Self>) {
        self.message = match self.runtime.set_login_startup(enabled) {
            Ok(()) => String::new(),
            Err(error) => format!("无法更新登录启动设置：{}", human(&error.to_string())),
        };
        self.login_startup = self.runtime.login_startup_enabled().unwrap_or(false);
        self.sync_tray();
        cx.notify();
    }

    pub(super) fn stop_sharing(&mut self, cx: &mut Context<Self>) {
        self.sharing.take();
        self.sharing_state = SessionState::default();
        self.unattended = false;
        self.sync_tray();
        cx.notify();
    }

    fn tray_command(&mut self, command: Command, cx: &mut Context<Self>) {
        match command {
            Command::Show => self.show_main(cx),
            Command::Share | Command::Settings => {
                self.page = if matches!(command, Command::Share) {
                    Page::Sharing
                } else {
                    Page::Settings
                };
                self.show_main(cx);
            }
            Command::CopyInvitation if self.sharing.is_some() && !self.site_share => {
                match netgo_core::remote::device::invitation(
                    &self.runtime.device.identity,
                    &self.shared_address,
                    29991,
                    "",
                ) {
                    Ok(invitation) => cx.write_to_clipboard(ClipboardItem::new_string(invitation)),
                    Err(error) => {
                        self.message = human(&error.to_string());
                        self.show_main(cx);
                    }
                }
            }
            Command::StopSharing => self.stop_sharing(cx),
            Command::ToggleStartup => {
                self.set_login_startup(!self.login_startup, cx);
            }
            Command::Quit => self.quit(cx),
            Command::CopyInvitation => {}
        }
        self.sync_tray();
        cx.notify();
    }
}
