use std::{
    io::{BufRead, IsTerminal},
    path::Path,
};

use anyhow::{Result, bail, ensure};
use vigie_common::config::{AgentConfig, HubConfig};

const USAGE: &str = "Usage:
  vigie hub   [--config /etc/vigie/hub.toml]
  vigie agent [--config /etc/vigie/agent.toml]
  vigie hash-password
  vigie disable-2fa [--config /etc/vigie/hub.toml]";

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    match args.as_slice() {
        ["hub"] => hub("/etc/vigie/hub.toml"),
        ["hub", "--config", path] => hub(path),
        ["agent"] => agent("/etc/vigie/agent.toml"),
        ["agent", "--config", path] => agent(path),
        ["hash-password"] => hash_password(),
        ["disable-2fa"] => disable_2fa("/etc/vigie/hub.toml"),
        ["disable-2fa", "--config", path] => disable_2fa(path),
        ["--version"] => {
            println!("vigie {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        _ => bail!("{USAGE}"),
    }
}

fn hub(path: &str) -> Result<()> {
    init_logs();
    let config = HubConfig::load(Path::new(path))?;
    runtime()?.block_on(vigie_hub::run(config))
}

fn agent(path: &str) -> Result<()> {
    init_logs();
    let config = AgentConfig::load(Path::new(path))?;
    runtime()?.block_on(vigie_agent::run(config))
}

fn disable_2fa(path: &str) -> Result<()> {
    let config = HubConfig::load(Path::new(path))?;
    let message = if runtime()?.block_on(vigie_hub::disable_totp(&config))? {
        "Two-factor authentication disabled."
    } else {
        "Two-factor authentication was not enabled."
    };
    println!("{message}");
    Ok(())
}

fn init_logs() {
    tracing_subscriber::fmt()
        .with_ansi(std::io::stdout().is_terminal())
        .init();
}

/// A single thread is enough and keeps the memory footprint low.
fn runtime() -> Result<tokio::runtime::Runtime> {
    Ok(tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?)
}

/// Hidden input in a terminal, otherwise the first line of standard input.
fn hash_password() -> Result<()> {
    let password = if std::io::stdin().is_terminal() {
        let password = rpassword::prompt_password("Password: ")?;
        ensure!(
            password == rpassword::prompt_password("Confirm password: ")?,
            "passwords do not match"
        );
        password
    } else {
        let mut line = String::new();
        std::io::stdin().lock().read_line(&mut line)?;
        line.trim_end_matches(['\r', '\n']).to_owned()
    };
    println!("{}", vigie_hub::hash_password(&password)?);
    Ok(())
}
