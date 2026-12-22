use std::{collections::HashMap, time::Duration};

use anyhow::{Context, Result};
use bollard::{
    Docker,
    models::{
        ContainerMemoryStats, ContainerState, ContainerStateStatusEnum, ContainerStatsResponse,
        ContainerSummary,
    },
    query_parameters::{
        InspectContainerOptions, ListContainersOptionsBuilder, RestartContainerOptions,
        StartContainerOptions, StatsOptionsBuilder, StopContainerOptions,
    },
};
use futures_util::{StreamExt, stream};
use tokio::{sync::watch, time::timeout};
use tracing::{info, warn};
use vigie_common::{
    config::Autodiscover,
    protocol::{AllowedAction, ManagedService, ServiceKind, ServiceStatus},
};

use crate::pterodactyl::Names;

const COLLECT_TIMEOUT: Duration = Duration::from_secs(30);
const PARALLEL_REQUESTS: usize = 8;

/// Cumulative CPU counters (container, host) from the previous reading, by container ID.
type CpuCounters = HashMap<String, (u64, u64)>;

pub async fn run(
    tx: watch::Sender<Vec<ManagedService>>,
    discover: Autodiscover,
    names: watch::Receiver<Option<Names>>,
    interval: Duration,
) -> Result<()> {
    let mut previous = CpuCounters::new();
    let mut available = None;
    loop {
        let result = timeout(COLLECT_TIMEOUT, collect(&discover, &previous))
            .await
            .context("timed out")
            .flatten();
        // Only log transitions: Docker may be permanently absent.
        if available != Some(result.is_ok()) {
            available = Some(result.is_ok());
            match &result {
                Ok(_) => info!("Docker detected"),
                Err(e) => warn!("Docker unavailable: {e:#}"),
            }
        }
        let services = match result {
            Ok((mut services, counters)) => {
                previous = counters;
                if let Some(names) = names.borrow().as_ref() {
                    apply_names(&mut services, names);
                }
                services
            }
            Err(_) => Vec::new(),
        };
        tx.send_replace(services);
        tokio::time::sleep(interval).await;
    }
}

/// Drops the containers unknown to the panel: Wings leaves some behind when a server is
/// deleted or transferred.
fn apply_names(services: &mut Vec<ManagedService>, names: &Names) {
    services.retain_mut(|service| {
        if service.kind != ServiceKind::Pterodactyl {
            return true;
        }
        let name = names.get(&service.id);
        if let Some(name) = name {
            service.name.clone_from(name);
        }
        name.is_some()
    });
}

async fn collect(
    discover: &Autodiscover,
    previous: &CpuCounters,
) -> Result<(Vec<ManagedService>, CpuCounters)> {
    let docker = Docker::connect_with_local_defaults()?;
    let options = ListContainersOptionsBuilder::default().all(true).build();
    let containers = docker.list_containers(Some(options)).await?;

    let requests: Vec<_> = containers
        .into_iter()
        .filter_map(|container| identify(container, discover))
        .map(|target| sample(&docker, target, previous))
        .collect();
    let samples: Vec<_> = stream::iter(requests)
        .buffer_unordered(PARALLEL_REQUESTS)
        .collect()
        .await;

    let mut services = Vec::with_capacity(samples.len());
    let mut counters = CpuCounters::new();
    for (service, counter) in samples.into_iter().flatten() {
        services.push(service);
        counters.extend(counter);
    }
    services.sort_by(|a, b| a.name.cmp(&b.name));
    Ok((services, counters))
}

struct Target {
    container_id: String,
    name: String,
    kind: ServiceKind,
}

fn identify(container: ContainerSummary, discover: &Autodiscover) -> Option<Target> {
    let container_id = container.id?;
    let name = container.names?.first()?.trim_start_matches('/').to_owned();
    let labelled = container
        .labels
        .is_some_and(|labels| labels.get("Service").is_some_and(|v| v == "Pterodactyl"));
    let (kind, enabled) = if labelled || is_uuid_v4(&name) {
        (ServiceKind::Pterodactyl, discover.pterodactyl)
    } else {
        (ServiceKind::Docker, discover.docker)
    };
    enabled.then_some(Target {
        container_id,
        name,
        kind,
    })
}

/// `None` if the container disappeared between listing and inspection.
async fn sample(
    docker: &Docker,
    target: Target,
    previous: &CpuCounters,
) -> Option<(ManagedService, Option<(String, (u64, u64))>)> {
    let details = docker
        .inspect_container(&target.container_id, None::<InspectContainerOptions>)
        .await
        .ok()?;
    let state = details.state.unwrap_or_default();
    let ram_limit = details
        .host_config
        .and_then(|host| host.memory)
        .and_then(|limit| u64::try_from(limit).ok())
        .filter(|limit| *limit > 0);

    let (mut cpu, mut ram, mut counter) = (0.0, 0, None);
    if state.running == Some(true) {
        // one_shot: without it, Docker waits one second per container to compute the CPU usage.
        let options = StatsOptionsBuilder::default()
            .stream(false)
            .one_shot(true)
            .build();
        let stats = docker
            .stats(&target.container_id, Some(options))
            .next()
            .await;
        if let Some(Ok(stats)) = stats {
            ram = stats.memory_stats.as_ref().map_or(0, used_memory);
            if let Some((current, cores)) = cpu_counters(&stats) {
                if let Some(before) = previous.get(&target.container_id) {
                    cpu = cpu_percent(*before, current, cores);
                }
                counter = Some((target.container_id, current));
            }
        }
    }

    let service = ManagedService {
        kind: target.kind,
        id: target.name.clone(),
        name: target.name,
        status: status(&state),
        cpu,
        ram,
        ram_limit,
        restarts: details
            .restart_count
            .and_then(|n| u64::try_from(n).ok())
            .unwrap_or(0),
        uptime_sec: None,
        oom_killed: state.oom_killed.unwrap_or(false),
    };
    Some((service, counter))
}

fn status(state: &ContainerState) -> ServiceStatus {
    use ContainerStateStatusEnum::{DEAD, RESTARTING, RUNNING};
    match state.status {
        Some(RUNNING) => ServiceStatus::Running,
        Some(RESTARTING | DEAD) => ServiceStatus::Errored,
        _ if state.oom_killed == Some(true) => ServiceStatus::Errored,
        // 130, 137 and 143: SIGINT, SIGKILL and SIGTERM, meaning an ordinary `docker stop`.
        _ => match state.exit_code {
            None | Some(0 | 130 | 137 | 143) => ServiceStatus::Stopped,
            Some(_) => ServiceStatus::Errored,
        },
    }
}

/// Same computation as `docker stats`: reclaimable file cache is not counted.
fn used_memory(memory: &ContainerMemoryStats) -> u64 {
    let cache = memory.stats.as_ref().and_then(|stats| {
        // cgroup v1, then v2
        stats
            .get("total_inactive_file")
            .or_else(|| stats.get("inactive_file"))
    });
    memory
        .usage
        .unwrap_or(0)
        .saturating_sub(cache.copied().unwrap_or(0))
}

fn cpu_counters(stats: &ContainerStatsResponse) -> Option<((u64, u64), u32)> {
    let cpu = stats.cpu_stats.as_ref()?;
    let container = cpu.cpu_usage.as_ref()?.total_usage?;
    Some((
        (container, cpu.system_cpu_usage?),
        cpu.online_cpus.unwrap_or(1),
    ))
}

fn cpu_percent(before: (u64, u64), after: (u64, u64), cores: u32) -> f32 {
    let container = after.0.saturating_sub(before.0) as f64;
    let host = after.1.saturating_sub(before.1) as f64;
    if host == 0.0 {
        0.0
    } else {
        (container / host * f64::from(cores) * 100.0) as f32
    }
}

fn is_uuid_v4(name: &str) -> bool {
    name.len() == 36
        && name.bytes().enumerate().all(|(i, b)| match i {
            8 | 13 | 18 | 23 => b == b'-',
            14 => b == b'4',
            19 => matches!(b, b'8' | b'9' | b'a' | b'b' | b'A' | b'B'),
            _ => b.is_ascii_hexdigit(),
        })
}

pub async fn execute(name: &str, action: AllowedAction) -> Result<()> {
    let docker = Docker::connect_with_local_defaults()?;
    match action {
        AllowedAction::Restart => {
            docker
                .restart_container(name, None::<RestartContainerOptions>)
                .await?;
        }
        AllowedAction::Stop => {
            docker
                .stop_container(name, None::<StopContainerOptions>)
                .await?;
        }
        AllowedAction::Start => {
            docker
                .start_container(name, None::<StartContainerOptions>)
                .await?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn exited(code: i64, oom: bool) -> ContainerState {
        ContainerState {
            status: Some(ContainerStateStatusEnum::EXITED),
            exit_code: Some(code),
            oom_killed: Some(oom),
            ..Default::default()
        }
    }

    #[test]
    fn exit_status() {
        assert_eq!(status(&exited(0, false)), ServiceStatus::Stopped);
        assert_eq!(status(&exited(137, false)), ServiceStatus::Stopped);
        assert_eq!(status(&exited(137, true)), ServiceStatus::Errored);
        assert_eq!(status(&exited(1, false)), ServiceStatus::Errored);
    }

    #[test]
    fn containers_unknown_to_the_panel_are_dropped() {
        let service = |kind, id: &str| ManagedService {
            kind,
            id: id.to_owned(),
            name: id.to_owned(),
            status: ServiceStatus::Errored,
            cpu: 0.0,
            ram: 0,
            ram_limit: None,
            restarts: 0,
            uptime_sec: None,
            oom_killed: false,
        };
        let mut services = vec![
            service(ServiceKind::Pterodactyl, "known"),
            service(ServiceKind::Pterodactyl, "deleted"),
            service(ServiceKind::Docker, "nginx"),
        ];
        let names = Names::from([("known".to_owned(), "Survival".to_owned())]);
        apply_names(&mut services, &names);
        let left: Vec<_> = services.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(left, ["Survival", "nginx"]);
    }

    #[test]
    fn uuid_v4() {
        assert!(is_uuid_v4("3f2b8c1e-9d4a-4e6f-8b7a-1c2d3e4f5a6b"));
        assert!(!is_uuid_v4("3f2b8c1e-9d4a-1e6f-8b7a-1c2d3e4f5a6b"));
        assert!(!is_uuid_v4("nginx"));
    }

    #[test]
    fn cpu_percentage() {
        // Half of the host time on 4 cores = 2 full cores.
        assert_eq!(cpu_percent((0, 0), (50, 100), 4), 200.0);
        // Counter reset after a restart.
        assert_eq!(cpu_percent((50, 100), (10, 200), 4), 0.0);
        assert_eq!(cpu_percent((50, 100), (60, 100), 4), 0.0);
    }
}
