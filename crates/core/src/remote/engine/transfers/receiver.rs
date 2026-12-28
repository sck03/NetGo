//! Ordered host-side operations with an independent capability check before every I/O.
use super::*;

pub(crate) fn host_commands(
    options: Arc<HostOptions>,
    gate: Arc<Gate>,
    directory: String,
    requests: std::sync::mpsc::Receiver<TransferPacket>,
    high: mpsc::Sender<Message>,
    bulk: mpsc::Sender<Message>,
) {
    let mut files = None;
    while let Ok(mut packet) = requests.recv() {
        if gate.stop.is_cancelled() {
            break;
        }
        let request = &packet.meta;
        let action = request["action"].as_str().unwrap_or("");
        let required = request_capability(action);
        let execute = (|| -> Result<Value> {
            if !gate.allows(required) {
                return Err(Error::Forbidden);
            }
            if matches!(action, "clipboard.get" | "clipboard.set") {
                let callback = options
                    .clipboard
                    .ok_or(Error::Unavailable("remote_clipboard_unavailable"))?;
                let context = ActiveContext {
                    gate: gate.clone(),
                    cap: CAP_CLIPBOARD,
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
            let files = files.as_mut().expect("created");
            if matches!(action, "file.write" | "file.read") {
                let token = request["token"]
                    .as_str()
                    .ok_or(Error::Invalid("remote_invalid_file_token"))?;
                let offset = request["offset"]
                    .as_u64()
                    .ok_or(Error::Invalid("remote_file_offset"))?;
                if action == "file.write" {
                    let written = files.write(token, offset, &packet.data)?;
                    return Ok(json!({"offset":written}));
                }
                let chunk = files.read(token, offset)?;
                packet.data = chunk.bytes;
                return Ok(json!({"offset":offset,"sha256":chunk.digest}));
            }
            files.execute(request, || gate.allows(required))
        })();
        if action == "file.write" && execute.is_ok() && request["ack"] == false {
            continue;
        }
        let binary = action == "file.read" && execute.is_ok();
        let meta = match execute {
            Ok(value) => json!({"id":request["id"],"result":value,"_required_cap":required}),
            Err(error) => {
                json!({"id":request["id"],"error":error.to_string(),"_required_cap":CAP_VIEW})
            }
        };
        let (reply, queue) = if binary {
            (
                TransferPacket {
                    meta,
                    data: packet.data,
                }
                .encode(wire::FILE_DATA),
                &bulk,
            )
        } else {
            (Message::json(wire::RESPONSE, &meta), &high)
        };
        if reply.is_err() || queue.blocking_send(reply.expect("encoded")).is_err() {
            break;
        }
    }
}
