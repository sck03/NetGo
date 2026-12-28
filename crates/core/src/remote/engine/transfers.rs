use super::*;

pub(super) struct Rpc {
    urgent: mpsc::Sender<Message>,
    bulk: mpsc::Sender<Message>,
    pending: tokio::sync::Mutex<BTreeMap<u64, oneshot::Sender<Value>>>,
    next: AtomicU64,
    gate: Arc<Gate>,
}

impl Rpc {
    pub(super) fn new(channels: &Channels, gate: Arc<Gate>) -> Arc<Self> {
        Arc::new(Self {
            urgent: channels.urgent.clone(),
            bulk: channels.bulk.clone(),
            pending: tokio::sync::Mutex::new(BTreeMap::new()),
            next: AtomicU64::new(1),
            gate,
        })
    }
    pub(super) async fn complete(&self, response: Value) {
        if let Some(id) = response["id"].as_u64()
            && let Some(waiter) = self.pending.lock().await.remove(&id)
        {
            let _ = waiter.send(response);
        }
    }
    async fn call(&self, mut request: Value, epoch: u64) -> Result<Value> {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        request["id"] = id.into();
        let message = Message::json(wire::COMMAND, &request)?;
        let queue = if request["action"] == "file.write" {
            &self.bulk
        } else {
            &self.urgent
        };
        let (sender, response) = oneshot::channel();
        self.pending.lock().await.insert(id, sender);
        let exchange = async {
            queue.send(message).await.map_err(|_| Error::Cancelled)?;
            let value = response.await.map_err(|_| Error::Cancelled)?;
            if let Some(code) = value["error"].as_str() {
                return Err(Error::Transport(code.into()));
            }
            Ok(value["result"].clone())
        };
        let cancelled = async {
            while self.gate.epoch.load(Ordering::Acquire) == epoch {
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
        };
        // The deadline includes time spent waiting for outbound queue capacity.
        let result = tokio::select! {
            biased;
            _ = self.gate.stop.cancelled() => Err(Error::Cancelled),
            _ = cancelled => Err(Error::Cancelled),
            _ = tokio::time::sleep(Duration::from_secs(8)) => Err(Error::Unavailable("remote_command_timeout")),
            result = exchange => result,
        };
        self.pending.lock().await.remove(&id);
        result
    }
}

pub(super) fn viewer_files(
    rpc: Arc<Rpc>,
    commands: std::sync::mpsc::Receiver<Value>,
    events: mpsc::Sender<Value>,
) {
    let mut transfer_id = 0u64;
    while let Ok(command) = commands.recv() {
        transfer_id += 1;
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
                            json!({"action":action,"transfer_id":transfer_id,"name":command["name"],"done":false,"bytes":offset_local,"size":total}),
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
                            json!({"action":action,"transfer_id":transfer_id,"name":command["name"],"done":false,"bytes":offset_local,"size":total}),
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
            event["name"] = command["name"].clone();
            event["transfer_id"] = transfer_id.into();
        }
        let _ = events.blocking_send(event);
    }
}
pub(super) fn host_commands(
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
