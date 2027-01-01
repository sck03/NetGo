use super::*;

impl Workspace {
    pub(super) fn transfer(&mut self, upload: bool, name: Option<String>, cx: &mut Context<Self>) {
        let Some(job) = &self.viewer else { return };
        let expected = Arc::downgrade(&job.context);
        let required = if upload { CAP_UPLOAD } else { CAP_DOWNLOAD };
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
            let path = file.path().to_owned();
            let selected = name.unwrap_or_else(|| file.file_name());
            let _ = this.update(cx, |this, cx| {
                if this.viewer_state.capabilities & required != 0
                    && let Some(job) = &this.viewer
                    && std::ptr::eq(Arc::as_ptr(&job.context), expected.as_ptr())
                {
                    let request = if upload {
                        ViewerCommand::Upload {
                            path,
                            name: selected,
                        }
                    } else {
                        ViewerCommand::Download {
                            path,
                            name: selected,
                        }
                    };
                    this.command(request, cx);
                }
            });
        })
        .detach();
    }
    pub(super) fn transfers(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let (_, surface, border, _, muted) = self.colors();
        let ongoing = self
            .view
            .transfers
            .iter()
            .filter(|t| t["done"] != true)
            .count();
        v_flex()
            .gap_4()
            .child(
                h_flex()
                    .gap_2()
                    .flex_wrap()
                    .child(
                        Button::new("upload")
                            .primary()
                            .label("上传文件")
                            .disabled(self.viewer_state.capabilities & CAP_UPLOAD == 0)
                            .on_click(cx.listener(|this, _, _, cx| this.transfer(true, None, cx))),
                    )
                    .child(
                        Button::new("list-files")
                            .label("远程文件首页")
                            .disabled(self.viewer_state.capabilities & CAP_DOWNLOAD == 0)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.command(
                                    ViewerCommand::List {
                                        after: String::new(),
                                    },
                                    cx,
                                )
                            })),
                    )
                    .child(
                        Button::new("cancel-transfer")
                            .label("取消全部")
                            .disabled(self.viewer.is_none() || ongoing == 0)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.command(ViewerCommand::Cancel { transfer_id: None }, cx)
                            })),
                    ),
            )
            .when(
                self.viewer.is_some()
                    && self.viewer_state.capabilities & (CAP_UPLOAD | CAP_DOWNLOAD) == 0,
                |v| {
                    v.child(
                        div()
                            .text_color(rgb(muted))
                            .child("当前会话未授予文件传输权限。"),
                    )
                },
            )
            .when(self.viewer.is_none(), |view| {
                view.child(
                    div()
                        .p_5()
                        .text_color(rgb(muted))
                        .child("先连接远程设备，再使用已授权的文件传输。"),
                )
            })
            .when(!self.view.transfers.is_empty(), |v| {
                v.child(
                    h_flex()
                        .justify_between()
                        .child(format!("传输记录   {ongoing} 项进行中"))
                        .child(
                            Button::new("clear-finished")
                                .ghost()
                                .label("清除已结束记录")
                                .disabled(ongoing == self.view.transfers.len())
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.view.transfers.retain(|event| event["done"] != true);
                                    cx.notify();
                                })),
                        ),
                )
            })
            .children(self.view.transfers.iter().rev().map(|event| {
                let detail = if let Some(err) = event["error"].as_str().filter(|s| !s.is_empty()) {
                    human(err)
                } else if event["done"] == true {
                    "已完成".into()
                } else if event["queued"] == true {
                    "排队中".into()
                } else {
                    "传输中".into()
                };
                let id = event["transfer_id"]
                    .as_u64()
                    .filter(|_| event["done"] != true);
                let bytes = event["bytes"].as_u64().unwrap_or_default();
                let total = event["size"].as_u64().unwrap_or_default();
                let progress = (bytes as f32 / total.max(1) as f32).clamp(0., 1.);
                let action = if event["action"] == "upload" {
                    "上传"
                } else {
                    "下载"
                };
                v_flex()
                    .gap_2()
                    .p_3()
                    .rounded_lg()
                    .bg(rgb(surface))
                    .child(
                        h_flex()
                            .gap_2()
                            .flex_wrap()
                            .child(action)
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .child(event["name"].as_str().unwrap_or_default().to_owned()),
                            )
                            .child(detail)
                            .when_some(id, |row, id| {
                                row.child(
                                    Button::new(format!("cancel-{id}"))
                                        .ghost()
                                        .label("取消")
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.command(
                                                ViewerCommand::Cancel {
                                                    transfer_id: Some(id),
                                                },
                                                cx,
                                            )
                                        })),
                                )
                            }),
                    )
                    .when(id.is_some(), |row| {
                        let speed = event["bytes_per_second"].as_u64().unwrap_or_default();
                        let eta = event["eta_seconds"]
                            .as_u64()
                            .map_or(String::new(), |s| format!(" · 剩余约 {s} 秒"));
                        row.when(speed > 0, |v| {
                            v.child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(muted))
                                    .child(format!("{}{eta}", connection::rate(speed))),
                            )
                        })
                    })
                    .when(total > 0, |row| {
                        row.child(
                            div()
                                .w_full()
                                .h(px(4.))
                                .rounded_full()
                                .bg(rgb(border))
                                .child(
                                    div()
                                        .h_full()
                                        .w(relative(progress))
                                        .rounded_full()
                                        .bg(rgb(self.accent())),
                                ),
                        )
                        .child(
                            div().text_xs().text_color(rgb(muted)).child(format!(
                                "{:.1} / {:.1} MiB  ·  {:.0}%",
                                bytes as f64 / 1048576.,
                                total as f64 / 1048576.,
                                progress * 100.
                            )),
                        )
                    })
            }))
            .when(self.view.files_loaded, |v| {
                v.child(div().font_weight(FontWeight::SEMIBOLD).child(
                    if self.view.files.is_empty() {
                        "远程交换目录为空"
                    } else {
                        "远程交换目录"
                    },
                ))
            })
            .children(self.view.files.iter().map(|file| {
                let name = file["name"].as_str().unwrap_or("").to_owned();
                h_flex()
                    .p_3()
                    .gap_3()
                    .bg(rgb(surface))
                    .border_1()
                    .border_color(rgb(border))
                    .rounded_lg()
                    .child(div().flex_1().min_w_0().truncate().child(name.clone()))
                    .child(
                        Button::new(name.clone())
                            .label("下载")
                            .disabled(self.viewer_state.capabilities & CAP_DOWNLOAD == 0)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.transfer(false, Some(name.clone()), cx)
                            })),
                    )
            }))
            .when(!self.view.next_file.is_empty(), |v| {
                v.child(
                    Button::new("more-files")
                        .label("下一页文件")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.command(
                                ViewerCommand::List {
                                    after: this.view.next_file.clone(),
                                },
                                cx,
                            )
                        })),
                )
            })
    }
}
