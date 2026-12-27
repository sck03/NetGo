//! Session owners coordinate authorization, media, input and an independent file worker.
use super::{
    callbacks::{ClientOptions, HostOptions, control, cstring},
    device::Identity,
    files::{self, Files},
    input,
    wire::{self, Channels, Message},
};
use ed25519_dalek::VerifyingKey;
use netgo_domain::{crypto, ticket, *};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, VecDeque},
    ffi::c_void,
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering},
    },
    time::Duration,
};
use tokio::sync::{mpsc, oneshot};
use tokio_util::sync::CancellationToken;

#[derive(Clone)]
pub enum ViewerMode {
    Direct {
        identity: Arc<Identity>,
        endpoint: std::net::SocketAddr,
        key: [u8; 32],
    },
    Site {
        site: String,
        host: String,
    },
}
#[derive(Clone)]
pub enum HostMode {
    Direct {
        identity: Arc<Identity>,
        endpoint: std::net::SocketAddr,
        select: Option<
            unsafe extern "C" fn(*mut c_void, *const std::ffi::c_char, u32, *mut i64) -> u32,
        >,
    },
    Site {
        site: String,
        name: String,
        platform: String,
    },
}
struct Gate {
    caps: AtomicU32,
    deadline: AtomicU64,
    stop: CancellationToken,
    epoch: AtomicU64,
}
impl Gate {
    fn new(stop: CancellationToken) -> Arc<Self> {
        Arc::new(Self {
            caps: AtomicU32::new(0),
            deadline: AtomicU64::new(0),
            stop,
            epoch: AtomicU64::new(0),
        })
    }
    fn allows(&self, cap: u32) -> bool {
        !self.stop.is_cancelled()
            && crate::clock::millis() < self.deadline.load(Ordering::Acquire)
            && self.caps.load(Ordering::Acquire) & cap == cap
    }
    fn set(&self, caps: u32, deadline: u64) {
        self.deadline.store(deadline, Ordering::Release);
        self.caps.store(caps, Ordering::Release);
    }
}
struct ActiveContext {
    gate: Arc<Gate>,
    cap: u32,
    epoch: u64,
}
// Each monitor owns its callback context until join; media never waits on HTTPS.
struct Monitor {
    stop: Arc<AtomicBool>,
    worker: Option<std::thread::JoinHandle<()>>,
}
impl Monitor {
    fn start<T: Send + 'static>(
        mut poll: impl FnMut() -> Result<T> + Send + 'static,
    ) -> (Self, mpsc::UnboundedReceiver<Result<T>>) {
        let stop = Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        let (tx, rx) = mpsc::unbounded_channel();
        let worker = std::thread::spawn(move || {
            while !flag.load(Ordering::Acquire) {
                if tx.send(poll()).is_err() {
                    break;
                }
                for _ in 0..30 {
                    if flag.load(Ordering::Acquire) {
                        return;
                    }
                    std::thread::sleep(Duration::from_millis(100));
                }
            }
        });
        (
            Self {
                stop,
                worker: Some(worker),
            },
            rx,
        )
    }
    fn join(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(worker) = self.worker.take() {
            let _ = tokio::task::block_in_place(|| worker.join());
        }
    }
}
impl Drop for Monitor {
    fn drop(&mut self) {
        self.join();
    }
}
unsafe extern "C" fn active(context: *mut c_void) -> i32 {
    if context.is_null() {
        return 0;
    }
    let context = unsafe { &*(context as *const ActiveContext) };
    i32::from(
        context.gate.allows(context.cap)
            && context.gate.epoch.load(Ordering::Acquire) == context.epoch,
    )
}
pub struct Viewer {
    pub options: Arc<ClientOptions>,
    pub mode: ViewerMode,
    pub stop: CancellationToken,
    pub running: AtomicBool,
    commands: Mutex<VecDeque<Value>>,
    gate: Arc<Gate>,
}
impl Viewer {
    pub fn new(options: ClientOptions, mode: ViewerMode) -> Result<Arc<Self>> {
        if !capabilities_valid(options.capabilities)
            || options.format.is_none()
            || options.video.is_none()
        {
            return Err(Error::Invalid("remote_invalid_options"));
        }
        let stop = CancellationToken::new();
        let gate = Gate::new(stop.clone());
        Ok(Arc::new(Self {
            options: Arc::new(options),
            mode,
            stop,
            running: AtomicBool::new(false),
            commands: Mutex::new(VecDeque::new()),
            gate,
        }))
    }
    pub fn command(&self, value: Value) -> Result<()> {
        if !files::command_valid(&value) {
            return Err(Error::Invalid("remote_invalid_command"));
        }
        let action = value["action"].as_str().unwrap_or("");
        let required = match action {
            "upload" => CAP_UPLOAD,
            "download" | "file.list" => CAP_DOWNLOAD,
            "cancel" => CAP_VIEW,
            _ => CAP_CLIPBOARD,
        };
        if !self.gate.allows(required) {
            return Err(Error::Forbidden);
        }
        let mut commands = self
            .commands
            .lock()
            .map_err(|_| Error::Invalid("remote_command_failed"))?;
        if action == "cancel" {
            self.gate.epoch.fetch_add(1, Ordering::AcqRel);
            if commands.len() >= 9 {
                return Err(Error::Capacity("remote_command_busy"));
            }
            commands.push_front(value);
        } else {
            if commands.len() >= 8 {
                return Err(Error::Capacity("remote_command_busy"));
            }
            commands.push_back(value);
        }
        Ok(())
    }
    pub async fn run(self: &Arc<Self>) -> Result<()> {
        if self.running.swap(true, Ordering::AcqRel) {
            return Err(Error::Conflict);
        }
        let result = self.run_inner().await;
        self.gate.set(0, 0);
        self.stop.cancel();
        self.running.store(false, Ordering::Release);
        if let Err(error) = &result {
            self.options.status(match error {
                Error::Forbidden => "remote_view_forbidden",
                Error::Cancelled => "remote_disconnected",
                _ => "remote_failed",
            });
        } else {
            self.options.status("remote_disconnected");
        }
        result
    }
    async fn run_inner(self: &Arc<Self>) -> Result<()> {
        self.options.status("remote_waiting_consent");
        let mut authorization = None;
        let (endpoint, host_key, identity) = match &self.mode {
            ViewerMode::Direct {
                identity,
                endpoint,
                key,
            } => (*endpoint, *key, Some(identity.clone())),
            ViewerMode::Site { host, .. } => {
                let context = control(
                    self.options.control,
                    self.options.context,
                    "CONTEXT",
                    "",
                    None,
                    "",
                )?;
                let inventory = control(
                    self.options.control,
                    self.options.context,
                    "GET",
                    &format!("/netgo/v3/remote?host_id={host}"),
                    None,
                    "",
                )?;
                let generation = inventory["next_generation"]
                    .as_u64()
                    .ok_or(Error::Invalid("remote_generation_invalid"))?;
                let auth: Authorization = serde_json::from_value(control(
                    self.options.control,
                    self.options.context,
                    "POST",
                    "/netgo/v3/remote/sessions",
                    Some(
                        json!({"host_id":host,"generation":generation,"capabilities":self.options.capabilities}),
                    ),
                    &crypto::id(),
                )?)?;
                if auth.session.controller_id != context["device_id"]
                    || auth.session.host_id != *host
                {
                    return Err(Error::Forbidden);
                }
                let endpoint = auth
                    .endpoint
                    .parse()
                    .map_err(|_| Error::Invalid("remote_invalid_endpoint"))?;
                let key = crypto::fixed::<32>(&auth.host_key)?;
                authorization = Some(auth);
                (endpoint, key, None)
            }
        };
        let mut connection = tokio::time::timeout(
            Duration::from_secs(12),
            wire::Connection::connect(endpoint, host_key, identity.as_ref().map(|v| &v.key)),
        )
        .await
        .map_err(|_| Error::Unavailable("remote_connect_failed"))??;
        let hello = if let Some(auth) = &authorization {
            json!({"wire_version":4,"capabilities":self.options.capabilities,"session_id":auth.session.id})
        } else {
            json!({"wire_version":4,"capabilities":self.options.capabilities})
        };
        wire::send(&mut connection.stream, &Message::json(wire::HELLO, &hello)?).await?;
        if let Some(auth) = &authorization {
            let challenge = tokio::time::timeout(
                Duration::from_secs(30),
                wire::receive(&mut connection.stream),
            )
            .await
            .map_err(|_| Error::Unavailable("remote_handshake_timeout"))??;
            if challenge.kind != wire::CHALLENGE {
                return Err(Error::Protocol);
            }
            let challenge = crypto::fixed::<32>(
                challenge.value()?["challenge"]
                    .as_str()
                    .ok_or(Error::Protocol)?,
            )?;
            let mut message = b"NetGo remote possession v1\0".to_vec();
            let wire = crypto::decode(&auth.ticket)?;
            message.extend_from_slice(&sha256(&wire));
            message.extend_from_slice(&challenge);
            message.extend_from_slice(&connection.channel);
            let mut signature = [0; 64];
            let sign = self.options.sign.ok_or(Error::Forbidden)?;
            if tokio::task::block_in_place(|| unsafe {
                sign(
                    self.options.context,
                    message.as_ptr(),
                    message.len(),
                    signature.as_mut_ptr(),
                )
            }) != 0
            {
                return Err(Error::Forbidden);
            }
            wire::send(&mut connection.stream,&Message::json(wire::PROOF,&json!({"challenge":crypto::encode(&challenge),"channel":crypto::encode(&connection.channel),"signature":crypto::encode(&signature)}))?).await?;
        }
        let accepted = tokio::time::timeout(
            Duration::from_secs(35),
            wire::receive(&mut connection.stream),
        )
        .await
        .map_err(|_| Error::Unavailable("remote_handshake_timeout"))??;
        if accepted.kind != wire::ACCEPTED {
            return Err(Error::Forbidden);
        }
        let accepted = accepted.value()?;
        let caps = accepted["capabilities"].as_u64().ok_or(Error::Protocol)? as u32;
        let (width, height, fps) = (
            accepted["width"].as_u64().unwrap_or(0) as u32,
            accepted["height"].as_u64().unwrap_or(0) as u32,
            accepted["fps"].as_u64().unwrap_or(0) as u32,
        );
        if !capabilities_valid(caps)
            || caps & !self.options.capabilities != 0
            || width == 0
            || height == 0
            || width > 16384
            || height > 16384
            || !(1..=120).contains(&fps)
        {
            return Err(Error::Invalid("remote_invalid_format"));
        }
        if tokio::task::block_in_place(|| unsafe {
            self.options.format.expect("validated")(self.options.context, width, height, fps, caps)
        }) != 0
        {
            return Err(Error::Unavailable("remote_decoder_unavailable"));
        }
        self.gate.set(
            caps,
            authorization
                .as_ref()
                .map(deadline)
                .transpose()?
                .unwrap_or(u64::MAX),
        );
        self.options.status("remote_connected");
        let output_gate = self.gate.clone();
        let mut channels = Channels::authorized(
            connection.stream,
            Arc::new(move |message| message_allowed(&output_gate, message)),
        );
        let rpc = Arc::new(Rpc {
            urgent: channels.urgent.clone(),
            bulk: channels.bulk.clone(),
            pending: tokio::sync::Mutex::new(BTreeMap::new()),
            next: AtomicU64::new(1),
            gate: self.gate.clone(),
        });
        let (events_tx, mut events_rx) = mpsc::channel(32);
        let (commands_tx, commands_rx) = std::sync::mpsc::sync_channel::<Value>(9);
        let file_rpc = rpc.clone();
        let worker = std::thread::spawn(move || viewer_files(file_rpc, commands_rx, events_tx));
        let mut monitor = None;
        let (_idle, mut renewals) = mpsc::unbounded_channel();
        if let Some(initial) = authorization.clone() {
            let options = self.options.clone();
            let mut old = initial;
            let (owner, rx) = Monitor::start(move || {
                let fresh: Authorization = serde_json::from_value(control(
                    options.control,
                    options.context,
                    "POST",
                    &format!("/netgo/v3/remote/sessions/{}/renew", old.session.id),
                    Some(json!({"sequence":old.session.sequence})),
                    "",
                )?)?;
                if fresh.session.id != old.session.id
                    || fresh.session.capabilities & !old.session.capabilities != 0
                {
                    return Err(Error::Forbidden);
                }
                old = fresh.clone();
                Ok(fresh)
            });
            monitor = Some(owner);
            renewals = rx;
        }
        let mut ticker = tokio::time::interval(Duration::from_millis(20));
        let mut heartbeat = crate::clock::millis();
        let mut last_rx = heartbeat;
        let mut clock = (accepted["input_clock_ms"].as_u64().unwrap_or(0), heartbeat);
        let mut sequence = 0u64;
        let mut ping = 0u8;
        let mut sent_pings = BTreeMap::new();
        let mut picture = wire::Picture::default();
        let mut videos: VecDeque<(Vec<u8>, i64, u64)> = VecDeque::new();
        let mut video_bytes = 0usize;
        let mut frames = 0u64;
        let mut received_bytes = 0u64;
        let mut stats_at = heartbeat;
        let mut rtt = -1i64;
        let mut keyframe_at = 0u64;
        let mut input_buffer = vec![0; input::BATCH_LIMIT];
        let result=async {loop {tokio::select! {
            _=self.stop.cancelled()=>break Ok(()),
            update=renewals.recv(),if monitor.is_some()=>if let Some(update)=update {match update {Ok(fresh)=>{self.gate.set(fresh.session.capabilities,deadline(&fresh)?);let _=channels.urgent.try_send(Message::json(wire::RENEW,&json!({"ticket":fresh.ticket,"sequence":fresh.session.sequence}))?);authorization=Some(fresh);},Err(Error::Unauthorized|Error::Forbidden)=>break Err(Error::Forbidden),Err(_)=>{}}},
            event=events_rx.recv()=>if let Some(event)=event{self.options.event(&event);},
            incoming=channels.incoming.recv()=>{
                let message=match incoming {Some(Ok(message))=>message,Some(Err(error))=>break Err(error),None=>break Err(Error::Cancelled)};last_rx=crate::clock::millis();
                match message.kind {
                    wire::VIDEO|wire::FRAGMENT=>{
                        let bytes=if message.kind==wire::VIDEO{Some(message.body)}else{match picture.accept(&message.body){Ok(packet)=>packet,Err(error)=>break Err(error)}};
                        if let Some(bytes)=bytes{received_bytes+=bytes.len() as u64;if videos.len()>=16||video_bytes+bytes.len()>8*1024*1024 {videos.clear();video_bytes=0;let _=channels.urgent.try_send(Message {kind:wire::KEYFRAME,body:vec![]});}
                            video_bytes+=bytes.len();videos.push_back((bytes,(crate::clock::millis()*10000) as i64,crate::clock::millis()));}
                    },
                    wire::AUDIO=>if self.gate.allows(CAP_AUDIO)&&message.body.len()<=3840&&message.body.len()%4==0{if let Some(audio)=self.options.audio{tokio::task::block_in_place(||unsafe {audio(self.options.context,message.body.as_ptr(),message.body.len())});}},
                    wire::RESPONSE=>{let response=match message.value(){Ok(value)=>value,Err(error)=>break Err(error)};if let Some(id)=response["id"].as_u64(){if let Some(waiter)=rpc.pending.lock().await.remove(&id){let _=waiter.send(response);}}},
                    wire::INPUT_RESULT=>{let value=match message.value(){Ok(value)=>value,Err(error)=>break Err(error)};if let Some(values)=value.as_array(){for value in values{self.options.event(value);}}else{self.options.event(&value);}},
                    wire::PING=>if message.body.len()==9 {let id=message.body[0];let host=u64::from_be_bytes(message.body[1..].try_into().expect("ping"));if let Some(at)=sent_pings.remove(&id){rtt=crate::clock::millis().saturating_sub(at) as i64;}clock=(host,crate::clock::millis());},
                    wire::ACCEPTED=>{let value=message.value()?;let new_caps=value["capabilities"].as_u64().ok_or(Error::Protocol)? as u32;
                        let (w,h,f)=(value["width"].as_u64().unwrap_or(0) as u32,value["height"].as_u64().unwrap_or(0) as u32,value["fps"].as_u64().unwrap_or(0) as u32);
                        if !capabilities_valid(new_caps)||new_caps&!self.gate.caps.load(Ordering::Acquire)!=0||w==0||h==0||w>16384||h>16384||!(1..=120).contains(&f){break Err(Error::Protocol);}
                        if unsafe {self.options.format.expect("validated")(self.options.context,w,h,f,new_caps)}!=0{break Err(Error::Unavailable("remote_decoder_unavailable"));}self.gate.caps.store(new_caps,Ordering::Release);videos.clear();video_bytes=0;},
                    wire::CLOSE=>break Ok(()),_=>break Err(Error::Invalid("remote_unexpected_message"))
                }
            },
            _=ticker.tick()=>{
                if !self.options.active()||!self.gate.allows(CAP_VIEW){break Err(Error::Cancelled);}let now=crate::clock::millis();if now.saturating_sub(last_rx)>15000 {break Err(Error::Unavailable("remote_heartbeat_timeout"));}
                if let Some(tick)=self.options.tick{unsafe {tick(self.options.context)};}
                if let Some((bytes,time,queued))=videos.front(){let result=tokio::task::block_in_place(||unsafe {self.options.video.expect("validated")(self.options.context,bytes.as_ptr(),bytes.len(),*time)});
                    if result==0{video_bytes-=bytes.len();videos.pop_front();frames+=1;}else if result<0{break Err(Error::Unavailable("remote_decoder_failed"));}
                    else if now.saturating_sub(*queued)>2200{break Err(Error::Unavailable("remote_decoder_backpressure"));}
                    else if now.saturating_sub(*queued)>100&&now.saturating_sub(keyframe_at)>750{let _=channels.urgent.try_send(Message {kind:wire::KEYFRAME,body:vec![]});keyframe_at=now;}
                }
                if self.gate.allows(CAP_INPUT){if let Some(input)=self.options.input {let mut length=0;
                    if unsafe {input(self.options.context,input_buffer.as_mut_ptr().cast(),input_buffer.len(),&mut length)}!=0||length>input_buffer.len(){break Err(Error::Invalid("remote_invalid_input"));}
                    if length!=0{let events:Value=match serde_json::from_slice(&input_buffer[..length]){Ok(events)=>events,Err(_)=>break Err(Error::Invalid("remote_invalid_input"))};
                        if input::valid_batch(&events){sequence+=1;let host_now=clock.0+now.saturating_sub(clock.1);let message=Message::json(wire::INPUT,&json!({"sequence":sequence,"deadline_ms":host_now+1000,"events":events}));if let Ok(message)=message{let _=channels.urgent.try_send(message);}}
                        else if let Some(events)=events.as_array(){for event in events{self.options.event(event);}}
                    }
                }}
                if now.saturating_sub(heartbeat)>=3000{ping=ping.wrapping_add(1);sent_pings.insert(ping,now);if sent_pings.len()>16{sent_pings.clear();}let _=channels.urgent.try_send(Message {kind:wire::PING,body:vec![ping]});heartbeat=now;}
                if now.saturating_sub(stats_at)>=2000{let elapsed=now.saturating_sub(stats_at).max(1);self.options.event(&json!({"action":"video.stats","fps":frames*1000/elapsed,"kbps":received_bytes*8/elapsed,"rtt_ms":rtt,"recoveries":0,"summary":format!("{} FPS · {} ms",frames*1000/elapsed,rtt)}));frames=0;received_bytes=0;stats_at=now;}
                let commands:Vec<_>=self.commands.lock().map(|mut queue|queue.drain(..).collect()).unwrap_or_default();for command in commands{if let Err(error)=commands_tx.try_send(command){if let std::sync::mpsc::TrySendError::Full(command)=error{self.options.event(&json!({"action":command["action"],"done":true,"error":"remote_command_busy","path":command["path"]}));}}}
            }
        }}}.await;
        self.gate.set(0, 0);
        drop(commands_tx);
        self.stop.cancel();
        channels.stop().await;
        drop(events_rx);
        let _ = tokio::task::block_in_place(|| worker.join());
        drop(monitor);
        if let Some(auth) = authorization {
            let _ = control(
                self.options.control,
                self.options.context,
                "DELETE",
                &format!("/netgo/v3/remote/sessions/{}", auth.session.id),
                None,
                "",
            );
        }
        result
    }
}
fn sha256(bytes: &[u8]) -> [u8; 32] {
    use sha2::Digest;
    sha2::Sha256::digest(bytes).into()
}
fn deadline(auth: &Authorization) -> Result<u64> {
    let remaining = auth.session.expires_at.timestamp_millis() - auth.server_unix_ms;
    if remaining <= 0 || remaining > 30000 {
        return Err(Error::Forbidden);
    }
    Ok(crate::clock::millis() + remaining as u64)
}
struct Rpc {
    urgent: mpsc::Sender<Message>,
    bulk: mpsc::Sender<Message>,
    pending: tokio::sync::Mutex<BTreeMap<u64, oneshot::Sender<Value>>>,
    next: AtomicU64,
    gate: Arc<Gate>,
}
impl Rpc {
    async fn call(&self, mut request: Value, epoch: u64) -> Result<Value> {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        request["id"] = id.into();
        let (sender, mut response) = oneshot::channel();
        self.pending.lock().await.insert(id, sender);
        let message = Message::json(wire::COMMAND, &request)?;
        let queue = if request["action"] == "file.write" {
            &self.bulk
        } else {
            &self.urgent
        };
        queue.send(message).await.map_err(|_| Error::Cancelled)?;
        let start = crate::clock::millis();
        let result = loop {
            if self.gate.stop.is_cancelled() || self.gate.epoch.load(Ordering::Acquire) != epoch {
                break Err(Error::Cancelled);
            }
            if crate::clock::millis().saturating_sub(start) > 8000 {
                break Err(Error::Unavailable("remote_command_timeout"));
            }
            tokio::select! {value=&mut response=>{let value=value.map_err(|_|Error::Cancelled)?;if value["error"].is_string(){break Err(Error::Transport(value["error"].as_str().unwrap_or("remote_command_failed").into()));}break Ok(value["result"].clone());},_=tokio::time::sleep(Duration::from_millis(20))=>{}}
        };
        self.pending.lock().await.remove(&id);
        result
    }
}
fn viewer_files(
    rpc: Arc<Rpc>,
    commands: std::sync::mpsc::Receiver<Value>,
    events: mpsc::Sender<Value>,
) {
    while let Ok(command) = commands.recv() {
        if rpc.gate.stop.is_cancelled() {
            break;
        }
        let action = command["action"].as_str().unwrap_or("");
        let epoch = rpc.gate.epoch.load(Ordering::Acquire);
        let required = match action {
            "upload" => CAP_UPLOAD,
            "download" | "file.list" => CAP_DOWNLOAD,
            "cancel" => CAP_VIEW,
            _ => CAP_CLIPBOARD,
        };
        let mut offset = 0u64;
        let mut size = 0u64;
        let mut progress = crate::clock::millis();
        let mut execute = || -> Result<Value> {
            if !rpc.gate.allows(required) {
                return Err(Error::Forbidden);
            }
            let call = |value| crate::runtime().block_on(rpc.call(value, epoch));
            if action == "cancel" {
                return call(json!({"action":"file.cancel"}));
            }
            if action == "clipboard.get" || action == "clipboard.set" || action == "file.list" {
                return call(command.clone());
            }
            let path = PathBuf::from(
                command["path"]
                    .as_str()
                    .ok_or(Error::Invalid("remote_invalid_path"))?,
            );
            let name = command["name"]
                .as_str()
                .ok_or(Error::Invalid("remote_invalid_file_name"))?;
            let mut local = Files::new(
                path.parent()
                    .ok_or(Error::Invalid("remote_invalid_path"))?
                    .to_path_buf(),
            )?;
            let local_name = path
                .file_name()
                .and_then(|v| v.to_str())
                .ok_or(Error::Invalid("remote_invalid_file_name"))?;
            let mut offset_local = 0u64;
            if action == "upload" {
                let info = local
                    .execute(&json!({"action":"file.open","name":local_name}), || {
                        rpc.gate.allows(required)
                    })?;
                let total = info["size"].as_u64().ok_or(Error::Protocol)?;
                size = total;
                let remote = call(json!({"action":"file.begin","name":name,"size":total}))?;
                let token = remote["token"].as_str().ok_or(Error::Protocol)?;
                loop {
                    let chunk = local.execute(
                        &json!({"action":"file.read","token":info["token"],"offset":offset_local}),
                        || rpc.gate.allows(required),
                    )?;
                    let bytes = crypto::decode(chunk["data"].as_str().ok_or(Error::Protocol)?)?;
                    if !bytes.is_empty() {
                        let written = call(
                            json!({"action":"file.write","token":token,"offset":offset_local,"data":chunk["data"]}),
                        )?;
                        offset_local += bytes.len() as u64;
                        offset = offset_local;
                        if written["offset"] != offset_local {
                            return Err(Error::Invalid("remote_file_offset"));
                        }
                    }
                    if crate::clock::millis().saturating_sub(progress) > 150 {
                        let _ = events.blocking_send(
                            json!({"action":action,"done":false,"bytes":offset_local,"size":total}),
                        );
                        progress = crate::clock::millis();
                    }
                    if chunk["done"] == true {
                        call(
                            json!({"action":"file.commit","token":token,"sha256":chunk["sha256"]}),
                        )?;
                        break;
                    }
                }
                Ok(json!({"bytes":offset_local,"size":total}))
            } else {
                let info = call(json!({"action":"file.open","name":name}))?;
                let total = info["size"].as_u64().ok_or(Error::Protocol)?;
                size = total;
                let local_info = local.execute(
                    &json!({"action":"file.begin","name":local_name,"size":total}),
                    || rpc.gate.allows(required),
                )?;
                loop {
                    let chunk = call(
                        json!({"action":"file.read","token":info["token"],"offset":offset_local}),
                    )?;
                    if chunk["offset"] != offset_local {
                        return Err(Error::Invalid("remote_file_offset"));
                    }
                    let data = crypto::decode(chunk["data"].as_str().ok_or(Error::Protocol)?)?;
                    if !data.is_empty() {
                        local.execute(&json!({"action":"file.write","token":local_info["token"],"offset":offset_local,"data":chunk["data"]}),||rpc.gate.allows(required))?;
                        offset_local += data.len() as u64;
                        offset = offset_local;
                    }
                    if crate::clock::millis().saturating_sub(progress) > 150 {
                        let _ = events.blocking_send(
                            json!({"action":action,"done":false,"bytes":offset_local,"size":total}),
                        );
                        progress = crate::clock::millis();
                    }
                    if chunk["done"] == true {
                        local.execute(&json!({"action":"file.commit","token":local_info["token"],"sha256":chunk["sha256"]}),||rpc.gate.allows(required))?;
                        break;
                    }
                }
                Ok(json!({"bytes":offset_local,"size":total}))
            }
        };
        let mut event = match execute() {
            Ok(mut value) => {
                value["action"] = action.into();
                value["done"] = true.into();
                value
            }
            Err(error) => {
                json!({"action":action,"done":true,"error":error.to_string(),"bytes":offset,"size":size})
            }
        };
        if command["path"].is_string() {
            event["path"] = command["path"].clone();
        }
        let _ = events.blocking_send(event);
    }
}
pub struct Host {
    pub options: Arc<HostOptions>,
    pub mode: HostMode,
    pub stop: CancellationToken,
    pub running: AtomicBool,
    directory: String,
}
impl Host {
    pub fn new(options: HostOptions, mode: HostMode, directory: String) -> Result<Arc<Self>> {
        if !capabilities_valid(options.capabilities)
            || options.open.is_none()
            || options.poll.is_none()
            || options.close.is_none()
            || options.active.is_none()
        {
            return Err(Error::Invalid("remote_invalid_options"));
        }
        Ok(Arc::new(Self {
            options: Arc::new(options),
            mode,
            stop: CancellationToken::new(),
            running: AtomicBool::new(false),
            directory,
        }))
    }
    pub async fn run(self: &Arc<Self>) -> Result<()> {
        if self.running.swap(true, Ordering::AcqRel) {
            return Err(Error::Conflict);
        }
        let result = self.run_inner().await;
        self.running.store(false, Ordering::Release);
        result
    }
    async fn run_inner(self: &Arc<Self>) -> Result<()> {
        let identity = match &self.mode {
            HostMode::Direct { identity, .. } => identity.clone(),
            _ => Identity::new(crypto::random_bytes::<32>()),
        };
        let boot = crypto::encode(&crypto::random_bytes::<16>());
        let endpoint = match &self.mode {
            HostMode::Direct { endpoint, .. } => *endpoint,
            HostMode::Site { .. } => {
                let context = control(
                    self.options.control,
                    self.options.context,
                    "CONTEXT",
                    "",
                    None,
                    "",
                )?;
                std::net::SocketAddr::new(
                    context["lease"]["ip"]
                        .as_str()
                        .ok_or(Error::Forbidden)?
                        .parse()
                        .map_err(|_| Error::Forbidden)?,
                    29990,
                )
            }
        };
        let listener = wire::Listener::bind(
            endpoint,
            &identity.key,
            matches!(self.mode, HostMode::Direct { .. }),
        )
        .await?;
        if let HostMode::Site { name, platform, .. } = &self.mode {
            let context = control(
                self.options.control,
                self.options.context,
                "CONTEXT",
                "",
                None,
                "",
            )?;
            control(
                self.options.control,
                self.options.context,
                "PUT",
                "/netgo/v3/remote/host",
                Some(
                    json!({"id":context["device_id"],"name":name,"platform":platform,"boot":boot,"transport_key":identity.code.to_str().unwrap_or(""),"enabled":true,"capabilities":self.options.capabilities,"require_consent":self.options.unattended==0,"port":listener.address()?.port(),"revision":1,"last_seen":now()}),
                ),
                "",
            )?;
        }
        let mut monitor = None;
        let (_idle, mut heartbeats) = mpsc::unbounded_channel();
        if matches!(self.mode, HostMode::Site { .. }) {
            let options = self.options.clone();
            let boot = boot.clone();
            let (owner, rx) = Monitor::start(move || {
                let context = control(options.control, options.context, "CONTEXT", "", None, "")?;
                control(
                    options.control,
                    options.context,
                    "POST",
                    "/netgo/v3/remote/host/heartbeat",
                    Some(json!({"id":context["device_id"],"boot":boot})),
                    "",
                )
                .map(|_| ())
            });
            monitor = Some(owner);
            heartbeats = rx;
        }
        self.options.status("remote_host_ready");
        let mut ticker = tokio::time::interval(Duration::from_millis(100));
        let result=async {loop {tokio::select! {
            _=self.stop.cancelled()=>break,
            update=heartbeats.recv(),if monitor.is_some()=>if let Some(Err(error))=update{return Err(error);},
            _=ticker.tick()=>{if !self.options.active(){break;}},
            accepted=listener.accept()=>if let Ok(connection)=accepted{let result=self.session(connection,&boot).await;if let Err(error)=result {self.options.status(&error.to_string());}self.options.status("remote_host_ready");}
        }}Ok(())}.await;
        drop(monitor);
        result
    }
    async fn session(&self, mut connection: wire::Connection, boot: &str) -> Result<()> {
        let hello = tokio::time::timeout(
            Duration::from_secs(5),
            wire::receive(&mut connection.stream),
        )
        .await
        .map_err(|_| Error::Unavailable("remote_handshake_timeout"))??;
        if hello.kind != wire::HELLO {
            return Err(Error::Protocol);
        }
        let hello = hello.value()?;
        if hello["wire_version"] != 4 {
            return Err(Error::Protocol);
        }
        let requested = hello["capabilities"].as_u64().unwrap_or(0) as u32;
        let gate = Gate::new(self.stop.child_token());
        let mut auth = None;
        match &self.mode {
            HostMode::Direct { select, .. } => {
                let offered = requested & self.options.capabilities;
                if !capabilities_valid(offered) {
                    return Err(Error::Forbidden);
                }
                let code = cstring(&crypto::encode(&connection.peer));
                let mut expires = 0i64;
                let caps = tokio::task::block_in_place(|| unsafe {
                    if let Some(select) = select {
                        select(self.options.context, code.as_ptr(), offered, &mut expires)
                    } else if self.options.consent.is_some_and(|callback| {
                        callback(self.options.context, code.as_ptr(), offered, &mut expires) == 1
                    }) {
                        offered
                    } else {
                        0
                    }
                });
                if !capabilities_valid(caps) || caps & !offered != 0 {
                    return Err(Error::Forbidden);
                }
                let deadline = if expires == 0 {
                    u64::MAX
                } else {
                    let remaining = expires - now().timestamp();
                    if remaining <= 0 || remaining > 30 * 86400 {
                        return Err(Error::Forbidden);
                    }
                    crate::clock::millis() + remaining as u64 * 1000
                };
                gate.set(caps, deadline);
            }
            HostMode::Site { .. } => {
                let id = hello["session_id"].as_str().ok_or(Error::Protocol)?;
                let inspected: Authorization = serde_json::from_value(control(
                    self.options.control,
                    self.options.context,
                    "GET",
                    &format!("/netgo/v3/remote/sessions/{id}"),
                    None,
                    "",
                )?)?;
                if inspected.session.host_boot != boot
                    || inspected.session.capabilities & !self.options.capabilities != 0
                {
                    return Err(Error::Forbidden);
                }
                let challenge = crypto::random_bytes::<32>();
                wire::send(
                    &mut connection.stream,
                    &Message::json(
                        wire::CHALLENGE,
                        &json!({"challenge":crypto::encode(&challenge)}),
                    )?,
                )
                .await?;
                let proof = tokio::time::timeout(
                    Duration::from_secs(10),
                    wire::receive(&mut connection.stream),
                )
                .await
                .map_err(|_| Error::Unavailable("remote_handshake_timeout"))??;
                if proof.kind != wire::PROOF {
                    return Err(Error::Protocol);
                }
                let proof = proof.value()?;
                if proof["challenge"] != crypto::encode(&challenge)
                    || proof["channel"] != crypto::encode(&connection.channel)
                {
                    return Err(Error::Forbidden);
                }
                let accepted: Authorization = serde_json::from_value(control(
                    self.options.control,
                    self.options.context,
                    "POST",
                    &format!("/netgo/v3/remote/sessions/{id}/consume"),
                    Some(json!({"sequence":inspected.session.sequence,"boot":boot,"proof":proof})),
                    "",
                )?)?;
                let claims = ticket::verify(
                    &VerifyingKey::from_bytes(&crypto::fixed(&accepted.site_key)?)
                        .map_err(|_| Error::Forbidden)?,
                    &crypto::decode(&accepted.ticket)?,
                )?;
                if claims.binding != crypto::fixed::<32>(&accepted.session.binding)?
                    || claims.session != crypto::fixed::<16>(id)?
                    || accepted.session.host_boot != boot
                {
                    return Err(Error::Forbidden);
                }
                if accepted.session.require_consent {
                    let user = cstring(&accepted.session.user_id);
                    if !self.options.consent.is_some_and(|callback| {
                        tokio::task::block_in_place(|| unsafe {
                            callback(
                                self.options.context,
                                user.as_ptr(),
                                accepted.session.capabilities,
                                std::ptr::null_mut(),
                            )
                        }) == 1
                    }) {
                        return Err(Error::Forbidden);
                    }
                }
                gate.set(accepted.session.capabilities, deadline(&accepted)?);
                auth = Some(accepted);
            }
        }
        let caps = gate.caps.load(Ordering::Acquire);
        let (mut width, mut height, mut fps) = (0, 0, 0);
        if !gate.allows(CAP_VIEW) {
            return Err(Error::Forbidden);
        }
        if tokio::task::block_in_place(|| unsafe {
            self.options.open.expect("validated")(
                self.options.context,
                caps,
                &mut width,
                &mut height,
                &mut fps,
            )
        }) != 0
        {
            if let Some(close) = self.options.close {
                unsafe { close(self.options.context) };
            }
            return Err(Error::Unavailable("remote_capture_unavailable"));
        }
        let result = self
            .media_session(
                connection,
                gate.clone(),
                auth.clone(),
                width,
                height,
                fps,
                boot,
            )
            .await;
        gate.set(0, 0);
        gate.stop.cancel();
        let context = ActiveContext {
            gate: gate.clone(),
            cap: CAP_INPUT,
            epoch: gate.epoch.load(Ordering::Acquire),
        };
        if let Some(input) = self.options.input {
            let release = cstring("{\"type\":\"release\"}");
            tokio::task::block_in_place(|| unsafe {
                input(
                    self.options.context,
                    release.as_ptr(),
                    release.as_bytes().len(),
                    Some(active),
                    (&context as *const ActiveContext).cast_mut().cast(),
                )
            });
        }
        if let Some(close) = self.options.close {
            tokio::task::block_in_place(|| unsafe { close(self.options.context) });
        }
        if let Some(auth) = auth {
            let _ = control(
                self.options.control,
                self.options.context,
                "DELETE",
                &format!("/netgo/v3/remote/sessions/{}", auth.session.id),
                None,
                "",
            );
        }
        result
    }
    async fn media_session(
        &self,
        mut connection: wire::Connection,
        gate: Arc<Gate>,
        mut auth: Option<Authorization>,
        mut width: u32,
        mut height: u32,
        mut fps: u32,
        boot: &str,
    ) -> Result<()> {
        if width == 0 || height == 0 || width > 16384 || height > 16384 || !(1..=120).contains(&fps)
        {
            return Err(Error::Invalid("remote_invalid_format"));
        }
        wire::send(&mut connection.stream,&Message::json(wire::ACCEPTED,&json!({"width":width,"height":height,"fps":fps,"capabilities":gate.caps.load(Ordering::Acquire),"input_clock_ms":crate::clock::millis()}))?).await?;
        let output_gate = gate.clone();
        let mut channels = Channels::authorized(
            connection.stream,
            Arc::new(move |message| message_allowed(&output_gate, message)),
        );
        let (commands, requests) = std::sync::mpsc::sync_channel::<Value>(9);
        let options = self.options.clone();
        let worker_gate = gate.clone();
        let directory = self.directory.clone();
        let high = channels.urgent.clone();
        let bulk = channels.bulk.clone();
        let worker = std::thread::spawn(move || {
            host_commands(options, worker_gate, directory, requests, high, bulk)
        });
        let mut monitor = None;
        let (_idle, mut inspections) = mpsc::unbounded_channel();
        if let Some(initial) = auth.clone() {
            let options = self.options.clone();
            let (owner, rx) = Monitor::start(move || {
                serde_json::from_value(control(
                    options.control,
                    options.context,
                    "GET",
                    &format!("/netgo/v3/remote/sessions/{}", initial.session.id),
                    None,
                    "",
                )?)
                .map_err(Into::into)
            });
            monitor = Some(owner);
            inspections = rx;
        }
        let mut ticker = tokio::time::interval(Duration::from_millis(5));
        let mut packet = vec![0; wire::MAX_PICTURE];
        let mut last_input = 0u64;
        let mut last_rx = crate::clock::millis();
        let mut picture_task: Option<tokio::task::JoinHandle<Result<()>>> = None;
        let result=async {loop {tokio::select! {
            _=gate.stop.cancelled()=>break Ok(()),
            update=inspections.recv(),if monitor.is_some()=>if let Some(update)=update{match update {Ok(fresh)=>{let fresh:Authorization=fresh;if fresh.session.host_boot!=boot||fresh.session.capabilities&!gate.caps.load(Ordering::Acquire)!=0{break Err(Error::Forbidden);}let changed=fresh.session.capabilities!=gate.caps.load(Ordering::Acquire);gate.set(fresh.session.capabilities,deadline(&fresh)?);auth=Some(fresh);if changed {release_input(&self.options,&gate);let _=channels.urgent.try_send(Message::json(wire::ACCEPTED,&json!({"width":width,"height":height,"fps":fps,"capabilities":gate.caps.load(Ordering::Acquire)}))?);}},Err(Error::Unauthorized|Error::Forbidden|Error::NotFound)=>break Err(Error::Forbidden),Err(_)=>{}}},
            incoming=channels.incoming.recv()=>{
                let message=match incoming{Some(Ok(message))=>message,Some(Err(error))=>break Err(error),None=>break Err(Error::Cancelled)};last_rx=crate::clock::millis();
                match message.kind {
                    wire::PING=>if message.body.len()==1{let mut body=message.body;body.extend_from_slice(&crate::clock::millis().to_be_bytes());let _=channels.urgent.try_send(Message {kind:wire::PING,body});},
                    wire::INPUT=>{
                        if !gate.allows(CAP_INPUT){break Err(Error::Forbidden);}let value=message.value()?;let sequence=value["sequence"].as_u64().unwrap_or(0);let expires=value["deadline_ms"].as_u64().unwrap_or(0);
                        if sequence<=last_input||!input::valid_batch(&value["events"]){break Err(Error::Invalid("remote_invalid_input"));}last_input=sequence;let mut receipts=Vec::new();
                        for event in value["events"].as_array().expect("validated"){let mut error=None;
                            if expires<=crate::clock::millis(){error=Some("remote_input_interrupted");}else if let Some(callback)=self.options.input{
                                let context=ActiveContext {gate:gate.clone(),cap:CAP_INPUT,epoch:gate.epoch.load(Ordering::Acquire)};let text=cstring(&event.to_string());
                                loop{if !gate.allows(CAP_INPUT)||crate::clock::millis()>=expires{error=Some("remote_input_interrupted");break;}
                                    let result=tokio::task::block_in_place(||unsafe {callback(self.options.context,text.as_ptr(),text.as_bytes().len(),Some(active),(&context as *const ActiveContext).cast_mut().cast())});
                                    if result==2{tokio::time::sleep(Duration::from_millis(2)).await;continue;}if result!=0{error=Some("remote_input_interrupted");}break;
                                }
                            }else{error=Some("remote_input_unsupported");}
                            if error.is_some(){release_input(&self.options,&gate);}
                            receipts.push(input::receipt(event,error));
                        }
                        let _=channels.urgent.try_send(Message::json(wire::INPUT_RESULT,&receipts.into())?);
                    },
                    wire::INPUT_RELEASE=>release_input(&self.options,&gate),
                    wire::KEYFRAME=>if gate.allows(CAP_VIEW){if let Some(request)=self.options.request_keyframe{unsafe {request(self.options.context)};}},
                    wire::COMMAND=>{let command=message.value()?;if command["id"].as_u64().is_none(){break Err(Error::Invalid("remote_invalid_command"));}
                        if command["action"]=="file.cancel"{gate.epoch.fetch_add(1,Ordering::AcqRel);}
                        if let Err(std::sync::mpsc::TrySendError::Full(command))=commands.try_send(command){let _=channels.urgent.try_send(Message::json(wire::RESPONSE,&json!({"id":command["id"],"error":"remote_command_busy"}))?);}
                    },
                    wire::RENEW=>{let Some(previous)=&auth else{break Err(Error::Protocol)};let value=message.value()?;
                        let signed=crypto::decode(value["ticket"].as_str().ok_or(Error::Protocol)?)?;
                        let site=VerifyingKey::from_bytes(&crypto::fixed(&previous.site_key)?).map_err(|_|Error::Forbidden)?;let claims=ticket::verify(&site,&signed)?;
                        if claims.session!=crypto::fixed::<16>(&previous.session.id)?||claims.binding!=crypto::fixed::<32>(&previous.session.binding)?||claims.sequence<previous.session.sequence||claims.capabilities&!gate.caps.load(Ordering::Acquire)!=0 {break Err(Error::Forbidden);}
                    },
                    wire::CLOSE=>break Ok(()),_=>break Err(Error::Invalid("remote_unexpected_message"))
                }
            },
            _=ticker.tick()=>{
                if !self.options.active()||!gate.allows(CAP_VIEW){break Err(Error::Cancelled);}let now=crate::clock::millis();if now.saturating_sub(last_rx)>15000{break Err(Error::Unavailable("remote_heartbeat_timeout"));}
                if picture_task.as_ref().is_some_and(|task|task.is_finished()){if let Some(task)=picture_task.take(){if let Ok(Err(error))=task.await{break Err(error);}}}
                if picture_task.is_none(){let mut kind=0;let mut length=0;let poll=self.options.poll.expect("validated");let result=tokio::task::block_in_place(||unsafe {poll(self.options.context,&mut kind,packet.as_mut_ptr(),packet.len(),&mut length)});
                    if result!=0||length>packet.len(){break Err(Error::Unavailable("remote_capture_unavailable"));}
                    if length!=0&&gate.allows(CAP_VIEW){if kind==wire::VIDEO{let bytes=Arc::new(packet[..length].to_vec());let queue=channels.bulk.clone();picture_task=Some(crate::runtime().spawn(async move {
                        for (index,fragment) in bytes.chunks(wire::FRAGMENT_BYTES).enumerate(){let mut body=Vec::with_capacity(fragment.len()+8);body.extend_from_slice(&(bytes.len() as u32).to_be_bytes());body.extend_from_slice(&((index*wire::FRAGMENT_BYTES) as u32).to_be_bytes());body.extend_from_slice(fragment);queue.send(Message {kind:wire::FRAGMENT,body}).await.map_err(|_|Error::Cancelled)?;}Ok(())
                    }));}else if kind==wire::AUDIO&&gate.allows(CAP_AUDIO)&&length<=3840&&length%4==0{let _=channels.bulk.try_send(Message {kind,body:packet[..length].to_vec()});}
                    else if kind==wire::ACCEPTED{let mut value:Value=serde_json::from_slice(&packet[..length])?;width=value["width"].as_u64().unwrap_or(0) as u32;height=value["height"].as_u64().unwrap_or(0) as u32;fps=value["fps"].as_u64().unwrap_or(0) as u32;value["capabilities"]=gate.caps.load(Ordering::Acquire).into();let _=channels.urgent.try_send(Message::json(wire::ACCEPTED,&value)?);}
                    else {break Err(Error::Invalid("remote_invalid_media"));}}
                }
            }
        }}}.await;
        gate.set(0, 0);
        gate.stop.cancel();
        drop(commands);
        if let Some(task) = picture_task {
            task.abort();
            let _ = task.await;
        }
        channels.stop().await;
        let _ = tokio::task::block_in_place(|| worker.join());
        drop(monitor);
        result
    }
}
fn release_input(options: &HostOptions, gate: &Arc<Gate>) {
    if let Some(callback) = options.input {
        let text = cstring("{\"type\":\"release\"}");
        let context = ActiveContext {
            gate: gate.clone(),
            cap: CAP_INPUT,
            epoch: gate.epoch.load(Ordering::Acquire),
        };
        tokio::task::block_in_place(|| unsafe {
            callback(
                options.context,
                text.as_ptr(),
                text.as_bytes().len(),
                Some(active),
                (&context as *const ActiveContext).cast_mut().cast(),
            )
        });
    }
}
fn host_commands(
    options: Arc<HostOptions>,
    gate: Arc<Gate>,
    directory: String,
    requests: std::sync::mpsc::Receiver<Value>,
    high: mpsc::Sender<Message>,
    bulk: mpsc::Sender<Message>,
) {
    let mut files = None;
    while let Ok(request) = requests.recv() {
        if gate.stop.is_cancelled() {
            break;
        }
        let epoch = gate.epoch.load(Ordering::Acquire);
        let action = request["action"].as_str().unwrap_or("");
        let required = match action {
            "file.begin" | "file.write" | "file.commit" => CAP_UPLOAD,
            "file.list" | "file.open" | "file.read" => CAP_DOWNLOAD,
            "file.cancel" => CAP_VIEW,
            _ => CAP_CLIPBOARD,
        };
        let execute = (|| -> Result<Value> {
            if !gate.allows(required) {
                return Err(Error::Forbidden);
            }
            if action.starts_with("clipboard.") {
                let callback = options
                    .clipboard
                    .ok_or(Error::Unavailable("remote_clipboard_unavailable"))?;
                let context = ActiveContext {
                    gate: gate.clone(),
                    cap: CAP_CLIPBOARD,
                    epoch,
                };
                let text = request["text"].as_str().unwrap_or("");
                if text.len() > 8192 || text.contains('\0') {
                    return Err(Error::Invalid("remote_clipboard_too_large"));
                }
                let mut output = vec![0; 8192];
                let mut length = 0;
                if unsafe {
                    callback(
                        options.context,
                        i32::from(action == "clipboard.get"),
                        text.as_ptr().cast(),
                        text.len(),
                        output.as_mut_ptr().cast(),
                        output.len(),
                        &mut length,
                        Some(active),
                        (&context as *const ActiveContext).cast_mut().cast(),
                    )
                } != 0
                    || length > output.len()
                {
                    return Err(Error::Unavailable("remote_clipboard_failed"));
                }
                return Ok(if action == "clipboard.get" {
                    json!({"text":std::str::from_utf8(&output[..length]).map_err(|_|Error::Invalid("invalid_utf8"))?})
                } else {
                    json!({"done":true})
                });
            }
            if directory.is_empty() {
                return Err(Error::Unavailable("remote_files_unavailable"));
            }
            if files.is_none() {
                files = Some(Files::new(PathBuf::from(&directory))?);
            }
            files.as_mut().expect("created").execute(&request, || {
                gate.allows(required) && gate.epoch.load(Ordering::Acquire) == epoch
            })
        })();
        let value = match execute {
            Ok(value) => json!({"id":request["id"],"result":value,"_required_cap":required}),
            Err(error) => {
                json!({"id":request["id"],"error":error.to_string(),"_required_cap":CAP_VIEW})
            }
        };
        let queue = if action == "file.read" { &bulk } else { &high };
        if let Ok(message) = Message::json(wire::RESPONSE, &value) {
            if queue.blocking_send(message).is_err() {
                break;
            }
        }
    }
}
fn message_allowed(gate: &Gate, message: &Message) -> bool {
    let cap = match message.kind {
        wire::CLOSE => return true,
        wire::AUDIO => CAP_AUDIO,
        wire::INPUT => CAP_INPUT,
        wire::COMMAND => {
            let Ok(value) = message.value() else {
                return false;
            };
            match value["action"].as_str().unwrap_or("") {
                "file.begin" | "file.write" | "file.commit" => CAP_UPLOAD,
                "file.list" | "file.open" | "file.read" => CAP_DOWNLOAD,
                "file.cancel" => CAP_VIEW,
                _ => CAP_CLIPBOARD,
            }
        }
        wire::RESPONSE => message
            .value()
            .ok()
            .and_then(|v| v["_required_cap"].as_u64())
            .unwrap_or(CAP_VIEW as u64) as u32,
        _ => CAP_VIEW,
    };
    gate.allows(cap)
}
