//! One bounded queue across both the UI and file worker. IDs exist before dispatch.
use super::*;

#[derive(Default)]
struct Queue {
    sequence: u64,
    pending: VecDeque<Job>,
    running: BTreeMap<u64, CancellationToken>,
}

#[derive(Default)]
pub(super) struct Jobs(Mutex<Queue>);

pub(super) struct Job {
    pub id: u64,
    pub command: Value,
    pub stop: CancellationToken,
}

impl Job {
    pub fn event(&self, mut data: Value) -> Value {
        data["action"] = self.command["action"].clone();
        if self.command["path"].is_string() {
            data["path"] = self.command["path"].clone();
            data["name"] = self.command["name"].clone();
            data["transfer_id"] = self.id.into();
        }
        data
    }
}

impl Jobs {
    pub fn submit(&self, command: Value) -> Result<()> {
        let mut queue = self.0.lock().map_err(|_| Error::Cancelled)?;
        if command["action"] == "cancel" {
            if let Some(id) = command.get("transfer_id") {
                let id = id
                    .as_u64()
                    .ok_or(Error::Invalid("remote_invalid_command"))?;
                if let Some(stop) = queue.running.get(&id) {
                    stop.cancel();
                }
            } else {
                for stop in queue.running.values() {
                    stop.cancel();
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
        if matches!(command["action"].as_str(), Some("upload" | "download")) {
            queue.running.insert(id, stop.clone());
        }
        queue.pending.push_back(Job { id, command, stop });
        Ok(())
    }

    pub fn dispatch(
        &self,
        tx: &std::sync::mpsc::SyncSender<Job>,
        options: &ClientOptions,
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
            let start = job.command["path"].is_string().then(|| {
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

    #[test]
    fn cancellation_includes_queued_transfers_without_poisoning_the_next() {
        let jobs = Jobs::default();
        for _ in 0..2 {
            jobs.submit(json!({"action":"download"})).unwrap();
        }
        jobs.submit(json!({"action":"cancel","transfer_id":2}))
            .unwrap();
        {
            let queue = jobs.0.lock().unwrap();
            assert!(!queue.pending[0].stop.is_cancelled());
            assert!(queue.pending[1].stop.is_cancelled());
        }
        jobs.submit(json!({"action":"cancel"})).unwrap();
        jobs.submit(json!({"action":"upload"})).unwrap();
        let queue = jobs.0.lock().unwrap();
        assert!(queue.pending[0].stop.is_cancelled());
        assert!(!queue.pending[2].stop.is_cancelled());
    }
}
