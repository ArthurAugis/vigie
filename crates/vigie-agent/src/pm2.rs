//! PM2 runs per user: every `~/.pm2` whose daemon answers is queried,
//! under the identity of its owner.

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs::{self, File},
    io::{self, Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};

use anyhow::{Context, Result, bail};
use serde::Deserialize;
use tokio::{
    process::Command,
    sync::{mpsc, watch},
    time::timeout,
};
use tracing::{info, warn};
use vigie_common::protocol::{AllowedAction, ErrorLog, ManagedService, ServiceKind, ServiceStatus};

use crate::client::unix_now;

/// `pm2 jlist` starts a Node process on every call: too expensive at the system collection rate.
const MIN_INTERVAL: Duration = Duration::from_secs(10);
const COMMAND_TIMEOUT: Duration = Duration::from_secs(30);
const MAX_LOG_READ: u64 = 64 * 1024;
const MAX_MESSAGES_PER_READ: usize = 50;
const MAX_MESSAGE_CHARS: usize = 2000;

/// Read position reached in each log file.
type Offsets = HashMap<PathBuf, u64>;

pub async fn run(
    services_tx: watch::Sender<Vec<ManagedService>>,
    errors_tx: mpsc::Sender<ErrorLog>,
    interval: Duration,
) -> Result<()> {
    let mut offsets = Offsets::new();
    let mut known_homes = HashSet::new();
    let mut last_state = None;
    loop {
        let mut services = Vec::new();
        let mut state = Vec::new();
        for home in tokio::task::spawn_blocking(homes).await? {
            let processes = match list(&home).await {
                Ok(processes) => processes,
                Err(e) => {
                    state.push(format!("{}: {e:#}", home.user));
                    continue;
                }
            };
            state.push(format!("{}: detected", home.user));

            // On the first pass, skip the history; afterwards, a new application
            // is read from the start so that a crash on startup is not missed.
            let skip_history = known_homes.insert(home.path.clone());
            let logs = error_logs(&processes);
            let (returned, errors) = tokio::task::spawn_blocking(move || {
                let errors = read_logs(&logs, &mut offsets, skip_history);
                (offsets, errors)
            })
            .await?;
            offsets = returned;
            for error in errors {
                // Queue full: the hub has been unreachable for a long time.
                let _ = errors_tx.try_send(error);
            }
            services.extend(aggregate(&home.user, &processes, unix_now()));
        }
        services_tx.send_replace(services);

        // Only log transitions.
        if last_state.as_ref() != Some(&state) {
            for line in &state {
                if line.ends_with("detected") {
                    info!("PM2 {line}");
                } else {
                    warn!("PM2 {line}");
                }
            }
            last_state = Some(state);
        }
        tokio::time::sleep(interval.max(MIN_INTERVAL)).await;
    }
}

struct Home {
    user: String,
    path: PathBuf,
}

fn homes() -> Vec<Home> {
    let mut paths = vec![PathBuf::from("/root/.pm2")];
    paths.extend(std::env::var_os("PM2_HOME").map(PathBuf::from));
    paths.extend(std::env::var_os("HOME").map(|home| Path::new(&home).join(".pm2")));
    if let Ok(entries) = fs::read_dir("/home") {
        paths.extend(entries.flatten().map(|entry| entry.path().join(".pm2")));
    }
    paths.sort();
    paths.dedup();
    paths
        .into_iter()
        .filter(|path| daemon_is_listening(path))
        .filter_map(|path| {
            let user = path.parent()?.file_name()?.to_string_lossy().into_owned();
            Some(Home { user, path })
        })
        .collect()
}

/// Essential: without a running daemon, the `pm2` command would start one.
#[cfg(unix)]
fn daemon_is_listening(home: &Path) -> bool {
    std::os::unix::net::UnixStream::connect(home.join("rpc.sock")).is_ok()
}

#[cfg(not(unix))]
fn daemon_is_listening(_: &Path) -> bool {
    false
}

/// When run as root, the agent takes the identity of the daemon's owner.
#[cfg(unix)]
fn run_as_owner(command: &mut Command, home: &Path) -> io::Result<()> {
    use std::os::unix::fs::MetadataExt;
    let own_uid = fs::metadata("/proc/self")?.uid();
    // Without following links: a user could point to someone else's `.pm2`
    // to have their own `pm2` executed under that person's identity.
    let link = fs::symlink_metadata(home)?;
    let owner = if link.is_dir() {
        let trusted = if link.uid() == 0 {
            home.starts_with("/root")
        } else {
            own_uid == 0 || own_uid == link.uid()
        };
        if trusted && let Some(path) = home.parent().and_then(path_with_nvm) {
            command.env("PATH", path);
        }
        link
    } else {
        fs::metadata(home)?
    };
    if own_uid == 0 && owner.uid() != 0 {
        command.uid(owner.uid()).gid(owner.gid());
    }
    Ok(())
}

/// A system service does not have the Node versions installed by nvm in its `PATH`.
#[cfg(unix)]
fn path_with_nvm(user_home: &Path) -> Option<std::ffi::OsString> {
    let versions = fs::read_dir(user_home.join(".nvm/versions/node")).ok()?;
    let mut bins: Vec<PathBuf> = versions
        .flatten()
        .map(|version| version.path().join("bin"))
        .filter(|bin| bin.join("pm2").exists())
        .collect();
    bins.sort();
    let system = std::env::var_os("PATH").unwrap_or_default();
    // A system-wide pm2 keeps priority.
    std::env::join_paths(std::env::split_paths(&system).chain(bins.into_iter().rev())).ok()
}

#[cfg(not(unix))]
fn run_as_owner(_: &mut Command, _: &Path) -> io::Result<()> {
    Ok(())
}

async fn pm2(home: &Home, args: &[String]) -> Result<String> {
    let mut command = Command::new("pm2");
    command
        .args(args)
        .env("PM2_HOME", &home.path)
        .env("PM2_DISCRETE_MODE", "true")
        .stdin(Stdio::null())
        .kill_on_drop(true);
    if let Some(parent) = home.path.parent() {
        command.env("HOME", parent);
    }
    run_as_owner(&mut command, &home.path)?;
    let output = timeout(COMMAND_TIMEOUT, command.output())
        .await
        .context("pm2: timed out")?
        .context("starting pm2 (is it in the PATH?)")?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        bail!(
            "pm2: {} {}",
            output.status,
            stderr.lines().last().unwrap_or_default()
        );
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

// `pm2_env` contains the whole environment of the application, secrets included:
// only these fields are read.
#[derive(Deserialize)]
struct Process {
    name: String,
    pm_id: u32,
    #[serde(default)]
    monit: Monit,
    pm2_env: Env,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Monit {
    memory: f64,
    cpu: f32,
}

#[derive(Deserialize)]
struct Env {
    status: String,
    #[serde(default)]
    restart_time: u64,
    /// Start date, in Unix milliseconds.
    pm_uptime: Option<i64>,
    pm_err_log_path: Option<PathBuf>,
}

async fn list(home: &Home) -> Result<Vec<Process>> {
    parse_list(&pm2(home, &["jlist".to_owned()]).await?)
}

/// PM2 may print warnings before the JSON, some of which start with `[PM2]`.
fn parse_list(output: &str) -> Result<Vec<Process>> {
    let json = output
        .lines()
        .rev()
        .find(|line| line.starts_with("[{") || line.trim() == "[]")
        .context("pm2 jlist: no JSON found")?;
    // Without the detailed cause: it may quote a value from the environment.
    serde_json::from_str(json)
        .ok()
        .context("pm2 jlist: unexpected format")
}

/// An application in cluster mode has several processes with the same name.
fn aggregate(user: &str, processes: &[Process], now: i64) -> Vec<ManagedService> {
    let mut services = BTreeMap::<&str, ManagedService>::new();
    for process in processes {
        let env = &process.pm2_env;
        let status = status(&env.status);
        let uptime = env
            .pm_uptime
            .filter(|_| status == ServiceStatus::Running)
            .and_then(|started| u64::try_from(now - started / 1000).ok());
        let service = services
            .entry(&process.name)
            .or_insert_with(|| ManagedService {
                kind: ServiceKind::Pm2,
                id: format!("{user}/{}", process.name),
                name: process.name.clone(),
                status,
                cpu: 0.0,
                ram: 0,
                ram_limit: None,
                restarts: 0,
                uptime_sec: uptime,
                oom_killed: false,
            });
        service.cpu += process.monit.cpu;
        service.ram += process.monit.memory as u64;
        // The maximum, not the sum: restarting a whole cluster counts as one.
        service.restarts = service.restarts.max(env.restart_time);
        service.status = worst(service.status, status);
        // The most recently started instance: that is the one that reveals a loop.
        service.uptime_sec = match (service.uptime_sec, uptime) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
    }
    services.into_values().collect()
}

fn status(raw: &str) -> ServiceStatus {
    match raw {
        "online" | "launching" => ServiceStatus::Running,
        "errored" | "waiting restart" => ServiceStatus::Errored,
        _ => ServiceStatus::Stopped,
    }
}

fn worst(a: ServiceStatus, b: ServiceStatus) -> ServiceStatus {
    use ServiceStatus::{Errored, Running, Stopped};
    match (a, b) {
        (Errored, _) | (_, Errored) => Errored,
        (Running, _) | (_, Running) => Running,
        (Stopped, Stopped) => Stopped,
    }
}

/// Paths provided by PM2: covers `*-error.log`, cluster mode and custom paths.
fn error_logs(processes: &[Process]) -> BTreeMap<PathBuf, String> {
    processes
        .iter()
        .filter_map(|p| Some((p.pm2_env.pm_err_log_path.clone()?, p.name.clone())))
        .collect()
}

fn read_logs(
    logs: &BTreeMap<PathBuf, String>,
    offsets: &mut Offsets,
    skip_history: bool,
) -> Vec<ErrorLog> {
    let mut errors = Vec::new();
    for (path, service_name) in logs {
        // A missing log file will be read from the start once it appears.
        let offset = offsets.entry(path.clone()).or_insert_with(|| {
            if skip_history {
                fs::metadata(path).map_or(0, |m| m.len())
            } else {
                0
            }
        });
        let Ok(text) = read_new(path, offset) else {
            continue;
        };
        let messages = group_messages(&text);
        let skipped = messages.len().saturating_sub(MAX_MESSAGES_PER_READ);
        errors.extend(messages.into_iter().skip(skipped).map(|message| ErrorLog {
            source: ServiceKind::Pm2,
            service_name: service_name.clone(),
            message: message.chars().take(MAX_MESSAGE_CHARS).collect(),
            timestamp: unix_now(),
        }));
    }
    errors
}

/// Complete lines added since `offset`, limited to the last `MAX_LOG_READ` bytes.
// ponytail: a rotation by renaming is only seen if the new file is shorter;
// follow the inode if needed (pm2-logrotate truncates in place).
fn read_new(path: &Path, offset: &mut u64) -> io::Result<String> {
    let metadata = fs::metadata(path)?;
    // Opening a named pipe would block forever.
    if !metadata.is_file() {
        return Ok(String::new());
    }
    let len = metadata.len();
    if len < *offset {
        *offset = 0;
    }
    let start = (*offset).max(len.saturating_sub(MAX_LOG_READ));
    let truncated = start > *offset;

    let mut file = File::open(path)?;
    file.seek(SeekFrom::Start(start))?;
    let mut buffer = Vec::new();
    file.take(MAX_LOG_READ).read_to_end(&mut buffer)?;

    let Some(end) = buffer.iter().rposition(|b| *b == b'\n') else {
        // Line still incomplete: read it again later, unless it exceeds the window.
        *offset = start;
        return Ok(String::new());
    };
    *offset = start + end as u64 + 1;
    let text = String::from_utf8_lossy(&buffer[..end]);
    Ok(match text.split_once('\n') {
        Some((_partial, rest)) if truncated => rest.to_owned(),
        _ => text.into_owned(),
    })
}

/// Attaches indented lines (stack trace) to the message before them.
fn group_messages(text: &str) -> Vec<String> {
    let mut messages: Vec<String> = Vec::new();
    for line in text.lines().filter(|line| !line.trim().is_empty()) {
        match messages.last_mut() {
            Some(last) if line.starts_with([' ', '\t', '}']) => {
                last.push('\n');
                last.push_str(line);
            }
            _ => messages.push(line.to_owned()),
        }
    }
    messages
}

pub async fn execute(id: &str, action: AllowedAction) -> Result<()> {
    let (user, name) = id.split_once('/').context("invalid PM2 identifier")?;
    let home = tokio::task::spawn_blocking(homes)
        .await?
        .into_iter()
        .find(|home| home.user == user)
        .context("PM2 daemon not found")?;
    let verb = match action {
        AllowedAction::Restart => "restart",
        AllowedAction::Stop => "stop",
        AllowedAction::Start => "start",
    };
    // By numeric identifiers: a name like `all` or `--x` would be interpreted by pm2.
    let mut args = vec![verb.to_owned()];
    args.extend(
        list(&home)
            .await?
            .iter()
            .filter(|p| p.name == name)
            .map(|p| p.pm_id.to_string()),
    );
    if args.len() == 1 {
        bail!("PM2 application not found: {name}");
    }
    pm2(&home, &args).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use super::*;

    const JLIST: &str = concat!(
        ">>>> In-memory PM2 is out-of-date\n[PM2] warning\n",
        r#"[{"name":"api","pm_id":0,"pid":10,"monit":{"memory":100,"cpu":1.5},"pm2_env":{"status":"online","restart_time":2,"pm_uptime":90000,"pm_err_log_path":"/l/api-error-0.log","SECRET":"x"}},"#,
        r#"{"name":"api","pm_id":1,"pid":11,"monit":{"memory":50,"cpu":2},"pm2_env":{"status":"online","restart_time":3,"pm_uptime":95000}},"#,
        r#"{"name":"bot","pm_id":2,"pid":0,"monit":{"memory":0,"cpu":0},"pm2_env":{"status":"errored","restart_time":16,"pm_uptime":95000}}]"#,
    );

    #[test]
    fn parses_and_aggregates_cluster() {
        let processes = parse_list(JLIST).unwrap();
        let services = aggregate("web", &processes, 100);
        assert_eq!(services.len(), 2);
        let (api, bot) = (&services[0], &services[1]);
        assert_eq!(
            (api.id.as_str(), api.ram, api.restarts),
            ("web/api", 150, 3)
        );
        assert_eq!((api.cpu, api.uptime_sec), (3.5, Some(5)));
        assert_eq!((bot.status, bot.uptime_sec), (ServiceStatus::Errored, None));
        assert!(parse_list("[]").unwrap().is_empty());
        assert!(parse_list("[PM2] nothing").is_err());
    }

    #[test]
    fn tails_log_incrementally() {
        let path = std::env::temp_dir().join(format!("vigie-tail-{}.log", std::process::id()));
        let append = |text: &str| {
            let mut file = File::options()
                .create(true)
                .append(true)
                .open(&path)
                .unwrap();
            file.write_all(text.as_bytes()).unwrap();
        };
        fs::write(&path, "old\n").unwrap();
        let logs = BTreeMap::from([(path.clone(), "api".to_owned())]);
        let mut offsets = Offsets::new();
        let mut read = |skip| -> Vec<String> {
            read_logs(&logs, &mut offsets, skip)
                .into_iter()
                .map(|e| e.message)
                .collect()
        };

        assert!(read(true).is_empty(), "history skipped");
        append("Error: a\n    at x\nincomp");
        assert_eq!(read(false), ["Error: a\n    at x"]);
        append("lete\n");
        assert_eq!(read(false), ["incomplete"]);
        assert!(read(false).is_empty());
        fs::write(&path, "new\n").unwrap();
        assert_eq!(read(false), ["new"], "truncated file");
        append(&"x\n".repeat(100_000));
        assert_eq!(read(false).len(), MAX_MESSAGES_PER_READ);
        assert!(read(false).is_empty());
        fs::remove_file(&path).unwrap();
    }
}
