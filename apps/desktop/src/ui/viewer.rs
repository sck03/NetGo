use super::*;

impl Workspace {
    pub(super) fn watch(&mut self, job: RemoteJob, viewer: bool, cx: &mut Context<Self>) {
        let expected = job.context.clone();
        let mut state = job.context.state.subscribe();
        if viewer {
            self.viewer = Some(job);
            self.image = None;
            self.frame_sequence = 0;
        } else {
            self.sharing = Some(job);
        }
        cx.spawn(async move |this, cx| {
            while state.changed().await.is_ok() {
                let next = state.borrow().clone();
                if this
                    .update(cx, |this, cx| {
                        if !(if viewer {
                            this.viewer.as_ref()
                        } else {
                            this.sharing.as_ref()
                        })
                        .is_some_and(|job| Arc::ptr_eq(&job.context, &expected))
                        {
                            return;
                        }
                        if viewer {
                            if let Some(frame) = &next.frame {
                                if this.page == Page::Devices
                                    && frame.sequence != this.frame_sequence
                                {
                                    if let Some(bytes) =
                                        frame.bytes.lock().ok().and_then(|mut bytes| bytes.take())
                                    {
                                        if let Some(image) = image::RgbaImage::from_raw(
                                            frame.width,
                                            frame.height,
                                            bytes,
                                        ) {
                                            this.image = Some(Arc::new(RenderImage::new(vec![
                                                image::Frame::new(image),
                                            ])));
                                            this.frame_sequence = frame.sequence;
                                        }
                                    }
                                }
                            }
                            if let Some(event) = next.events.back() {
                                if event["action"] == "clipboard.get" && event["done"] == true {
                                    if let Some(text) = event["text"].as_str() {
                                        cx.write_to_clipboard(ClipboardItem::new_string(
                                            text.to_owned(),
                                        ));
                                    }
                                }
                            }
                            this.viewer_state = next;
                        } else {
                            this.sharing_state = next;
                        }
                        cx.notify();
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
    }
    pub(super) fn start_view(&mut self, host: Option<String>, cx: &mut Context<Self>) {
        self.viewer.take();
        let invitation = self.value(&self.invitation, cx);
        let site = host.map(|host| (self.selected.clone(), host));
        match self.runtime.view(&invitation, site, self.requested) {
            Ok(job) => {
                self.watch(job, true, cx);
                self.message.clear();
            }
            Err(error) => self.message = human(&error.to_string()),
        }
        cx.notify();
    }
    pub(super) fn send_input(&self, event: Value) {
        if self.viewer_state.capabilities & CAP_INPUT != 0 {
            if let Some(viewer) = &self.viewer {
                let _ = viewer.context.input.push(event);
            }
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
        v_flex().flex_1().gap_3()
        .child(h_flex().gap_3().child(div().flex_1().font_weight(FontWeight::SEMIBOLD).child(human(&self.viewer_state.status)))
            .child(Button::new("fullscreen").label("全屏 F11").on_click(|_,window,_|window.toggle_fullscreen()))
            .child(Button::new("release-keys").label("释放按键").on_click(cx.listener(|this,_,_,_|this.send_input(json!({"type":"release"})))))
            .child(Button::new("end-view").label("结束会话").on_click(cx.listener(|this,_,_,cx|{this.viewer.take();this.viewer_state=SessionState::default();this.image=None;cx.notify();}))))
        .child(div().id("viewport").relative().flex_1().min_h(px(320.)).bg(rgb(0x0d1117)).rounded_lg().overflow_hidden().track_focus(&self.focus)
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
        .child(h_flex().gap_3().child(Input::new(&self.text).flex_1()).child(Button::new("send-text").label("发送文字").disabled(self.viewer_state.capabilities&CAP_INPUT==0).on_click(cx.listener(|this,_,_,cx|{let text=this.value(&this.text,cx);this.send_input(json!({"type":"text","text":text,"id":netgo_core::clock::millis().max(1)}));}))))
        .child(h_flex().gap_3().child(Button::new("clipboard-send").label("发送剪贴板").disabled(self.viewer_state.capabilities&CAP_CLIPBOARD==0).on_click(cx.listener(|this,_,_,cx|{if let(Some(job),Some(item))=(&this.viewer,cx.read_from_clipboard()){if let Some(text)=item.text(){let _=job.command(json!({"action":"clipboard.set","text":text}));}}})))
            .child(Button::new("clipboard-receive").label("获取远程剪贴板").disabled(self.viewer_state.capabilities&CAP_CLIPBOARD==0).on_click(cx.listener(|this,_,_,_|{if let Some(job)=&this.viewer{let _=job.command(json!({"action":"clipboard.get"}));}}))))
    }
}
