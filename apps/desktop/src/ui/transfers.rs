use super::*;

impl Workspace {
    pub(super) fn transfer(&mut self, upload: bool, name: Option<String>, cx: &mut Context<Self>) {
        let Some(job) = &self.viewer else { return };
        let expected = Arc::downgrade(&job.context);
        let (action, required) = if upload {
            ("upload", CAP_UPLOAD)
        } else {
            ("download", CAP_DOWNLOAD)
        };
        cx.spawn(async move |this, cx| {
            let dialog = rfd::AsyncFileDialog::new();
            let file = if upload {
                dialog.set_title("选择要上传的文件").pick_file().await
            } else {
                dialog
                    .set_title("保存下载文件")
                    .set_file_name(name.as_deref().unwrap_or("download"))
                    .save_file()
                    .await
            };
            let Some(file) = file else { return };
            let path = file.path();
            let selected = name.unwrap_or_else(|| file.file_name());
            let _ = this.update(cx, |this, cx| {
                if this.viewer_state.capabilities & required != 0
                    && let Some(job) = &this.viewer
                    && std::ptr::eq(Arc::as_ptr(&job.context), expected.as_ptr())
                {
                    this.command(json!({"action":action,"path":path,"name":selected}), cx);
                }
            });
        })
        .detach();
    }
    pub(super) fn transfers(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let (_, surface, border, _, muted) = self.colors();
        v_flex()
            .gap_4()
            .child(
                h_flex()
                    .gap_3()
                    .child(
                        Button::new("upload")
                            .primary()
                            .label("上传文件")
                            .disabled(self.viewer_state.capabilities & CAP_UPLOAD == 0)
                            .on_click(cx.listener(|this, _, _, cx| this.transfer(true, None, cx))),
                    )
                    .child(
                        Button::new("list-files")
                            .label("刷新远程文件")
                            .disabled(self.viewer_state.capabilities & CAP_DOWNLOAD == 0)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.command(json!({"action":"file.list"}), cx)
                            })),
                    )
                    .child(
                        Button::new("cancel-transfer")
                            .label("取消传输")
                            .disabled(self.viewer.is_none())
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.command(json!({"action":"cancel"}), cx)
                            })),
                    ),
            )
            .when(self.viewer.is_none(), |view| {
                view.child(
                    div()
                        .p_5()
                        .text_color(rgb(muted))
                        .child("先连接远程设备，再使用已授权的文件传输。"),
                )
            })
            .children(self.files.iter().map(|file| {
                let name = file["name"].as_str().unwrap_or("").to_owned();
                h_flex()
                    .p_4()
                    .gap_3()
                    .bg(rgb(surface))
                    .border_1()
                    .border_color(rgb(border))
                    .rounded_lg()
                    .child(div().flex_1().child(name.clone()))
                    .child(
                        Button::new(name.clone())
                            .label("下载")
                            .disabled(self.viewer_state.capabilities & CAP_DOWNLOAD == 0)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.transfer(false, Some(name.clone()), cx)
                            })),
                    )
            }))
            .children(self.transfers.iter().rev().map(|event| {
                let detail = if let Some(err) = event["error"].as_str().filter(|s| !s.is_empty()) {
                    human(err)
                } else if event["done"] == true {
                    "已完成".into()
                } else {
                    "传输中".into()
                };
                div().text_sm().child(format!(
                    "{}   {}   {:.1} / {:.1} MiB   {}",
                    if event["action"] == "upload" {
                        "上传"
                    } else {
                        "下载"
                    },
                    event["name"].as_str().unwrap_or_default(),
                    event["bytes"].as_f64().unwrap_or_default() / 1048576.,
                    event["size"].as_f64().unwrap_or_default() / 1048576.,
                    detail
                ))
            }))
    }
}
