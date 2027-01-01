//! One bounded queue across both the UI and file worker. IDs exist before dispatch.
use super::*;

#[derive(Default)]
struct Queue {
    sequence: u64,
    pending: VecDeque<Job>,
    running: BTreeMap<u64, Pending>,
}

struct Pending {
    required: u32,
    transfer: bool,
    stop: CancellationToken,
}

#[derive(Default)]
pub(super) struct Jobs(Mutex<Queue>);

pub(super) struct Job {
    pub id: u64,
    pub command: ViewerCommand,
    pub stop: CancellationToken,
}

impl Job {
    pub fn event(&self, mut data: Value) -> Value {
        data["action"] = self.command.action().into();
        if let Some((path, name)) = self.command.transfer() {
            data["path"] = json!(path);
            data["name"] = name.into();
            data["transfer_id"] = self.id.into();
        }
        data
    }
}

impl Jobs {
    pub fn submit(&self, command: ViewerCommand) -> Result<()> {
        let mut queue = self.0.lock().map_err(|_| Error::Cancelled)?;
        if let ViewerCommand::Cancel { transfer_id } = command {
            if let Some(id) = transfer_id {
                if let Some(job) = queue.running.get(&id).filter(|job| job.transfer) {
                    job.stop.cancel();
                }
            } else {
                for job in queue.running.values().filter(|job| job.transfer) {
                    job.stop.cancel();
                }
            }
            return Ok(());
        }
        if queue.pending.len() >= 8 || queue.running.len() >= 8 {
            return Err(Error::Capacity("remote_command_busy"));
        }
        queue.sequence = queue.sequence.checked_add(1).ok_or(Error::Cancelled)?;
        let id = queue.sequence;
        let stop = CancellationToken::new();
        queue.running.insert(
            id,
            Pending {
                required: command.required(),
                transfer: command.transfer().is_some(),
                stop: stop.clone(),
            },
        );
        queue.pending.push_back(Job { id, command, stop });
        Ok(())
    }

    // Also wake the worker if a reply it is waiting for can no longer be sent.
    pub fn restrict(&self, caps: u32) -> Result<()> {
        let queue = self.0.lock().map_err(|_| Error::Cancelled)?;
        for job in queue.running.values() {
            if job.required & caps != job.required {
                job.stop.cancel();
            }
        }
        Ok(())
    }

    pub fn dispatch(
        &self,
        tx: &std::sync::mpsc::SyncSender<Job>,
        options: &dyn Controller,
    ) -> Result<()> {
        loop {
            let Some(job) = self
                .0
                .lock()
                .map_err(|_| Error::Cancelled)?
                .pending
                .pop_front()
            else {
                break;
            };
            let start = job.command.transfer().map(|_| {
                let mut data = json!(transfers::TransferProgress::default());
                data["done"] = false.into();
                data["queued"] = true.into();
                job.event(data)
            });
            match tx.try_send(job) {
                Ok(()) => {
                    if let Some(event) = start {
                        options.event(&event);
                    }
                }
                Err(std::sync::mpsc::TrySendError::Full(job)) => {
                    self.0
                        .lock()
                        .map_err(|_| Error::Cancelled)?
                        .pending
                        .push_front(job);
                    break;
                }
                Err(std::sync::mpsc::TrySendError::Disconnected(_)) => {
                    return Err(Error::Cancelled);
                }
            }
        }
        Ok(())
    }

    pub fn finish(&self, id: u64) {
        if let Ok(mut queue) = self.0.lock() {
            queue.running.remove(&id);
        }
    }

    pub fn clear(&self) {
        if let Ok(mut queue) = self.0.lock() {
            queue.pending.clear();
            queue.running.clear();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ViewerCommand::*;

    fn download() -> ViewerCommand {
        Download {
            path: PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("test"),
            name: "test".into(),
        }
    }

    #[test]
    fn revocation_only_interrupts_affected_commands() {
        let jobs = Jobs::default();
        for command in [
            Upload {
                path: PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("test"),
                name: "test".into(),
            },
            download(),
            List {
                after: String::new(),
            },
            GetClipboard {},
        ] {
            jobs.submit(command).unwrap();
        }
        jobs.restrict(CAP_VIEW | CAP_DOWNLOAD).unwrap();
        let queue = jobs.0.lock().unwrap();
        let stopped: Vec<_> = queue
            .pending
            .iter()
            .map(|j| j.stop.is_cancelled())
            .collect();
        assert_eq!(stopped, [true, false, false, true]);
    }

    #[test]
    fn cancellation_includes_queued_transfers_without_poisoning_the_next() {
        let jobs = Jobs::default();
        for _ in 0..2 {
            jobs.submit(download()).unwrap();
        }
        jobs.submit(Cancel {
            transfer_id: Some(2),
        })
        .unwrap();
        {
            let queue = jobs.0.lock().unwrap();
            assert!(!queue.pending[0].stop.is_cancelled());
            assert!(queue.pending[1].stop.is_cancelled());
        }
        jobs.submit(Cancel { transfer_id: None }).unwrap();
        jobs.submit(download()).unwrap();
        let queue = jobs.0.lock().unwrap();
        assert!(queue.pending[0].stop.is_cancelled());
        assert!(!queue.pending[2].stop.is_cancelled());
    }
}
