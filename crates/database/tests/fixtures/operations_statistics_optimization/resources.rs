//! Linux observations are explicitly sampled RSS, process CPU ticks, and
//! dedicated PostgreSQL cgroup CPU/memory. No server RSS is guessed from client.
use serde::Serialize;
use std::{
    path::PathBuf,
    time::{Duration, Instant},
};
use tokio::{sync::oneshot, task::JoinHandle};

#[derive(Clone, Copy, Default, Serialize)]
pub struct Resources {
    /// Legacy asynchronous /proc/status accounting, kept for historical pairs.
    pub client_sampled_peak_rss_kib: u64,
    /// Page-table RSS from /proc/self/smaps_rollup, observed in the same window.
    pub client_sampled_peak_smaps_rss_kib: u64,
    pub client_process_high_water_kib: u64,
    pub client_cpu_ticks: u64,
    pub cpu_ticks_per_second: u64,
    pub postgres_sampled_peak_cgroup_bytes: Option<u64>,
    pub postgres_cgroup_cpu_us: Option<u64>,
    pub sample_interval_ms: u64,
}
pub struct Sampler {
    stop: Option<oneshot::Sender<()>>,
    join: Option<JoinHandle<Resources>>,
}
impl Drop for Sampler {
    fn drop(&mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
    }
}
impl Sampler {
    pub fn start(postgres: bool) -> Self {
        let cgroup = postgres.then(|| {
            PathBuf::from(
                std::env::var("CYDER_OPT_POSTGRES_CGROUP")
                    .expect("explicit dedicated PostgreSQL cgroup for resource sampling"),
            )
        });
        let cpu_start = cpu_ticks();
        let server_start = cgroup.as_ref().map(|p| server_cpu(p));
        let ticks_per_second = std::env::var("CYDER_OPT_CPU_TICKS_PER_SECOND")
            .ok()
            .map(|v| v.parse::<u64>().unwrap())
            .unwrap_or_else(|| {
                String::from_utf8(
                    std::process::Command::new("getconf")
                        .arg("CLK_TCK")
                        .output()
                        .unwrap()
                        .stdout,
                )
                .unwrap()
                .trim()
                .parse()
                .unwrap()
            });
        let (stop, mut receiver) = oneshot::channel();
        let join = tokio::spawn(async move {
            let mut value = Resources {
                cpu_ticks_per_second: ticks_per_second,
                sample_interval_ms: 10,
                ..Default::default()
            };
            let observe = |value: &mut Resources| {
                value.client_sampled_peak_rss_kib =
                    value.client_sampled_peak_rss_kib.max(memory("VmRSS:"));
                value.client_sampled_peak_smaps_rss_kib =
                    value.client_sampled_peak_smaps_rss_kib.max(smaps_rss());
                value.client_process_high_water_kib = memory("VmHWM:");
                if let Some(path) = &cgroup {
                    let bytes = std::fs::read_to_string(path.join("memory.current"))
                        .unwrap()
                        .trim()
                        .parse::<u64>()
                        .unwrap();
                    value.postgres_sampled_peak_cgroup_bytes = Some(
                        value
                            .postgres_sampled_peak_cgroup_bytes
                            .unwrap_or(0)
                            .max(bytes),
                    );
                }
            };
            loop {
                observe(&mut value);
                tokio::select! {
                    _ = &mut receiver => break,
                    _ = tokio::time::sleep(Duration::from_millis(10)) => {}
                }
            }
            observe(&mut value);
            value.client_cpu_ticks = cpu_ticks().checked_sub(cpu_start).unwrap();
            value.postgres_cgroup_cpu_us = cgroup
                .as_ref()
                .map(|p| server_cpu(p).checked_sub(server_start.unwrap()).unwrap());
            value
        });
        Self {
            stop: Some(stop),
            join: Some(join),
        }
    }
    pub async fn finish(mut self) -> Resources {
        let _ = self.stop.take().unwrap().send(());
        self.join.take().unwrap().await.unwrap()
    }
}
fn memory(field: &str) -> u64 {
    std::fs::read_to_string("/proc/self/status")
        .unwrap()
        .lines()
        .find_map(|line| line.strip_prefix(field))
        .unwrap()
        .split_whitespace()
        .next()
        .unwrap()
        .parse()
        .unwrap()
}
fn smaps_rss() -> u64 {
    std::fs::read_to_string("/proc/self/smaps_rollup")
        .unwrap()
        .lines()
        .find_map(|line| line.strip_prefix("Rss:"))
        .unwrap()
        .split_whitespace()
        .next()
        .unwrap()
        .parse()
        .unwrap()
}
fn cpu_ticks() -> u64 {
    let stat = std::fs::read_to_string("/proc/self/stat").unwrap();
    let (_, rest) = stat.rsplit_once(") ").unwrap();
    let fields = rest.split_whitespace().collect::<Vec<_>>();
    fields[11].parse::<u64>().unwrap() + fields[12].parse::<u64>().unwrap()
}
fn server_cpu(path: &std::path::Path) -> u64 {
    std::fs::read_to_string(path.join("cpu.stat"))
        .unwrap()
        .lines()
        .find_map(|line| line.strip_prefix("usage_usec "))
        .unwrap()
        .parse()
        .unwrap()
}
pub fn micros(at: Instant) -> u64 {
    at.elapsed().as_micros().try_into().unwrap()
}
