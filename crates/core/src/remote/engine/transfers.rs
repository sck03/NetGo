//! File I/O is serialized on each side. A window bounds both memory and outstanding work.
use super::*;

const WINDOW: usize = 4;
type Replies = mpsc::Sender<TransferPacket>;

pub(super) struct Rpc {
    queue: mpsc::Sender<Message>,
    pending: Mutex<Option<(u64, Replies)>>,
    next: AtomicU64,
    gate: Arc<Gate>,
}

impl Rpc {
    pub(super) fn new(channels: &Channels, gate: Arc<Gate>) -> Arc<Self> {
        Arc::new(Self {
            queue: channels.bulk.clone(),
            pending: Mutex::default(),
            next: AtomicU64::new(1),
            gate,
        })
    }

    pub(super) fn complete(&self, response: TransferPacket) -> Result<()> {
        let id = response.meta["id"].as_u64().ok_or(Error::Protocol)?;
        if let Some((waiting, tx)) = self.pending.lock().map_err(|_| Error::Cancelled)?.as_ref()
            && *waiting == id
            && let Err(mpsc::error::TrySendError::Full(_)) = tx.try_send(response)
        {
            return Err(Error::Protocol);
        }
        Ok(())
    }

    // The sole file worker issues one window at a time. Cancellation travels through
    // the same FIFO as opens/writes so it can never overtake its own reservation.
    fn exchange(
        &self,
        requests: Vec<TransferPacket>,
        stop: &CancellationToken,
    ) -> Result<Vec<TransferPacket>> {
        let count = requests.len();
        let writing = requests[0].meta["action"] == "file.write";
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let (tx, mut rx) = mpsc::channel(WINDOW);
        *self.pending.lock().map_err(|_| Error::Cancelled)? = Some((id, tx));
        let exchange = async {
            for (index, mut packet) in requests.into_iter().enumerate() {
                packet.meta["id"] = id.into();
                let kind = if writing {
                    packet.meta["ack"] = Value::Bool(index + 1 == count);
                    wire::FILE_WRITE
                } else {
                    wire::COMMAND
                };
                self.queue
                    .send(packet.encode(kind)?)
                    .await
                    .map_err(|_| Error::Cancelled)?;
            }
            let mut result = Vec::with_capacity(count);
            for _ in 0..if writing { 1 } else { count } {
                let mut packet = rx.recv().await.ok_or(Error::Cancelled)?;
                if let Some(code) = packet.meta["error"].as_str() {
                    return Err(Error::remote(code));
                }
                packet.meta = packet.meta["result"].take();
                if !packet.meta.is_object() {
                    return Err(Error::Protocol);
                }
                result.push(packet);
            }
            Ok(result)
        };
        let result = crate::runtime().block_on(async {
            tokio::select! {
                biased;
                _ = self.gate.stop.cancelled() => Err(Error::Cancelled),
                _ = stop.cancelled() => Err(Error::Cancelled),
                _ = tokio::time::sleep(Duration::from_secs(8)) => Err(Error::Unavailable("remote_command_timeout")),
                result = exchange => result,
            }
        });
        self.pending.lock().map_err(|_| Error::Cancelled)?.take();
        result
    }

    fn call(&self, meta: Value, stop: &CancellationToken) -> Result<Value> {
        Ok(self
            .exchange(vec![TransferPacket::json(meta)], stop)?
            .remove(0)
            .meta)
    }
}

/// Shared by all native clients, including queued and terminal snapshots.
#[derive(Default, serde::Serialize)]
pub struct TransferProgress {
    pub bytes: u64,
    pub size: u64,
    pub bytes_per_second: u64,
    pub eta_seconds: Option<u64>,
}

struct Progress<'a> {
    job: &'a Job,
    events: &'a mpsc::Sender<Value>,
    started: u64,
    previous: u64,
    bytes: u64,
    size: u64,
}

impl Progress<'_> {
    fn snapshot(&self, now: u64) -> Value {
        let speed = self.bytes * 1000 / now.saturating_sub(self.started).max(1);
        json!(TransferProgress {
            bytes: self.bytes,
            size: self.size,
            bytes_per_second: speed,
            eta_seconds: (speed != 0).then(|| self.size.saturating_sub(self.bytes).div_ceil(speed)),
        })
    }

    fn advance(&mut self, offset: u64) {
        self.bytes = offset;
        let now = crate::clock::millis();
        if now.saturating_sub(self.previous) >= 150 {
            let mut event = self.snapshot(now);
            event["done"] = false.into();
            let _ = self.events.try_send(self.job.event(event));
            self.previous = now;
        }
    }

    fn execute(&mut self, rpc: &Rpc) -> Result<Value> {
        let command = &self.job.command;
        let action = command["action"].as_str().unwrap_or("");
        if self.job.stop.is_cancelled() {
            return Err(Error::Cancelled);
        }
        if !rpc.gate.allows(request_capability(action)) {
            return Err(Error::Forbidden);
        }
        if !matches!(action, "upload" | "download") {
            return rpc.call(command.clone(), &self.job.stop);
        }
        let token = crypto::id();
        let result = self.transfer(rpc, action == "upload", &token);
        if result.is_err() && !rpc.gate.stop.is_cancelled() {
            // The token is allocated locally, even an unacknowledged open can be undone.
            let _ = rpc.call(
                json!({"action":"file.cancel","token":token}),
                &rpc.gate.stop,
            );
        }
        result?;
        Ok(self.snapshot(crate::clock::millis()))
    }

    fn transfer(&mut self, rpc: &Rpc, upload: bool, token: &str) -> Result<()> {
        let job = self.job;
        let name = &job.command["name"];
        let path = PathBuf::from(
            job.command["path"]
                .as_str()
                .ok_or(Error::Invalid("remote_invalid_path"))?,
        );
        let mut local = Files::new(
            path.parent()
                .ok_or(Error::Invalid("remote_invalid_path"))?
                .to_path_buf(),
        )?;
        let local_name = path
            .file_name()
            .and_then(|v| v.to_str())
            .ok_or(Error::Invalid("remote_invalid_file_name"))?;
        let allowed = || {
            !job.stop.is_cancelled()
                && rpc
                    .gate
                    .allows(if upload { CAP_UPLOAD } else { CAP_DOWNLOAD })
        };
        let call = |meta| rpc.call(meta, &job.stop);
        let open = |name: &str| json!({"action":"file.open","token":token,"name":name});
        let remote_name = name
            .as_str()
            .ok_or(Error::Invalid("remote_invalid_file_name"))?;
        let info = if upload {
            local.execute(&open(local_name), allowed)?
        } else {
            call(open(remote_name))?
        };
        self.size = info["size"]
            .as_u64()
            .filter(|n| *n <= files::MAX_FILE)
            .ok_or(Error::Protocol)?;
        let begin = json!({"action":"file.begin","token":token,"name":if upload {remote_name} else {local_name},"size":self.size});
        if upload {
            call(begin)?;
        } else {
            local.execute(&begin, allowed)?;
        }
        let mut digest = None;
        // A zero-length file still has a final block carrying its digest.
        loop {
            if !allowed() {
                return Err(Error::Cancelled);
            }
            let mut requests = Vec::with_capacity(WINDOW);
            let mut end = self.bytes;
            for _ in 0..WINDOW {
                if upload {
                    let chunk = local.read(token, end)?;
                    digest = chunk.digest;
                    if !chunk.bytes.is_empty() {
                        requests.push(TransferPacket {
                            meta: json!({"action":"file.write","token":token,"offset":end}),
                            data: chunk.bytes,
                        });
                    }
                } else {
                    requests.push(TransferPacket::json(
                        json!({"action":"file.read","token":token,"offset":end}),
                    ));
                }
                end = (end + files::CHUNK as u64).min(self.size);
                if end == self.size {
                    break;
                }
            }
            if upload {
                if !requests.is_empty()
                    && rpc.exchange(requests, &job.stop)?[0].meta["offset"] != end
                {
                    return Err(Error::Invalid("remote_file_offset"));
                }
            } else {
                let mut offset = self.bytes;
                for reply in rpc.exchange(requests, &job.stop)? {
                    if !allowed() {
                        return Err(Error::Cancelled);
                    }
                    if reply.meta["offset"] != offset
                        || reply.data.len() as u64 != (self.size - offset).min(files::CHUNK as u64)
                    {
                        return Err(Error::Invalid("remote_file_offset"));
                    }
                    if !reply.data.is_empty() {
                        offset = local.write(token, offset, &reply.data)?;
                    }
                    digest = reply.meta["sha256"].as_str().map(str::to_owned);
                }
                if offset != end {
                    return Err(Error::Invalid("remote_file_offset"));
                }
            }
            self.advance(end);
            if end == self.size {
                break;
            }
        }
        let commit =
            json!({"action":"file.commit","token":token,"sha256":digest.ok_or(Error::Protocol)?});
        if upload {
            call(commit)?;
        } else {
            local.execute(&commit, allowed)?;
        }
        Ok(())
    }
}

pub(super) fn viewer_files(
    rpc: Arc<Rpc>,
    jobs: Arc<Jobs>,
    commands: std::sync::mpsc::Receiver<Job>,
    events: mpsc::Sender<Value>,
) {
    while let Ok(job) = commands.recv() {
        if rpc.gate.stop.is_cancelled() {
            break;
        }
        let started = crate::clock::millis();
        let mut progress = Progress {
            job: &job,
            events: &events,
            started,
            previous: started,
            bytes: 0,
            size: 0,
        };
        let mut event = progress.execute(&rpc).unwrap_or_else(|error| {
            let mut event = progress.snapshot(crate::clock::millis());
            event["error"] = if job.stop.is_cancelled() {
                "remote_transfer_cancelled".into()
            } else {
                error.to_string().into()
            };
            event
        });
        event["done"] = true.into();
        jobs.finish(job.id);
        if events.blocking_send(job.event(event)).is_err() {
            break;
        }
    }
}

mod receiver;
pub(super) use receiver::host_commands;
