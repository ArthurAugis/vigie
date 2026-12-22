mod client;
mod docker;
mod pm2;
mod probe;
mod system;

use std::{future::Future, sync::Arc, time::Duration};

use anyhow::Result;
use tokio::sync::{mpsc, watch};
use tracing::error;
use vigie_common::config::AgentConfig;

/// Runs forever; only returns if the configuration is unusable.
pub async fn run(config: AgentConfig) -> Result<()> {
    let interval = Duration::from_secs(config.agent.collect_interval_sec);
    let (system_tx, system_rx) = watch::channel(None);
    let (docker_tx, docker_rx) = watch::channel(Vec::new());
    let (pm2_tx, pm2_rx) = watch::channel(Vec::new());
    let (http_tx, http_rx) = watch::channel(vec![None; config.http_checks.len()]);
    // Hub unreachable: the queue fills up, then new errors are dropped.
    let (errors_tx, errors_rx) = mpsc::channel(256);

    tokio::spawn(supervise("system", move || {
        system::run(system_tx.clone(), interval)
    }));

    let discover = config.autodiscover.clone();
    if discover.docker || discover.pterodactyl {
        tokio::spawn(supervise("docker", move || {
            docker::run(docker_tx.clone(), discover.clone(), interval)
        }));
    }

    if config.autodiscover.pm2 {
        tokio::spawn(supervise("pm2", move || {
            pm2::run(pm2_tx.clone(), errors_tx.clone(), interval)
        }));
    }

    let http_tx = Arc::new(http_tx);
    let tls = vigie_common::http::tls_config()?;
    for (index, check) in config.http_checks.iter().cloned().enumerate() {
        let (http_tx, tls) = (http_tx.clone(), tls.clone());
        tokio::spawn(supervise("probe", move || {
            probe::run(http_tx.clone(), index, check.clone(), tls.clone())
        }));
    }

    let sources = client::Sources {
        system: system_rx,
        services: [docker_rx, pm2_rx],
        http: http_rx,
        errors: errors_rx,
    };
    client::run(&config, sources).await
}

/// Isolates a collector in its own task and restarts it if it fails or panics.
async fn supervise<F>(name: &'static str, start: impl Fn() -> F)
where
    F: Future<Output = Result<()>> + Send + 'static,
{
    loop {
        match tokio::spawn(start()).await {
            Ok(Ok(())) => {}
            Ok(Err(e)) => error!("collector {name}: {e:#}"),
            Err(e) => error!("collector {name} aborted: {e}"),
        }
        tokio::time::sleep(Duration::from_secs(5)).await;
    }
}
