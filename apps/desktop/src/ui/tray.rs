use super::*;
use crate::tray::Command;

impl Workspace {
    pub(super) fn initialize_tray(&mut self, cx: &mut Context<Self>) {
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
        let _ = self.main_window.update(cx, |_, window, _cx| {
            crate::tray::restore(window);
            #[cfg(not(windows))]
            _cx.activate(true);
        });
    }

    pub(super) fn sync_tray(&mut self) {
        let copy = self.can_copy_invitation();
        if let Some(tray) = &mut self.tray {
            tray.sync(
                self.sharing.is_some() || self.recovery_task.is_some(),
                copy,
                self.login_startup,
            );
        }
    }

    pub(super) fn stop_sharing(&mut self, cx: &mut Context<Self>) {
        self.cancel_recovery();
        self.sharing.take();
        self.sharing_state = SessionState::default();
        self.unattended = false;
        self.message = "已停止本次共享和重试。登录恢复设置保持不变。".into();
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
                self.refresh_device_settings(cx);
                self.show_main(cx);
            }
            Command::CopyInvitation => self.copy_invitation(cx),
            Command::StopSharing => self.stop_sharing(cx),
            Command::ToggleStartup => {
                self.set_login_startup(!self.login_startup, cx);
            }
            Command::Quit => self.quit(cx),
        }
        self.sync_tray();
        cx.notify();
    }
}
