//! File I/O is serialized on each side. A window bounds both memory and outstanding work.
use super::*;

// Keep at most 256 KiB of file payload in flight while allowing control traffic
// to preempt between 16 KiB chunks.
pub(super) const WINDOW: usize = 16;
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
            queue: channels.files.clone(),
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

    // One serial worker owns the request FIFO. Late responses are ignored by id,
    // and a cancel can never overtake the open or writes it belongs to.
    fn exchange<'a>(&'a self, stop: &'a CancellationToken) -> Result<Exchange<'a>> {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let (tx, replies) = mpsc::channel(WINDOW);
        let mut pending = self.pending.lock().map_err(|_| Error::Cancelled)?;
        if pending.is_some() {
            return Err(Error::Conflict);
        }
        *pending = Some((id, tx));
        Ok(Exchange {
            rpc: self,
            stop,
            id,
            replies,
        })
    }

    fn call(&self, meta: Value, stop: &CancellationToken) -> Result<Value> {
        let mut exchange = self.exchange(stop)?;
        exchange.send(TransferPacket::json(meta), wire::COMMAND)?;
        Ok(exchange.receive()?.meta)
    }
}

struct Exchange<'a> {
    rpc: &'a Rpc,
    stop: &'a CancellationToken,
    id: u64,
    replies: mpsc::Receiver<TransferPacket>,
}

impl Drop for Exchange<'_> {
    fn drop(&mut self) {
        if let Ok(mut pending) = self.rpc.pending.lock() {
            pending.take();
        }
    }
}

impl Exchange<'_> {
    fn send(&self, mut packet: TransferPacket, kind: u32) -> Result<()> {
        packet.meta["id"] = self.id.into();
        let message = packet.encode(kind)?;
        let send = async {
            self.rpc
                .queue
                .send(message)
                .await
                .map_err(|_| Error::Cancelled)
        };
        wait_for_io(&self.rpc.gate.stop, self.stop, send)
    }

    fn receive(&mut self) -> Result<TransferPacket> {
        let receive = async { self.replies.recv().await.ok_or(Error::Cancelled) };
        let mut packet = wait_for_io(&self.rpc.gate.stop, self.stop, receive)?;
        if let Some(code) = packet.meta["error"].as_str() {
            return Err(Error::remote(code));
        }
        packet.meta = packet.meta["result"].take();
        if !packet.meta.is_object() {
            return Err(Error::Protocol);
        }
        Ok(packet)
    }
}

fn wait_for_io<T>(
    session: &CancellationToken,
    job: &CancellationToken,
    io: impl Future<Output = Result<T>>,
) -> Result<T> {
    crate::runtime().block_on(async {
        tokio::select! {
            biased;
            _ = session.cancelled() => Err(Error::Cancelled),
            _ = job.cancelled() => Err(Error::Cancelled),
            _ = tokio::time::sleep(Duration::from_secs(8)) => Err(Error::Unavailable("remote_command_timeout")),
            result = io => result,
        }
    })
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
        if self.job.stop.is_cancelled() {
            return Err(Error::Cancelled);
        }
        if !rpc.gate.allows(command.required()) {
            return Err(Error::Forbidden);
        }
        let call = |request| rpc.call(request, &self.job.stop);
        let upload = match command {
            ViewerCommand::GetClipboard {} => {
                let response = call(json!({"action":command.action()}))?;
                input::clipboard_text(response["text"].as_str())?;
                return Ok(response);
            }
            ViewerCommand::SetClipboard { text } => {
                return call(json!({"action":command.action(),"text":text}));
            }
            ViewerCommand::List { after } => {
                return call(json!({"action":command.action(),"after":after}));
            }
            ViewerCommand::Upload { .. } => true,
            ViewerCommand::Download { .. } => false,
            _ => return Err(Error::Invalid("remote_invalid_command")),
        };
        let token = crypto::id();
        let result = self.transfer(rpc, upload, &token);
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
        let (path, remote_name) = job
            .command
            .transfer()
            .ok_or(Error::Invalid("remote_invalid_path"))?;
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
        let mut exchange = rpc.exchange(&job.stop)?;
        let mut sent = 0;
        let mut window = WINDOW / 2;
        let mut outstanding = 0;
        // The sender reads ahead by at most WINDOW blocks. Every second write
        // carries a cumulative ACK, so the next pair can start immediately.
        loop {
            while outstanding < window && (sent < self.size || self.size == 0) {
                if !allowed() {
                    return Err(Error::Cancelled);
                }
                let offset = sent;
                sent = (sent + files::CHUNK as u64).min(self.size);
                if upload {
                    let chunk = local.read(token, offset)?;
                    digest = chunk.digest;
                    if chunk.bytes.is_empty() {
                        break;
                    }
                    let ack = sent == self.size || (outstanding + 1) % 2 == 0;
                    exchange.send(TransferPacket {
                        meta: json!({"action":"file.write","token":token,"offset":offset,"ack":ack}),
                        data: chunk.bytes,
                    }, wire::FILE_WRITE)?;
                } else {
                    exchange.send(
                        TransferPacket::json(
                            json!({"action":"file.read","token":token,"offset":offset}),
                        ),
                        wire::COMMAND,
                    )?;
                }
                outstanding += 1;
                if sent == self.size {
                    break;
                }
            }
            if outstanding == 0 {
                break;
            } // empty upload
            let wait = std::time::Instant::now();
            let reply = exchange.receive()?;
            if !allowed() {
                return Err(Error::Cancelled);
            }
            if wait.elapsed() >= Duration::from_millis(5) {
                window = WINDOW;
            }
            let offset = self.bytes;
            let completed = if upload { outstanding.min(2) } else { 1 };
            let end = (offset + (completed * files::CHUNK) as u64).min(self.size);
            if upload {
                if reply.meta["offset"] != end {
                    return Err(Error::Invalid("remote_file_offset"));
                }
            } else {
                if reply.meta["offset"] != offset || reply.data.len() as u64 != end - offset {
                    return Err(Error::Invalid("remote_file_offset"));
                }
                if !reply.data.is_empty() && local.write(token, offset, &reply.data)? != end {
                    return Err(Error::Invalid("remote_file_offset"));
                }
                digest = reply.meta["sha256"].as_str().map(str::to_owned);
            }
            outstanding -= completed;
            self.advance(end);
            if end == self.size {
                break;
            }
        }
        drop(exchange);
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
