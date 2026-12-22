//! Names of the game servers. Docker only knows their UUID: the panel is asked for the
//! names, with the address and token that Wings already uses on this machine.

use std::{collections::HashMap, time::Duration};

use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use tokio::sync::watch;
use tracing::{info, warn};
use url::Url;
use vigie_common::http;

const WINGS_CONFIG: &str = "/etc/pterodactyl/config.yml";
const REFRESH: Duration = Duration::from_secs(300);
const PER_PAGE: usize = 20;
const MAX_PAGES: usize = 100;

/// By server UUID.
pub type Names = HashMap<String, String>;

#[derive(Deserialize)]
struct Page {
    data: Vec<Server>,
}

#[derive(Deserialize)]
struct Server {
    uuid: String,
    settings: Settings,
}

#[derive(Deserialize)]
struct Settings {
    meta: Meta,
}

#[derive(Deserialize)]
struct Meta {
    name: String,
}

/// Sends `None` until the panel has answered once.
pub async fn run(tx: watch::Sender<Option<Names>>) -> Result<()> {
    let mut available = None;
    loop {
        // Without Wings on this machine, there is nothing to ask and nothing to report.
        if let Ok(config) = std::fs::read_to_string(WINGS_CONFIG) {
            let result = fetch(&config).await;
            if available != Some(result.is_ok()) {
                available = Some(result.is_ok());
                match &result {
                    Ok(names) => info!("Pterodactyl panel: {} server names", names.len()),
                    Err(e) => warn!("Pterodactyl server names unavailable: {e:#}"),
                }
            }
            // On failure, the names already known stay valid.
            if let Ok(names) = result {
                tx.send_replace(Some(names));
            }
        }
        tokio::time::sleep(REFRESH).await;
    }
}

async fn fetch(config: &str) -> Result<Names> {
    let setting =
        |key| scalar(config, key).with_context(|| format!("no `{key}` in {WINGS_CONFIG}"));
    let token = format!("{}.{}", setting("token_id")?, setting("token")?);
    let panel = setting("remote")?.trim_end_matches('/');
    let tls = http::tls_config()?;
    let mut names = Names::new();
    for page in 1..=MAX_PAGES {
        let url = Url::parse(&format!(
            "{panel}/api/remote/servers?page={page}&per_page={PER_PAGE}"
        ))?;
        let (status, body) = http::get_body(&url, &tls, &token).await?;
        ensure!(status == 200, "status {status}");
        let page: Page = serde_json::from_slice(&body).context("unexpected response")?;
        let last = page.data.len() < PER_PAGE;
        names.extend(
            page.data
                .into_iter()
                .map(|s| (s.uuid, s.settings.meta.name)),
        );
        if last {
            break;
        }
    }
    Ok(names)
}

/// Top-level value of the YAML file written by Wings.
// ponytail: plain and quoted scalars only; a YAML parser if Wings starts nesting these keys.
fn scalar<'a>(yaml: &'a str, key: &str) -> Option<&'a str> {
    let value = yaml
        .lines()
        .find_map(|line| line.strip_prefix(key)?.strip_prefix(':'))?
        .trim()
        .trim_matches(['"', '\'']);
    (!value.is_empty()).then_some(value)
}

#[cfg(test)]
mod tests {
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::TcpListener,
    };

    use super::*;

    #[tokio::test]
    async fn names_come_from_the_panel() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let config = format!(
            "debug: false\ntoken_id: abc\ntoken: 'secret'\napi:\n  token: other\nremote: \"http://{}/\"\n",
            listener.local_addr().unwrap()
        );
        let panel = tokio::spawn(async move {
            let mut requests = Vec::new();
            for count in [PER_PAGE, 1] {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut request = [0; 1024];
                let n = stream.read(&mut request).await.unwrap();
                requests.push(String::from_utf8_lossy(&request[..n]).into_owned());
                let servers: Vec<_> = (0..count)
                    .map(|i| {
                        serde_json::json!({
                            "uuid": format!("{count}-{i}"),
                            "settings": { "meta": { "name": format!("Server {i}"), "description": "" }, "build": {} },
                            "process_configuration": {},
                        })
                    })
                    .collect();
                let body = serde_json::json!({ "data": servers, "meta": {} });
                stream
                    .write_all(format!("HTTP/1.1 200 OK\r\nX: y\r\n\r\n{body}").as_bytes())
                    .await
                    .unwrap();
            }
            requests
        });
        let names = fetch(&config).await.unwrap();
        assert_eq!(names.len(), PER_PAGE + 1);
        assert_eq!(names["1-0"], "Server 0");
        let requests = panel.await.unwrap();
        assert!(requests[1].starts_with("GET /api/remote/servers?page=2&per_page=20 HTTP/1.0\r\n"));
        assert!(requests[0].contains("\r\nAuthorization: Bearer abc.secret\r\n"));
        assert!(fetch("token: x").await.is_err());
    }
}
