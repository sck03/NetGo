use super::*;

impl Workspace {
    pub(super) fn load_profiles(&mut self, cx: &mut Context<Self>) {
        self.request(json!({"operation":"profiles"}), cx, |this, value, _| {
            if let Ok(profiles) = serde_json::from_value::<Vec<Profile>>(value) {
                this.profiles = profiles;
                if this.selected.is_empty() {
                    this.selected = this
                        .profiles
                        .first()
                        .map(|p| p.id.clone())
                        .unwrap_or_default();
                }
            }
        });
    }
    pub(super) fn refresh_site(&mut self, cx: &mut Context<Self>) {
        self.request(json!({"operation":"status"}), cx, |this, value, _| {
            this.site_status = value
        });
    }
    pub(super) fn import_file(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            if let Some(file) = rfd::AsyncFileDialog::new()
                .set_title("导入站点配置")
                .add_filter("NetGo 站点", &["json"])
                .pick_file()
                .await
            {
                let bytes = file.read().await;
                let _ = this.update(cx, |this, cx| {
                    if bytes.len() > 1024 * 1024 {
                        this.message = "站点文件过大".into();
                        cx.notify();
                        return;
                    }
                    match serde_json::from_slice::<Profile>(&bytes) {
                        Ok(profile) => this.request(
                            json!({"operation":"import","profile":profile,"trusted":false}),
                            cx,
                            |this, _, cx| this.load_profiles(cx),
                        ),
                        Err(_) => {
                            this.message = "站点文件格式无效".into();
                            cx.notify();
                        }
                    }
                });
            }
        })
        .detach();
    }
    pub(super) fn connect_site(&mut self, cx: &mut Context<Self>) {
        let alias = self.value(&self.alias, cx);
        let password = self.value(&self.password, cx);
        self.request(json!({"operation":"connect","site":self.selected,"alias":alias,"password":password,"internet":self.internet,"remember":self.remember,"replace":false}),cx,|this,value,_|{this.site_status=value;this.message="正在连接站点…".into();});
    }
    pub(super) fn load_hosts(&mut self, more: bool, cx: &mut Context<Self>) {
        let path = if more && !self.next_host.is_empty() {
            format!("/netgo/v3/remote?after={}", self.next_host)
        } else {
            "/netgo/v3/remote".into()
        };
        self.request(
            json!({"operation":"remote_command","site":self.selected,"method":"GET","path":path}),
            cx,
            move |this, value, _| {
                let rows = value["hosts"].as_array().cloned().unwrap_or_default();
                if more {
                    this.hosts.extend(rows);
                } else {
                    this.hosts = rows;
                }
                this.next_host = value["next_after"].as_str().unwrap_or("").into();
            },
        );
    }
    pub(super) fn site(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let (_, surface, border, _, muted) = self.colors();
        v_flex()
            .gap_5()
            .child(
                Button::new("import-file")
                    .label("从文件导入站点")
                    .on_click(cx.listener(|this, _, _, cx| this.import_file(cx))),
            )
            .child(
                Button::new("start-network-service")
                    .label("启动网络服务")
                    .on_click(cx.listener(|this, _, _, cx| {
                        if let Err(error) = this.runtime.start_network() {
                            this.message = human(&error.to_string());
                        } else {
                            this.message = "正在启动网络服务，请稍后刷新站点列表".into();
                        }
                        cx.notify();
                    })),
            )
            .child(
                h_flex()
                    .justify_between()
                    .child(
                        div()
                            .text_lg()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("我的站点"),
                    )
                    .child(
                        Button::new("import-site")
                            .primary()
                            .label("导入站点")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.show_import = !this.show_import;
                                cx.notify();
                            })),
                    ),
            )
            .when(self.show_import, |view| {
                view.child(
                    v_flex()
                        .p_5()
                        .gap_3()
                        .bg(rgb(surface))
                        .rounded_xl()
                        .border_1()
                        .border_color(rgb(border))
                        .child(Input::new(&self.site_json))
                        .child(
                            Button::new("save-site")
                                .primary()
                                .label("保存站点")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    let profile = this.value(&this.site_json, cx);
                                    this.request(
                                    json!({"operation":"import","profile":profile,"trusted":false}),
                                    cx,
                                    |this, _, cx| {
                                        this.show_import = false;
                                        this.load_profiles(cx);
                                    },
                                );
                                })),
                        ),
                )
            })
            .child(
                h_flex()
                    .gap_3()
                    .flex_wrap()
                    .children(self.profiles.iter().map(|profile| {
                        let id = profile.id.clone();
                        let selected = id == self.selected;
                        Button::new(id.clone())
                            .label(profile.name.clone())
                            .when(selected, |button| button.primary())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.selected = id.clone();
                                cx.notify();
                            }))
                    })),
            )
            .child(
                v_flex()
                    .p_6()
                    .gap_4()
                    .bg(rgb(surface))
                    .rounded_xl()
                    .border_1()
                    .border_color(rgb(border))
                    .child(
                        div()
                            .text_lg()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("站点连接"),
                    )
                    .child(Input::new(&self.alias))
                    .child(Input::new(&self.password))
                    .child(
                        h_flex()
                            .gap_5()
                            .child(
                                Checkbox::new("internet")
                                    .label("使用互联网出口")
                                    .checked(self.internet)
                                    .on_click(cx.listener(|this, checked, _, cx| {
                                        this.internet = *checked;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Checkbox::new("remember")
                                    .label("记住登录")
                                    .checked(self.remember)
                                    .on_click(cx.listener(|this, checked, _, cx| {
                                        this.remember = *checked;
                                        cx.notify();
                                    })),
                            ),
                    )
                    .child(
                        h_flex()
                            .gap_3()
                            .child(
                                Button::new("site-connect")
                                    .primary()
                                    .label("连接站点")
                                    .disabled(self.pending || self.selected.is_empty())
                                    .on_click(cx.listener(|this, _, _, cx| this.connect_site(cx))),
                            )
                            .child(Button::new("site-disconnect").label("断开").on_click(
                                cx.listener(|this, _, _, cx| {
                                    this.request(
                                        json!({"operation":"disconnect"}),
                                        cx,
                                        |this, value, _| this.site_status = value,
                                    )
                                }),
                            ))
                            .child(
                                Button::new("site-status")
                                    .label("刷新状态")
                                    .on_click(cx.listener(|this, _, _, cx| this.refresh_site(cx))),
                            ),
                    )
                    .child(div().text_sm().text_color(rgb(muted)).child(human(
                        self.site_status["state"].as_str().unwrap_or("disconnected"),
                    )))
                    .child(
                        Button::new("admin")
                            .label("打开管理台")
                            .on_click(cx.listener(|this, _, _, cx| {
                                if let Some(profile) =
                                    this.profiles.iter().find(|p| p.id == this.selected)
                                {
                                    cx.open_url(&profile.origin);
                                }
                            })),
                    ),
            )
    }
}
