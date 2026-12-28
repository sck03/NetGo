use super::*;
use netgo_core::{Status, client::MAX_PROFILE};
use netgo_domain::RemoteHostPage;

impl Workspace {
    pub(super) fn site_connected(&self) -> bool {
        !self.service_down
            && !self.selected.is_empty()
            && self.site_status.remote_ready
            && self.site_status.site_id == self.selected
    }
    pub(super) fn observe_site(&self, cx: &mut Context<Self>) {
        let runtime = self.runtime.clone();
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(std::time::Duration::from_secs(2))
                    .await;
                let Ok((poll, revision)) = this.update(cx, |this, _| {
                    (!this.pending && !this.quitting, this.site_revision)
                }) else {
                    break;
                };
                if !poll {
                    continue;
                }
                let runtime = runtime.clone();
                let result = netgo_core::runtime()
                    .spawn(async move { runtime.execute(json!({"operation":"status"})).await })
                    .await;
                if this
                    .update(cx, |this, cx| {
                        // A mutation may have started and completed while IPC was in flight.
                        if this.quitting || this.pending || revision != this.site_revision {
                            return;
                        }
                        match result {
                            Ok(Ok(value)) => {
                                let recovered = this.service_down;
                                this.service_down = false;
                                let changed = value["profiles_revision"].as_u64()
                                    != Some(this.site_status.profiles_revision);
                                if recovered || changed {
                                    this.site_error.clear();
                                    this.load_profiles(cx);
                                }
                                this.set_status(value, cx);
                            }
                            _ if !this.service_down => {
                                this.service_lost();
                                cx.notify();
                            }
                            _ => {}
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
    }
    fn stop_site_sessions(&mut self) {
        if self
            .viewer
            .as_ref()
            .is_some_and(|job| job.context.site.is_some())
        {
            self.end_view();
            self.transfers.clear();
        }
        if self
            .sharing
            .as_ref()
            .is_some_and(|job| job.context.site.is_some())
        {
            self.sharing.take();
            self.sharing_state = SessionState::default();
        }
        self.unattended = false;
    }
    fn service_lost(&mut self) {
        self.service_down = true;
        self.hosts.clear();
        self.next_host.clear();
        self.site_status = Status::default();
        self.stop_site_sessions();
    }
    fn set_status(&mut self, value: Value, cx: &mut Context<Self>) {
        let Ok(status) = serde_json::from_value::<Status>(value) else {
            self.service_lost();
            self.site_error = "站点状态格式无效".into();
            cx.notify();
            return;
        };
        let connected = self.site_connected();
        let previous = std::mem::replace(&mut self.site_status, status);
        let current = &self.site_status;
        let replaced =
            previous.generation != current.generation || previous.site_id != current.site_id;
        let changed = replaced
            || previous.state != current.state
            || previous.error != current.error
            || previous.path != current.path
            || previous.data.total_rx != current.data.total_rx
            || previous.data.total_tx != current.data.total_tx;
        if replaced || (previous.remote_active && !current.remote_active) {
            self.stop_site_sessions();
        }
        if replaced || !self.site_connected() {
            self.hosts.clear();
            self.next_host.clear();
        }
        if self.site_connected() && (replaced || !connected) && !self.pending {
            self.load_hosts(false, cx);
        }
        if previous.state != self.site_status.state
            || (changed && self.page == Page::Site)
            || connected != self.site_connected()
            || replaced
        {
            cx.notify();
        }
    }
    // Site mutations are serialized. Poll results never supersede an in-flight action.
    fn request(
        &mut self,
        request: Value,
        cx: &mut Context<Self>,
        apply: impl FnOnce(&mut Self, Value, &mut Context<Self>) + 'static,
    ) {
        if self.pending {
            return;
        }
        self.site_revision += 1;
        self.pending = true;
        self.site_error.clear();
        cx.notify();
        let runtime = self.runtime.clone();
        cx.spawn(async move |this, cx| {
            let result = netgo_core::runtime()
                .spawn(async move { runtime.execute(request).await })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.pending = false;
                match result {
                    Ok(Ok(value)) => {
                        this.service_down = false;
                        apply(this, value, cx);
                    }
                    Ok(Err(error)) => {
                        if error.to_string() == "network_service_unavailable" {
                            this.service_lost();
                        }
                        this.site_error = human(&error.to_string());
                    }
                    Err(_) => this.site_error = "操作中断，请重试".into(),
                }
                cx.notify();
            });
        })
        .detach();
    }
    pub(super) fn load_profiles(&mut self, cx: &mut Context<Self>) {
        self.request(json!({"operation":"profiles"}), cx, |this, value, cx| {
            match serde_json::from_value::<Vec<netgo_core::client::ProfileSummary>>(value) {
                Ok(profiles) => {
                    this.profiles = profiles;
                    if !this.profiles.iter().any(|p| p.id == this.selected) {
                        let id = this
                            .profiles
                            .iter()
                            .find(|p| this.site_status.site_id == p.id)
                            .or_else(|| this.profiles.first())
                            .map(|p| p.id.clone())
                            .unwrap_or_default();
                        this.select_site(id);
                    }
                    if this.site_connected() {
                        this.load_hosts(false, cx);
                    }
                }
                Err(_) => this.site_error = "站点列表格式无效".into(),
            }
        });
    }
    fn review_profile(&mut self, bytes: &[u8], cx: &mut Context<Self>) {
        self.review = None;
        if bytes.len() > MAX_PROFILE {
            self.site_error = "站点配置不能超过 1 MiB".into();
        } else {
            match serde_json::from_slice::<Profile>(bytes) {
                Ok(profile) if profile.validate().is_ok() => {
                    self.review = Some(profile);
                    self.site_error.clear();
                }
                _ => self.site_error = "站点配置格式无效".into(),
            }
        }
        cx.notify();
    }
    fn import_file(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let Some(file) = rfd::AsyncFileDialog::new()
                .set_title("导入站点配置")
                .add_filter("NetGo 站点", &["json"])
                .pick_file()
                .await
            else {
                return;
            };
            let bytes = netgo_core::runtime()
                .spawn_blocking(move || {
                    use std::io::Read;
                    let mut bytes = Vec::new();
                    std::fs::File::open(file.path())?
                        .take(MAX_PROFILE as u64 + 1)
                        .read_to_end(&mut bytes)?;
                    Ok::<_, std::io::Error>(bytes)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if let Ok(Ok(bytes)) = bytes {
                    this.review_profile(&bytes, cx);
                } else {
                    this.site_error = "无法读取站点文件".into();
                    cx.notify();
                }
            });
        })
        .detach();
    }
    pub(super) fn connect_site(&mut self, cx: &mut Context<Self>) {
        let alias = self.value(&self.alias, cx);
        let password = self.value(&self.password, cx);
        self.request(json!({"operation":"connect","site":self.selected,"alias":alias,"password":password,"internet":self.internet,"remember":self.remember,"replace":self.replace_session}),cx,|this,value,cx|{this.replace_session=false;this.set_status(value,cx);});
    }
    pub(super) fn load_hosts(&mut self, more: bool, cx: &mut Context<Self>) {
        if !self.site_connected() || (more && self.next_host.is_empty()) {
            return;
        }
        let after = if more {
            self.next_host.clone()
        } else {
            String::new()
        };
        let path = if more {
            format!("/netgo/v3/remote?after={after}")
        } else {
            "/netgo/v3/remote".into()
        };
        self.request(
            json!({"operation":"remote_command","site":self.selected,"method":"GET","path":path}),
            cx,
            move |this, value, _| {
                let page = serde_json::from_value::<RemoteHostPage>(value)
                    .ok()
                    .filter(|page| page.valid_after(&after));
                let Some(page) = page else {
                    this.site_error = human("remote_invalid_page");
                    return;
                };
                if !more {
                    this.hosts.clear();
                }
                this.next_host = page.merge_into(&mut this.hosts);
            },
        );
    }

    pub(super) fn site(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let (_, _, _, _, muted) = self.colors();
        let selected = !self.selected.is_empty();
        let status = &self.site_status;
        let running = !matches!(status.state.as_str(), "disconnected" | "failed");
        let data = &status.data;
        let state = human(&status.state);
        let error = human(&status.error);
        let path = match status.path.as_str() {
            "direct" => "直连",
            "relay" => "中继",
            _ => "待连接",
        };
        v_flex().gap_4()
            .child(h_flex().gap_2().flex_wrap()
                .when(self.service_down, |v|v.child(Button::new("start-service").label("启动网络服务").disabled(self.pending)
                    .on_click(cx.listener(|this,_,_,cx|{
                        let service=this.runtime.clone();this.site_revision+=1;this.pending=true;cx.notify();
                        cx.spawn(async move|this,cx|{
                            let result=netgo_core::runtime().spawn_blocking(move||service.start_network()).await;
                            let _=this.update(cx,|this,cx|{
                                this.pending=false;
                                match result{
                                    Ok(Ok(()))=>{this.service_down=true;this.load_profiles(cx);}
                                    Ok(Err(err))=>this.site_error=human(&err.to_string()),
                                    Err(_)=>this.site_error="服务启动中断".into()
                                }cx.notify();
                            });
                        }).detach();
                    }))))
                .child(Button::new("refresh").label("刷新").disabled(self.pending).on_click(cx.listener(|this,_,_,cx|this.load_profiles(cx))))
                .child(div().flex_1())
                .child(Button::new("import-file").label("从文件导入").disabled(self.pending || running).on_click(cx.listener(|this,_,_,cx|this.import_file(cx))))
                .child(Button::new("paste-site").label("粘贴配置").disabled(self.pending || running).on_click(cx.listener(|this,_,_,cx|{this.show_import=!this.show_import;cx.notify();}))))
            .when(!self.site_error.is_empty() || self.service_down,|v|v.child(div().text_sm().child(if self.site_error.is_empty(){human("network_service_unavailable")}else{self.site_error.clone()})))
            .when(self.show_import && !running,|v|v.child(h_flex().gap_2().child(Input::new(&self.site_json).flex_1())
                .child(Button::new("preview").label("检查配置").on_click(cx.listener(|this,_,_,cx|this.review_profile(this.value(&this.site_json,cx).as_bytes(),cx))))))
            .when_some(self.review.as_ref().filter(|_| !running).cloned(),|v,profile|{
                let changed=self.profiles.iter().any(|p|p.id==profile.id && (p.ca_digest!=netgo_domain::crypto::hash(profile.ca.as_bytes()) || p.origin!=profile.origin));
                v.child(self.panel()
                    .child(if changed{"站点地址或证书已变化，请先向管理员核对"}else{"确认站点来源"})
                    .child(format!("{}   {}",profile.name,profile.origin))
                    .child(div().text_sm().child(format!("证书摘要  {}",netgo_domain::crypto::hash(profile.ca.as_bytes()))))
                    .child(h_flex().gap_2().child(Button::new("accept").label("信任并保存").disabled(self.pending || running)
                        .on_click(cx.listener(move|this,_,window,cx|{
                            this.reset_credentials(window,cx);
                            let id=profile.id.clone();
                            this.request(json!({"operation":"import","profile":profile,"trusted":changed}),cx,move|this,_,cx|{
                                this.review=None;this.show_import=false;this.select_site(id);this.load_profiles(cx);
                            });
                        }))).child(Button::new("cancel").label("取消").on_click(cx.listener(|this,_,_,cx|{this.review=None;cx.notify();})))))
            })
            .when(!selected,|v|v.child(self.panel().child("导入管理员提供的站点配置，即可登录并查看授权设备。")))
            .when(selected,|v|v
            .child(
                h_flex()
                    .gap_3()
                    .flex_wrap()
                    .children(self.profiles.iter().map(|profile| {
                        let id = profile.id.clone();
                        let selected = id == self.selected;
                        Button::new(id.clone()).disabled(self.pending || running)
                            .label(profile.name.clone())
                            .when(selected, |button| button.primary())
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.reset_credentials(window,cx);
                                this.select_site(id.clone());
                                if this.site_connected(){this.load_hosts(false,cx);}
                                cx.notify();
                            }))
                    })),
            )
            .child(
                self.panel()
                .child(h_flex().justify_between()
                    .child(div().text_lg().font_weight(FontWeight::SEMIBOLD).child("站点连接"))
                    .child(div().text_sm().text_color(rgb(if self.site_connected(){self.accent()}else{muted}))
                    .child(if status.site_id == self.selected {format!("{state}  {error}")} else { "未连接".into() })))
                .when_some(self.profiles.iter().find(|p|p.id==self.selected), |row,profile|
                    row.child(div().text_sm().text_color(rgb(muted)).child(profile.origin.clone())))
                .when(!running,|form|form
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
                .when(status.error=="session_conflict" && status.site_id==self.selected,|v|v.child(Checkbox::new("replace").label("断开此账号的其他连接并重试").checked(self.replace_session).on_click(cx.listener(|this,checked,_,cx|{this.replace_session=*checked;cx.notify();})))))
                .child(h_flex().gap_2().flex_wrap().when(!running,|buttons|buttons
                .child(Button::new("login").primary().label("连接").disabled(self.pending).on_click(cx.listener(|this,_,window,cx|{this.connect_site(cx);this.password.update(cx,|field,cx|field.set_value("",window,cx));})))
                .child(Button::new("restore").label("恢复登录").disabled(self.pending).on_click(cx.listener(|this,_,_,cx|{
                    this.request(json!({"operation":"restore","site":this.selected}),cx,|this,value,cx|this.set_status(value,cx));
                })))
                    .child(Button::new("forget").ghost().label("忘记登录").disabled(self.pending).on_click(cx.listener(|this,_,_,cx|{
                        this.request(json!({"operation":"forget","site":this.selected}),cx,|this,_,_|{this.remember=false;this.message="已清除该站点的登录记录".into();});
                    }))))
                    .when(running, |buttons|buttons
                .child(Button::new("disconnect").label("断开").disabled(self.pending || status.site_id!=self.selected || matches!(status.state.as_str(),"disconnected"|"failed")).on_click(cx.listener(|this,_,_,cx|{
                    this.request(json!({"operation":"disconnect"}),cx,|this,value,cx|this.set_status(value,cx));
                }))))
                .child(Button::new("admin").ghost().label("打开管理台").on_click(cx.listener(|this,_,_,cx|{
                    if let Some(profile)=this.profiles.iter().find(|p|p.id==this.selected){cx.open_url(&profile.origin);}
                }))))
                .when(self.site_connected(), |v|v
                    .child(h_flex().gap_4().flex_wrap()
                        .child(format!("{}  ·  {}",status.user_name,data.ip))
                        .child(div().text_color(rgb(self.accent())).child(path))
                        .child(if status.internet {"使用互联网出口"} else {"仅站点资源"}))
                    .child(div().text_sm().text_color(rgb(muted)).child(format!("接收 {:.2} MiB   ·   发送 {:.2} MiB   ·   入口 {}",data.total_rx as f64/1048576.,data.total_tx as f64/1048576.,status.control_candidate)))
                    .child(Button::new("site-devices").primary().label("查看站点设备").on_click(cx.listener(|this,_,_,cx|this.navigate(Page::Devices,cx))))))
                .when_some(status.lease.as_ref().filter(|_|self.site_connected()), |v,lease|v.child(
                    self.panel().child(div().font_weight(FontWeight::SEMIBOLD).child(format!("已授权网络资源  {}",lease.resources.len())))
                    .children(lease.resources.iter().map(|resource| {
                        let target = if resource.protocol=="internet" {
                            if status.internet {"互联网出口 · 已启用".into()} else {"互联网出口 · 未启用".into()}
                        } else {format!("{}  ·  {}  {}",resource.cidr,resource.protocol.to_uppercase(),resource.ports.iter().map(u16::to_string).collect::<Vec<_>>().join(", "))};
                        h_flex().gap_3().flex_wrap().child(resource.name.clone()).child(div().text_sm().text_color(rgb(muted)).child(target))
                    }))))
            )
    }
    fn reset_credentials(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for input in [&self.alias, &self.password] {
            input.update(cx, |field, cx| field.set_value("", window, cx));
        }
    }
    fn select_site(&mut self, id: String) {
        self.site_revision += 1;
        if self.selected != id {
            self.stop_site_sessions();
        }
        self.site_error.clear();
        self.selected = id;
        self.hosts.clear();
        self.next_host.clear();
        self.replace_session = false;
        self.internet = false;
        self.remember = false;
        self.unattended = false;
    }
}
