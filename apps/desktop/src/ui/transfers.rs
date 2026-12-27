use super::*;

impl Workspace {
    pub(super) fn transfer(&mut self, upload: bool, name: Option<String>, cx: &mut Context<Self>) {
        let Some(job) = &self.viewer else { return };
        let context = job.context.clone();
        cx.spawn(async move|this,cx|{
        let file=if upload{rfd::AsyncFileDialog::new().set_title("选择要上传的文件").pick_file().await}else{rfd::AsyncFileDialog::new().set_title("保存下载文件").set_file_name(name.as_deref().unwrap_or("download")).save_file().await};
        if let Some(file)=file{let path=file.path().to_path_buf();let selected_name=name.unwrap_or_else(||path.file_name().unwrap_or_default().to_string_lossy().into_owned());let _=this.update(cx,|this,cx|{if this.viewer.as_ref().is_some_and(|job|Arc::ptr_eq(&job.context,&context)){if let Some(job)=&this.viewer{if let Err(error)=job.command(json!({"action":if upload{"upload"}else{"download"},"path":path,"name":selected_name})){this.message=human(&error.to_string());}}}cx.notify();});}
        }).detach();
    }
    pub(super) fn transfers(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let (_, surface, border, _, muted) = self.colors();
        let files = self
            .viewer_state
            .events
            .iter()
            .rev()
            .find(|event| event["action"] == "file.list")
            .and_then(|event| event["files"].as_array())
            .cloned()
            .unwrap_or_default();
        v_flex()
            .gap_4()
            .child(
                div()
                    .text_lg()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("文件传输"),
            )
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
                            .on_click(cx.listener(|this, _, _, _| {
                                if let Some(viewer) = &this.viewer {
                                    let _ = viewer.command(json!({"action":"file.list"}));
                                }
                            })),
                    )
                    .child(
                        Button::new("cancel-transfer")
                            .label("取消传输")
                            .on_click(cx.listener(|this, _, _, _| {
                                if let Some(viewer) = &this.viewer {
                                    let _ = viewer.command(json!({"action":"cancel"}));
                                }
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
            .children(files.into_iter().map(|file| {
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
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.transfer(false, Some(name.clone()), cx)
                            })),
                    )
            }))
            .children(
                self.viewer_state
                    .events
                    .iter()
                    .rev()
                    .filter(|event| event["action"] == "upload" || event["action"] == "download")
                    .take(8)
                    .map(|event| {
                        div().text_sm().text_color(rgb(muted)).child(format!(
                            "{} · {} / {} bytes{}",
                            if event["action"] == "upload" {
                                "上传"
                            } else {
                                "下载"
                            },
                            event["bytes"],
                            event["size"],
                            if event["done"] == true {
                                " · 已结束"
                            } else {
                                ""
                            }
                        ))
                    }),
            )
    }
}
