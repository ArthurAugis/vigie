use std::{
    collections::HashSet,
    time::{Duration, Instant},
};

use anyhow::Result;
use sysinfo::{Disks, Networks, System};
use tokio::sync::watch;
use vigie_common::protocol::{DiskUsage, SystemMetrics};

struct Collector {
    system: System,
    networks: Networks,
    refreshed_at: Instant,
}

pub async fn run(tx: watch::Sender<Option<SystemMetrics>>, interval: Duration) -> Result<()> {
    let mut collector = Collector::new()?;
    loop {
        // CPU and network are measured between two readings.
        tokio::time::sleep(interval).await;
        // spawn_blocking: statvfs can block on an unresponsive network mount.
        let metrics;
        (collector, metrics) = tokio::task::spawn_blocking(move || {
            let metrics = collector.collect();
            (collector, metrics)
        })
        .await?;
        tx.send_replace(Some(metrics?));
    }
}

impl Collector {
    fn new() -> Result<Self> {
        let mut system = System::new()?;
        system.refresh_cpu_usage();
        Ok(Self {
            system,
            networks: Networks::new_with_refreshed_list()?,
            refreshed_at: Instant::now(),
        })
    }

    fn collect(&mut self) -> Result<SystemMetrics> {
        self.system.refresh_cpu_usage();
        self.system.refresh_memory();
        self.networks.refresh(true);
        let elapsed = self.refreshed_at.elapsed().as_secs_f64().max(0.001);
        self.refreshed_at = Instant::now();

        let (rx, tx) = self
            .networks
            .iter()
            .filter(|(name, _)| is_physical_interface(&name.to_string_lossy()))
            .fold((0, 0), |(rx, tx), (_, data)| {
                (rx + data.received(), tx + data.transmitted())
            });
        // Not available outside Unix.
        let load_avg = System::load_average().map_or([0.0; 3], |l| [l.one, l.five, l.fifteen]);

        Ok(SystemMetrics {
            cpu_percent: self.system.global_cpu_usage(),
            cpu_per_core: self.system.cpus().iter().map(sysinfo::Cpu::usage).collect(),
            load_avg,
            ram_used: self.system.used_memory(),
            ram_total: self.system.total_memory(),
            swap_used: self.system.used_swap(),
            swap_total: self.system.total_swap(),
            disks: disks()?,
            net_rx: (rx as f64 / elapsed) as u64,
            net_tx: (tx as f64 / elapsed) as u64,
        })
    }
}

/// Skips the loopback and container bridges, which count the host's traffic again.
fn is_physical_interface(name: &str) -> bool {
    name != "lo"
        && !["veth", "docker", "br-", "pterodactyl", "virbr"]
            .iter()
            .any(|prefix| name.starts_with(prefix))
}

fn disks() -> Result<Vec<DiskUsage>> {
    let list = Disks::new_with_refreshed_list()?;
    let mut disks: Vec<_> = list
        .iter()
        .filter(|disk| {
            let fs = disk.file_system().to_string_lossy();
            disk.total_space() > 0
                && !matches!(fs.as_ref(), "overlay" | "squashfs" | "tmpfs" | "devtmpfs")
        })
        .collect();

    // The same device appears once per bind mount: keep the shortest path.
    disks.sort_by_key(|disk| disk.mount_point().as_os_str().len());
    let mut seen = HashSet::new();
    Ok(disks
        .into_iter()
        .filter(|disk| {
            let device = disk.name().to_string_lossy().into_owned();
            !device.starts_with("/dev/") || seen.insert(device)
        })
        .map(|disk| DiskUsage {
            mount: disk.mount_point().to_string_lossy().into_owned(),
            used: disk.total_space().saturating_sub(disk.available_space()),
            total: disk.total_space(),
        })
        .collect())
}
