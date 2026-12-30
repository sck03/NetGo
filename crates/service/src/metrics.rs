use crate::views::HostResources;
use chrono::{DateTime, Utc};
use std::{
    collections::VecDeque,
    path::Path,
    sync::{
        Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

pub const MAX_AUTH_FAILURES: usize = 4096;

type HostSample = (DateTime<Utc>, HostResources);

#[derive(Default)]
pub struct Metrics {
    pub requests: AtomicU64,
    pub errors: AtomicU64,
    pub active: AtomicU64,
    peak_rss: AtomicU64,
    failures: Mutex<VecDeque<Instant>>,
    host: Mutex<Option<(Instant, HostSample)>>,
}
impl Metrics {
    pub fn failed_auth(&self) {
        if let Ok(mut failures) = self.failures.lock() {
            if failures.len() == MAX_AUTH_FAILURES {
                failures.pop_front();
            }
            failures.push_back(Instant::now());
        }
    }
    pub fn auth_failures(&self) -> usize {
        let Ok(mut failures) = self.failures.lock() else {
            return 0;
        };
        while failures
            .front()
            .is_some_and(|at| at.elapsed() > Duration::from_secs(60))
        {
            failures.pop_front();
        }
        failures.len()
    }
    pub fn sample(&self, database: &Path) -> HostSample {
        let mut cached = self.host.lock().ok();
        if let Some((at, value)) = cached.as_deref().and_then(|c| c.as_ref())
            && at.elapsed() < Duration::from_secs(5)
        {
            return value.clone();
        }
        let mut system = sysinfo::System::new().ok();
        let process = sysinfo::get_current_pid().ok().and_then(|pid| {
            let system = system.as_mut()?;
            system.refresh_processes_specifics(
                sysinfo::ProcessesToUpdate::Some(&[pid]),
                true,
                sysinfo::ProcessRefreshKind::nothing()
                    .with_memory()
                    .with_cpu(),
            );
            system.process(pid)
        });
        let rss = process.map(|p| p.memory());
        if let Some(bytes) = rss {
            self.peak_rss.fetch_max(bytes, Ordering::Relaxed);
        }
        let peak = self.peak_rss.load(Ordering::Relaxed);
        let cpu = process.map(|p| p.accumulated_cpu_time() as f64 / 1000.0);
        let disks = sysinfo::Disks::new_with_refreshed_list().ok();
        let disk = disks.as_ref().and_then(|disks| {
            disks
                .iter()
                .filter(|d| database.starts_with(d.mount_point()))
                .max_by_key(|d| d.mount_point().as_os_str().len())
        });
        let value = (
            Utc::now(),
            HostResources {
                process_cpu_seconds: cpu,
                process_max_rss_bytes: (peak != 0).then_some(peak),
                process_rss_bytes: rss,
                database_disk_available_bytes: disk.map(|d| d.available_space()),
                database_disk_total_bytes: disk.map(|d| d.total_space()),
            },
        );
        if let Some(cache) = cached.as_deref_mut() {
            *cache = Some((Instant::now(), value.clone()));
        }
        value
    }
}
