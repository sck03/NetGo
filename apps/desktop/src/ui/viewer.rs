use super::*;

impl Workspace {
    pub(super) fn end_view(&mut self) {
        self.viewer.take();
        self.viewer_state = SessionState::default();
        self.image = None;
        self.stats.clear();
        self.files.clear();
        self.modifiers = 0;
        for task in &mut self.transfers {
            if task["done"] != true {
                task["done"] = true.into();
                task["error"] = "remote_disconnected".into();
            }
        }
    }
    pub(super) fn watch(&mut self, job: RemoteJob, viewer: bool, cx: &mut Context<Self>) {
        let expected = Arc::downgrade(&job.context);
        let mut state = job.context.state.subscribe();
        if viewer {
            self.viewer = Some(job);
            self.image = None;
            self.frame_sequence = 0;
            self.stats.clear();
            self.files.clear();
            self.transfers.clear();
            self.viewer_state = SessionState::default();
        } else {
            self.sharing = Some(job);
            self.sharing_state = SessionState::default();
        }
        cx.spawn(async move |this, cx| {
            loop {
                // Also observe a job that completed before subscribe().
                let next = state.borrow_and_update().clone();
                let keep = this
                    .update(cx, |this, cx| {
                        let Some(job) = (if viewer { &this.viewer } else { &this.sharing }) else {
                            return false;
                        };
                        if !std::ptr::eq(Arc::as_ptr(&job.context), expected.as_ptr()) {
                            return false;
                        }
                        let events = job.context.take_events();
                        let previous = if viewer {
                            &this.viewer_state
                        } else {
                            &this.sharing_state
                        };
                        let changed = next.status != previous.status
                            || next.capabilities != previous.capabilities
                            || !events.is_empty();
                        if viewer {
                            if next.capabilities & CAP_DOWNLOAD == 0 {
                                this.files.clear();
                            }
                            let caps = if next.finished { 0 } else { next.capabilities };
                            for event in events {
                                this.on_event(event, caps, cx);
                            }
                        }
                        if next.finished {
                            this.message = human(&next.status);
                            if viewer {
                                this.end_view();
                            } else {
                                this.sharing.take();
                                this.sharing_state = SessionState::default();
                                this.unattended = false;
                            }
                            cx.notify();
                            return false;
                        }
                        if viewer {
                            if this.page == Page::Devices
                                && let Some(frame) = &next.frame
                                && frame.sequence != this.frame_sequence
                                && let Some(bytes) =
                                    frame.bytes.lock().ok().and_then(|mut bytes| bytes.take())
                                && let Some(image) =
                                    image::RgbaImage::from_raw(frame.width, frame.height, bytes)
                            {
                                this.image =
                                    Some(Arc::new(RenderImage::new(vec![image::Frame::new(
                                        image,
                                    )])));
                                this.frame_sequence = frame.sequence;
                            }
                            this.viewer_state = next;
                        } else {
                            this.sharing_state = next;
                        }
                        if !viewer || changed || this.page == Page::Devices {
                            cx.notify();
                        }
                        true
                    })
                    .unwrap_or(false);
                if !keep || state.changed().await.is_err() {
                    break;
                }
            }
        })
        .detach();
    }
    fn on_event(&mut self, value: Value, caps: u32, cx: &mut Context<Self>) {
        if let Some(code) = value["error"].as_str().filter(|s| !s.is_empty()) {
            self.message = human(code);
        } else {
            match value["action"].as_str().unwrap_or_default() {
                "clipboard.get" if caps & CAP_CLIPBOARD != 0 && value["done"] == true => {
                    if let Some(text) = value["text"].as_str() {
                        cx.write_to_clipboard(ClipboardItem::new_string(text.to_owned()));
                        self.message = "已复制远程剪贴板内容".into();
                    }
                }
                "clipboard.set" if caps & CAP_CLIPBOARD != 0 => {
                    self.message = "剪贴板已发送".into()
                }
                "input" if value["type"] == "text" => self.message = "文字已送达".into(),
                "video.stats" => {
                    self.stats = value["summary"].as_str().unwrap_or_default().to_owned();
                }
                "file.list" if caps & CAP_DOWNLOAD != 0 => {
                    self.files = value["files"].as_array().cloned().unwrap_or_default()
                }
                _ => {}
            }
        }
        if value["action"] == "upload" || value["action"] == "download" {
            if let Some(row) = self.transfers.iter_mut().find(|v| {
                value["transfer_id"].is_number() && v["transfer_id"] == value["transfer_id"]
            }) {
                *row = value;
            } else {
                self.transfers.push(value);
                if self.transfers.len() > 32 {
                    self.transfers.remove(0);
                }
            }
        }
    }
    pub(super) fn start_view(&mut self, host: Option<(String, u32)>, cx: &mut Context<Self>) {
        let invitation = self.value(&self.invitation, cx).trim().to_owned();
        let caps = host.as_ref().map_or(self.requested, |(_, caps)| *caps);
        let site = host.map(|(host, _)| (self.selected.clone(), host));
        let direct = site.is_none();
        match self.runtime.view(&invitation, site, caps) {
            Ok(job) => {
                if direct {
                    self.recent.retain(|v| v != &invitation);
                    self.recent.insert(0, invitation);
                    self.recent.truncate(5);
                }
                self.watch(job, true, cx);
                self.message.clear();
            }
            Err(error) => self.message = human(&error.to_string()),
        }
        cx.notify();
    }
    pub(super) fn send_input(&mut self, event: Value) {
        if self.viewer_state.capabilities & CAP_INPUT != 0
            && let Some(job) = &self.viewer
            && let Err(err) = job.context.input.push(event)
        {
            self.message = human(&err.to_string());
        }
    }
    pub(super) fn command(&mut self, request: Value, cx: &mut Context<Self>) {
        if let Some(job) = &self.viewer
            && let Err(err) = job.command(request)
        {
            self.message = human(&err.to_string());
            cx.notify();
        }
    }
    pub(super) fn key(&mut self, event: &Keystroke, down: bool) {
        let mut current = 0u32;
        for (bit, pressed, code) in [
            (1, event.modifiers.control, 17),
            (2, event.modifiers.alt, 18),
            (4, event.modifiers.shift, 16),
            (8, event.modifiers.platform, 91),
        ] {
            if pressed {
                current |= bit;
            }
            if (self.modifiers & bit != 0) != pressed {
                self.send_input(json!({"type":"key","code":code,"down":pressed}));
            }
        }
        self.modifiers = current;
        if let Some(code) = keycode(&event.key) {
            self.send_input(json!({"type":"key","code":code,"down":down}));
        }
    }
    pub(super) fn coordinates(&self, position: Point<Pixels>) -> Option<(u32, u32)> {
        let frame = self.viewer_state.frame.as_ref()?;
        let bounds = *self.viewport.lock().ok()?;
        let width: f32 = bounds.size.width.into();
        let height: f32 = bounds.size.height.into();
        let x: f32 = (position.x - bounds.origin.x).into();
        let y: f32 = (position.y - bounds.origin.y).into();
        let scale = (width / frame.width as f32).min(height / frame.height as f32);
        let shown = (frame.width as f32 * scale, frame.height as f32 * scale);
        let offset = ((width - shown.0) / 2., (height - shown.1) / 2.);
        if scale <= 0.
            || x < offset.0
            || y < offset.1
            || x > offset.0 + shown.0
            || y > offset.1 + shown.1
        {
            return None;
        }
        let normalized_x = ((x - offset.0) / shown.0 * 65535.)
            .round()
            .clamp(0., 65535.) as u32;
        let normalized_y = ((y - offset.1) / shown.1 * 65535.)
            .round()
            .clamp(0., 65535.) as u32;
        Some((normalized_x, normalized_y))
    }
    pub(super) fn viewport(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let capture_bounds = self.viewport.clone();
        v_flex().size_full().gap_2()
        .child(h_flex().gap_2().flex_wrap()
            .child(Button::new("return").label("文件与工作区").on_click(cx.listener(|this,_,_,cx|this.navigate(Page::Transfers,cx))))
            .child(v_flex().flex_1().child(if self.viewer_state.capabilities & CAP_VIEW != 0 {
                format!("{}  ·  {}",human(&self.viewer_state.status),devices::access_label(self.viewer_state.capabilities))
            } else { human(&self.viewer_state.status) }).child(div().text_xs().child(self.stats.clone())))
            .child(Button::new("fullscreen").label("全屏 F11").on_click(|_,window,_|window.toggle_fullscreen()))
            .child(Button::new("release-keys").label("释放按键").disabled(self.viewer_state.capabilities & CAP_INPUT == 0).on_click(cx.listener(|this,_,_,_|this.send_input(json!({"type":"release"})))))
            .child(Button::new("end-view").danger().label("结束会话").on_click(cx.listener(|this,_,_,cx|{if let Some(job)=&this.viewer{job.stop();}cx.notify();}))))
        .child(div().id("viewport").relative().flex_1().min_h_0().bg(rgb(0x0d1117)).rounded_lg().overflow_hidden().track_focus(&self.focus)
            .when_some(self.image.clone(),|view,image|view.child(img(image).size_full().object_fit(ObjectFit::Contain)))
            .child(canvas(move|bounds,_,_|{if let Ok(mut saved)=capture_bounds.lock(){*saved=bounds;}},|_,_,_,_|{}).absolute().size_full())
            .on_mouse_move(cx.listener(|this,event:&MouseMoveEvent,_,_|{if let Some((x,y))=this.coordinates(event.position){this.send_input(json!({"type":"move","x":x,"y":y}));}}))
            .on_mouse_down(MouseButton::Left,cx.listener(|this,event:&MouseDownEvent,window,cx|{if let Some((x,y))=this.coordinates(event.position){window.focus(&this.focus,cx);this.send_input(json!({"type":"move","x":x,"y":y}));this.send_input(json!({"type":"button","button":1,"down":true}));cx.stop_propagation();}}))
            .on_mouse_up(MouseButton::Left,cx.listener(|this,_,_,_|this.send_input(json!({"type":"button","button":1,"down":false}))))
            .on_mouse_down(MouseButton::Right,cx.listener(|this,event:&MouseDownEvent,_,_|{if let Some((x,y))=this.coordinates(event.position){this.send_input(json!({"type":"move","x":x,"y":y}));this.send_input(json!({"type":"button","button":2,"down":true}));}}))
            .on_mouse_up(MouseButton::Right,cx.listener(|this,_,_,_|this.send_input(json!({"type":"button","button":2,"down":false}))))
            .on_mouse_down(MouseButton::Middle,cx.listener(|this,event:&MouseDownEvent,_,_|{if this.coordinates(event.position).is_some(){this.send_input(json!({"type":"button","button":3,"down":true}));}}))
            .on_mouse_up(MouseButton::Middle,cx.listener(|this,_,_,_|this.send_input(json!({"type":"button","button":3,"down":false}))))
            .on_scroll(cx.listener(|this,event:&ScrollEvent,_,cx|{if this.coordinates(event.position).is_some(){let delta=event.delta.pixel_delta(px(40.));let y:f32=delta.y.into();let x:f32=delta.x.into();if y!=0.{this.send_input(json!({"type":"wheel","delta":(-y*3.).round().clamp(-1200.,1200.) as i32}));}if x!=0.{this.send_input(json!({"type":"wheel","delta":(-x*3.).round().clamp(-1200.,1200.) as i32,"horizontal":true}));}cx.stop_propagation();}}))
            .on_key_down(cx.listener(|this,event:&KeyDownEvent,_,cx|{if event.keystroke.key!="f11"{this.key(&event.keystroke,true);cx.stop_propagation();}}))
            .on_key_up(cx.listener(|this,event:&KeyUpEvent,_,cx|{if event.keystroke.key!="f11"{this.key(&event.keystroke,false);cx.stop_propagation();}})))
        .when(self.viewer_state.capabilities & (CAP_INPUT | CAP_CLIPBOARD) != 0, |view| view.child(h_flex().gap_2().when(self.viewer_state.capabilities & CAP_INPUT != 0, |row| row.child(Input::new(&self.text).flex_1()).child(Button::new("send-text").label("发送文字").disabled(self.viewer_state.capabilities&CAP_INPUT==0).on_click(cx.listener(|this,_,_,cx|{
            let text=this.value(&this.text,cx);
            if text.is_empty()||text.len()>netgo_core::remote::input::TEXT_LIMIT{this.message="文字不能为空，且不能超过 8192 字节".into();cx.notify();return;}
            this.send_input(json!({"type":"text","text":text,"id":netgo_core::clock::millis().max(1)}));cx.notify();
        }))))
        .when(self.viewer_state.capabilities&CAP_CLIPBOARD!=0,|v|v.child(Button::new("clipboard-send").label("发送剪贴板").on_click(cx.listener(|this,_,_,cx|{
            if let Some(text)=cx.read_from_clipboard().and_then(|item|item.text()){this.command(json!({"action":"clipboard.set","text":text}),cx);}
        }))).child(Button::new("clipboard-receive").label("获取剪贴板").on_click(cx.listener(|this,_,_,cx|this.command(json!({"action":"clipboard.get"}),cx)))))))
    }
}
