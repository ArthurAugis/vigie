//! Real hub and agent connected on the local machine.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::{net::SocketAddr, time::Duration};

use aws_lc_rs::hmac;
use futures_util::StreamExt;
use serde_json::Value;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    sync::mpsc,
    task::JoinHandle,
};
use tokio_tungstenite::{
    MaybeTlsStream, WebSocketStream, connect_async,
    tungstenite::{Error, client::IntoClientRequest},
};
use vigie_common::config::{AgentConfig, HubConfig};

const PASSWORD: &str = "password for testing";
const TOKEN: &str = "0123456789abcdef";

struct Client {
    hub: SocketAddr,
    cookie: String,
}

impl Client {
    /// (status, headers, JSON body or `null`)
    async fn send(&self, method: &str, path: &str, body: &str) -> (u16, String, Value) {
        let mut stream = TcpStream::connect(self.hub).await.unwrap();
        let request = format!(
            "{method} {path} HTTP/1.1\r\nHost: hub\r\nConnection: close\r\nCookie: {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
            self.cookie,
            body.len()
        );
        stream.write_all(request.as_bytes()).await.unwrap();
        let mut response = String::new();
        stream.read_to_string(&mut response).await.unwrap();
        let (head, body) = response.split_once("\r\n\r\n").unwrap();
        (
            head[9..12].parse().unwrap(),
            head.to_owned(),
            serde_json::from_str(body).unwrap_or_default(),
        )
    }

    async fn status(&self, method: &str, path: &str, body: &str) -> u16 {
        self.send(method, path, body).await.0
    }

    async fn get(&self, path: &str) -> Value {
        let (status, _, body) = self.send("GET", path, "").await;
        assert_eq!(status, 200, "{path}");
        body
    }

    async fn overview_until(&self, ready: impl Fn(&Value) -> bool) -> Value {
        for _ in 0..100 {
            let overview = self.get("/api/admin/overview").await;
            if ready(&overview) {
                return overview;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!("expected state never reached");
    }
}

/// Fake Discord webhook: returns the title of each message received.
async fn fake_discord() -> (SocketAddr, mpsc::UnboundedReceiver<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let (tx, rx) = mpsc::unbounded_channel();
    tokio::spawn(async move {
        loop {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut request = Vec::new();
            let body = loop {
                let mut chunk = [0; 4096];
                let n = stream.read(&mut chunk).await.unwrap();
                request.extend_from_slice(&chunk[..n]);
                let text = String::from_utf8_lossy(&request);
                if let Some((_, body)) = text.split_once("\r\n\r\n")
                    && let Ok(json) = serde_json::from_str::<Value>(body)
                {
                    break json;
                }
            };
            stream
                .write_all(b"HTTP/1.1 204 No Content\r\n\r\n")
                .await
                .unwrap();
            let _ = tx.send(body["embeds"][0]["title"].as_str().unwrap().to_owned());
        }
    });
    (address, rx)
}

/// What the authenticator app on the phone would do.
fn totp(secret: &str, offset: i64) -> String {
    let bits: String = secret
        .bytes()
        .map(|c| {
            if c.is_ascii_uppercase() {
                c - b'A'
            } else {
                c - b'2' + 26
            }
        })
        .map(|v| format!("{v:05b}"))
        .collect();
    let key: Vec<u8> = (0..bits.len() / 8)
        .map(|i| u8::from_str_radix(&bits[i * 8..i * 8 + 8], 2).unwrap())
        .collect();
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    let key = hmac::Key::new(hmac::HMAC_SHA1_FOR_LEGACY_USE_ONLY, &key);
    let tag = hmac::sign(&key, &(now / 30 + offset).to_be_bytes());
    let tag = tag.as_ref();
    let start = usize::from(tag[19] & 15);
    let value = u32::from_be_bytes(tag[start..start + 4].try_into().unwrap()) & 0x7fff_ffff;
    format!("{:06}", value % 1_000_000)
}

fn login_body(user: &str, password: &str) -> String {
    format!(r#"{{"username":"{user}","password":"{password}"}}"#)
}

#[tokio::test]
async fn full_stack() {
    let (discord, mut notifications) = fake_discord().await;
    let hub = start_hub().await;
    let mut client = Client {
        hub,
        cookie: String::new(),
    };
    admin_area_is_closed(&client).await;
    log_in(&mut client).await;
    settings(&client, discord).await;

    // Live stream, opened before the agent arrives.
    let events = open_events(&client).await;
    let agent = start_agent(hub);
    agent_reports(&client, events).await;
    public_page(&client).await;
    websites(&client).await;
    private_websites(&client).await;
    alerts(&client, &mut notifications, agent).await;
    maintenance(&client).await;
    two_factor(&client).await;
    accounts(&client).await;

    assert_eq!(client.status("POST", "/api/auth/logout", "").await, 204);
    assert_eq!(client.status("GET", "/api/admin/overview", "").await, 401);
}

async fn start_hub() -> SocketAddr {
    let dir = std::env::temp_dir().join(format!("vigie-e2e-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let hash = vigie_hub::hash_password(PASSWORD).unwrap();
    let mut config = HubConfig::parse(&format!(
        "[hub]\nagent_token = \"{TOKEN}\"\nadmin_user = \"admin\"\nadmin_password_hash = \"{hash}\"\n[alerts]\ngrace_sec = 1\nram_percent = 100\ndisk_percent = 100\ncpu_percent = 100"
    ))
    .unwrap();
    config.database = dir.join("vigie.db");
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(vigie_hub::serve(config, listener));
    address
}

/// Without a session, the whole admin area is closed.
async fn admin_area_is_closed(client: &Client) {
    for (method, path) in [
        ("GET", "/api/admin/overview"),
        ("GET", "/api/admin/nodes/x/metrics?range=1h"),
        ("PATCH", "/api/admin/services/x"),
        ("POST", "/api/admin/services/x/action"),
        ("DELETE", "/api/admin/nodes/x"),
        ("PUT", "/api/admin/settings"),
        ("GET", "/api/admin/agent-token"),
        ("GET", "/api/admin/status"),
        ("GET", "/api/admin/layouts/personal"),
        ("PUT", "/api/admin/layouts/public"),
        ("POST", "/api/admin/websites"),
        ("DELETE", "/api/admin/websites/x"),
        ("POST", "/api/admin/users"),
        ("DELETE", "/api/admin/users/1"),
        ("PUT", "/api/admin/account"),
        ("PUT", "/api/admin/maintenance"),
        ("POST", "/api/admin/alerts/test"),
        ("POST", "/api/admin/totp/setup"),
        ("POST", "/api/admin/totp/enable"),
        ("POST", "/api/admin/totp/disable"),
        ("GET", "/ws/admin"),
    ] {
        assert_eq!(client.status(method, path, "{}").await, 401, "{path}");
    }
    let mut bad_agent = format!("ws://{}/ws/agent", client.hub)
        .into_client_request()
        .unwrap();
    bad_agent
        .headers_mut()
        .insert("authorization", "Bearer 0123456789abcdeX".parse().unwrap());
    assert!(matches!(connect_async(bad_agent).await, Err(Error::Http(r)) if r.status() == 401));
}

async fn log_in(client: &mut Client) {
    assert_eq!(
        client
            .status("POST", "/api/auth/login", &login_body("admin", "wrong"))
            .await,
        401
    );
    assert_eq!(
        client
            .status("POST", "/api/auth/login", &login_body("other", PASSWORD))
            .await,
        401
    );
    let (status, headers, _) = client
        .send("POST", "/api/auth/login", &login_body("admin", PASSWORD))
        .await;
    assert_eq!(status, 204);
    let set_cookie = headers
        .lines()
        .find_map(|l| l.strip_prefix("set-cookie: "))
        .unwrap();
    assert!(set_cookie.contains("HttpOnly; Secure; SameSite=Strict"));
    client.cookie = set_cookie.split(';').next().unwrap().to_owned();
}

/// Settings changed from the panel, the webhook being a secret.
async fn settings(client: &Client, discord: SocketAddr) {
    let settings = "/api/admin/settings";
    assert_eq!(
        client.status("POST", "/api/admin/alerts/test", "").await,
        502
    );
    for bad in [
        r#"{"discord_webhook":"http://example.com/hook"}"#,
        r#"{"discord_webhook":"nonsense"}"#,
        r#"{"cpu_percent":0}"#,
        r#"{"grace_sec":3601}"#,
        r#"{"retention_days":0}"#,
    ] {
        assert_eq!(client.status("PUT", settings, bad).await, 422, "{bad}");
    }
    let hook = format!(r#"{{"discord_webhook":"http://{discord}/hook","retention_days":30}}"#);
    assert_eq!(client.status("PUT", settings, &hook).await, 204);
    let overview = client.get("/api/admin/overview").await;
    assert_eq!(overview["settings"]["webhook_set"], true);
    assert_eq!(overview["settings"]["retention_days"], 30);
    assert_eq!(overview["settings"]["grace_sec"], 1);
    assert!(!overview.to_string().contains("/hook"));
    assert_eq!(client.get("/api/admin/agent-token").await["token"], TOKEN);
}

type Events = WebSocketStream<MaybeTlsStream<TcpStream>>;

async fn open_events(client: &Client) -> Events {
    let mut request = format!("ws://{}/ws/admin", client.hub)
        .into_client_request()
        .unwrap();
    request
        .headers_mut()
        .insert("cookie", client.cookie.parse().unwrap());
    connect_async(request).await.unwrap().0
}

fn start_agent(hub: SocketAddr) -> JoinHandle<anyhow::Result<()>> {
    let agent = AgentConfig::parse(&format!(
        r#"
[agent]
server_name = "srv"
hub_url = "ws://{hub}/ws/agent"
token = "{TOKEN}"
collect_interval_sec = 1
[autodiscover]
docker = false
pm2 = false
pterodactyl = false
[[http_checks]]
name = "Site a/b"
url = "http://{hub}/api/public/status"
[[http_checks]]
name = "dead"
url = "tcp://127.0.0.1:1"
"#
    ))
    .unwrap();
    tokio::spawn(vigie_agent::run(agent))
}

async fn agent_reports(client: &Client, mut events: Events) {
    let overview = client
        .overview_until(|o| {
            o["services"].as_array().unwrap().len() == 2 && o["nodes"][0]["status"] == "degraded"
        })
        .await;
    assert!(
        overview["nodes"][0]["latest"]["system"]["ram_total"]
            .as_u64()
            .unwrap()
            > 0
    );
    assert_eq!(overview["services"][0]["id"], "srv:http:Site a/b");
    assert_eq!(overview["services"][0]["status"], "running");
    assert_eq!(overview["services"][1]["status"], "errored");

    let mut seen = Vec::new();
    while !seen.contains(&"telemetry".to_owned()) {
        let event: Value =
            serde_json::from_str(events.next().await.unwrap().unwrap().to_text().unwrap()).unwrap();
        assert_eq!(event["node_id"], "srv");
        seen.push(event["type"].as_str().unwrap().to_owned());
    }
    assert_eq!(seen[0], "node_status");

    let points = client.get("/api/admin/nodes/srv/metrics?range=1h").await;
    assert!(points[0]["ram_total_bytes"].as_u64().unwrap() > 0);
    assert_eq!(
        client
            .status("GET", "/api/admin/nodes/srv/metrics?range=1y", "")
            .await,
        400
    );
    assert_eq!(
        client
            .status("GET", "/api/admin/nodes/none/metrics?range=1h", "")
            .await,
        404
    );
}

/// Nothing is public by default.
async fn public_page(client: &Client) {
    let public = client.get("/api/public/status").await;
    assert_eq!(
        (
            &public["status"],
            public["services"].as_array().unwrap().len()
        ),
        (&"operational".into(), 0)
    );
    let site = "/api/admin/services/srv%3Ahttp%3ASite%20a%2Fb";
    let update = r#"{"is_public":true,"public_label":"Showcase site"}"#;
    assert_eq!(client.status("PATCH", site, update).await, 204);
    assert_eq!(
        client
            .status("PATCH", "/api/admin/services/none", update)
            .await,
        404
    );
    let public = client.get("/api/public/status").await;
    assert_eq!(public["services"][0]["name"], "Showcase site");
    assert_eq!(public["services"][0]["status"], "operational");
    assert!(!public.to_string().contains("srv"), "internal name exposed");

    let action = r#"{"action":"restart"}"#;
    assert_eq!(
        client
            .status("POST", &format!("{site}/action"), action)
            .await,
        400
    );
    assert_eq!(
        client
            .status("POST", &format!("{site}/action"), r#"{"action":"exec"}"#)
            .await,
        422
    );
    assert_eq!(
        client
            .status("POST", "/api/admin/services/srv:pm2:x/action", action)
            .await,
        404
    );
}

/// Website added from the panel: probed by the agent, then forgotten for good.
async fn websites(client: &Client) {
    let hub = client.hub;
    let website = format!(r#"{{"node_id":"srv","url":"http://{hub}/api/public/status?a=1"}}"#);
    let websites = "/api/admin/websites";
    assert_eq!(client.status("POST", websites, &website).await, 201);
    assert_eq!(client.status("POST", websites, &website).await, 409);
    for (body, status) in [
        (r#"{"node_id":"none","url":"example.com"}"#, 404),
        (r#"{"node_id":"srv","url":"file:///etc/passwd"}"#, 422),
    ] {
        assert_eq!(client.status("POST", websites, body).await, status);
    }
    let id = format!("srv:http:{hub}/api/public/status");
    let find = |o: &Value| {
        let services = o["services"].as_array().unwrap();
        services.iter().find(|s| s["id"] == id.as_str()).cloned()
    };
    let overview = client
        .overview_until(|o| find(o).is_some_and(|s| s["status"] == "running"))
        .await;
    assert_eq!(find(&overview).unwrap()["is_removable"], true);
    assert_eq!(overview["services"][1]["is_removable"], false);
    let path = |id: &str| format!("{websites}/{}", id.replace(':', "%3A").replace('/', "%2F"));
    assert_eq!(client.status("DELETE", &path(&id), "").await, 204);
    assert_eq!(client.status("DELETE", &path(&id), "").await, 404);
    assert_eq!(
        client.status("DELETE", &path("srv:http:dead"), "").await,
        404
    );
    tokio::time::sleep(Duration::from_millis(2500)).await;
    let overview = client.get("/api/admin/overview").await;
    assert!(find(&overview).is_none());
    let checks = &overview["nodes"][0]["latest"]["http_results"];
    assert_eq!(checks.as_array().unwrap().len(), 2);
}

/// Each page has its own categories, order and period.
async fn layouts(client: &Client, carol: &Client) {
    let path = "/api/admin/layouts/personal";
    let layout = r#"{"days":90,"groups":[{"name":"","services":[]},
        {"name":" Mine ","services":["srv:http:127.0.0.1:2","srv:http:dead"]}]}"#;
    assert_eq!(carol.status("PUT", path, layout).await, 204);
    let page = carol.get("/api/admin/status").await;
    assert_eq!(page["days"], 90);
    assert_eq!(page["services"][0]["category"], "");
    assert_eq!(page["services"][1]["category"], "Mine");
    assert_eq!(page["services"][1]["name"], "127.0.0.1:2");
    assert_eq!(page["services"][1]["outages"][0]["title"], "Unavailable");
    assert_eq!(carol.get("/api/admin/status?days=7").await["days"], 7);
    assert_eq!(carol.get("/api/admin/status?days=9999").await["days"], 365);

    // The others neither see it nor can place its services on the public page.
    assert_eq!(client.get(path).await["days"], 30);
    let public = "/api/admin/layouts/public";
    assert_eq!(carol.status("PUT", public, layout).await, 204);
    assert!(!client.get(public).await.to_string().contains("127.0.0.1"));
    assert_eq!(client.get("/api/public/status").await["days"], 90);
    for invalid in [
        r#"{"days":0,"groups":[]}"#.to_owned(),
        r#"{"days":366,"groups":[]}"#.to_owned(),
        format!(
            r#"{{"days":7,"groups":[{{"name":"{}","services":[]}}]}}"#,
            "a".repeat(81)
        ),
    ] {
        assert_eq!(client.status("PUT", public, &invalid).await, 422);
    }
}

/// A private website does not exist for the others, and disappears with its owner.
async fn private_websites(client: &Client) {
    let hub = client.hub;
    let body = format!(
        r#"{{"username":"carol","password":"carol's long password","current_password":"{PASSWORD}"}}"#
    );
    assert_eq!(client.status("POST", "/api/admin/users", &body).await, 201);
    let mut carol = Client {
        hub,
        cookie: String::new(),
    };
    let login = login_body("carol", "carol's long password");
    let (_, headers, _) = carol.send("POST", "/api/auth/login", &login).await;
    let cookie = headers.lines().find_map(|l| l.strip_prefix("set-cookie: "));
    cookie
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .clone_into(&mut carol.cookie);

    // The second one always fails: neither the server nor Discord may show it.
    let mut events = open_events(client).await;
    let mut own_events = open_events(&carol).await;
    let website =
        format!(r#"{{"node_id":"srv","url":"http://{hub}/api/public/status","is_private":true}}"#);
    let secret = r#"{"node_id":"srv","url":"tcp://127.0.0.1:2","is_private":true}"#;
    let websites = "/api/admin/websites";
    for body in [website.as_str(), secret] {
        assert_eq!(carol.status("POST", websites, body).await, 201);
        assert_eq!(carol.status("POST", websites, body).await, 409);
    }
    let seen = |o: &Value| o["services"].as_array().unwrap().len();
    let overview = carol
        .overview_until(|o| seen(o) == 4 && o["incidents"].to_string().contains("127.0.0.1:2"))
        .await;
    assert!(
        overview["services"]
            .to_string()
            .contains(r#""is_private":true"#)
    );
    let page = carol.get("/api/admin/status").await;
    assert_eq!(page["status"], "degraded");
    assert_eq!(page["services"].as_array().unwrap().len(), 2);

    let overview = client.get("/api/admin/overview").await;
    assert_eq!(seen(&overview), 2);
    assert!(!overview.to_string().contains("127.0.0.1:2"));
    let page = client.get("/api/admin/status").await;
    assert!(page["services"].as_array().unwrap().is_empty());
    layouts(client, &carol).await;
    let mut readings = 0;
    while readings < 3 {
        let event = events.next().await.unwrap().unwrap().into_text().unwrap();
        assert!(!event.contains("127.0.0.1:2"), "{event}");
        readings += usize::from(event.contains(r#""type":"telemetry""#));
    }
    loop {
        let event = own_events
            .next()
            .await
            .unwrap()
            .unwrap()
            .into_text()
            .unwrap();
        if event.contains("tcp://127.0.0.1:2") {
            break;
        }
    }

    let hidden = "/api/admin/services/srv%3Ahttp%3A127.0.0.1%3A2";
    let removal = "/api/admin/websites/srv%3Ahttp%3A127.0.0.1%3A2";
    let action = r#"{"action":"restart"}"#;
    for (method, path, body) in [
        ("PATCH", hidden, r#"{"is_followed":true}"#),
        ("PATCH", hidden, r#"{"is_private":false}"#),
        ("POST", &format!("{hidden}/action"), action),
        ("DELETE", removal, ""),
    ] {
        assert_eq!(client.status(method, path, body).await, 404, "{path}");
    }
    let public = r#"{"is_public":true}"#;
    assert_eq!(carol.status("PATCH", hidden, public).await, 422);
    let declared = "/api/admin/services/srv%3Ahttp%3Adead";
    let private = r#"{"is_private":true}"#;
    assert_eq!(carol.status("PATCH", declared, private).await, 422);

    // The same address is not refused: that would reveal it.
    let same = r#"{"node_id":"srv","url":"tcp://127.0.0.1:2"}"#;
    assert_eq!(client.status("POST", websites, same).await, 201);
    let copy = "srv%3Ahttp%3A127.0.0.1%3A2%20(2)";
    let path = format!("{websites}/{copy}");
    assert_eq!(client.status("DELETE", &path, "").await, 204);

    // Shared, then private again.
    let shared = r#"{"is_private":false}"#;
    assert_eq!(carol.status("PATCH", hidden, shared).await, 204);
    assert_eq!(seen(&client.get("/api/admin/overview").await), 3);
    assert_eq!(carol.status("PATCH", hidden, private).await, 204);
    assert_eq!(seen(&client.get("/api/admin/overview").await), 2);

    let users = client.get("/api/admin/overview").await["users"].clone();
    let users = users.as_array().unwrap();
    let id = &users.iter().find(|u| u["username"] == "carol").unwrap()["id"];
    let path = format!("/api/admin/users/{id}");
    assert_eq!(client.status("DELETE", &path, "").await, 204);
    // Free again: nothing is left of the website.
    assert_eq!(client.status("POST", websites, secret).await, 201);
    assert_eq!(client.status("DELETE", removal, "").await, 204);
}

/// Alert on the failing probe, loss of the agent, then deletion of the retired server.
async fn alerts(
    client: &Client,
    notifications: &mut mpsc::UnboundedReceiver<String>,
    agent: JoinHandle<anyhow::Result<()>>,
) {
    assert_eq!(
        notifications.recv().await.unwrap(),
        "dead (srv): Unavailable"
    );
    let incidents = client.get("/api/admin/overview").await["incidents"].clone();
    assert_eq!(incidents[0]["service_id"], "srv:http:dead");
    assert_eq!(
        client.status("DELETE", "/api/admin/nodes/srv", "").await,
        409
    );
    assert_eq!(
        client.status("POST", "/api/admin/alerts/test", "").await,
        204
    );
    assert_eq!(notifications.recv().await.unwrap(), "Vigie: test message");

    agent.abort();
    client
        .overview_until(|o| o["nodes"][0]["status"] == "offline")
        .await;
    assert_eq!(client.get("/api/public/status").await["status"], "offline");
    assert_eq!(
        notifications.recv().await.unwrap(),
        "srv: Server unreachable"
    );
    let public = client.get("/api/public/status").await;
    let outage = &public["services"][0]["outages"][0];
    assert!(outage["title"].is_null() && outage["resolved_at"].is_null());
    assert!(outage["started_at"].is_i64());

    // Deletion of the retired server.
    assert_eq!(
        client.status("DELETE", "/api/admin/nodes/srv", "").await,
        204
    );
    let overview = client.get("/api/admin/overview").await;
    for list in ["nodes", "services", "incidents"] {
        assert!(overview[list].as_array().unwrap().is_empty(), "{list}");
    }
}

async fn maintenance(client: &Client) {
    let maintenance = r#"{"message":" Update tonight "}"#;
    assert_eq!(
        client
            .status("PUT", "/api/admin/maintenance", maintenance)
            .await,
        204
    );
    assert_eq!(
        client.get("/api/public/status").await["maintenance"],
        "Update tonight"
    );
    assert_eq!(
        client
            .status("PUT", "/api/admin/maintenance", r#"{"message":""}"#)
            .await,
        204
    );
    assert!(client.get("/api/public/status").await["maintenance"].is_null());
}

async fn two_factor(client: &Client) {
    // Away from a period change, so that the offsets stay exact.
    let elapsed = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs()
        % 30;
    if elapsed > 22 {
        tokio::time::sleep(Duration::from_secs(31 - elapsed)).await;
    }
    let (_, _, setup) = client.send("POST", "/api/admin/totp/setup", "").await;
    let secret = setup["secret"].as_str().unwrap();
    let code = |offset| format!(r#"{{"code":"{}"}}"#, totp(secret, offset));
    assert_eq!(
        client
            .status("POST", "/api/admin/totp/enable", r#"{"code":"abc"}"#)
            .await,
        422
    );
    assert_eq!(
        client
            .status("POST", "/api/admin/totp/enable", &code(-1))
            .await,
        204
    );
    let (status, _, body) = client
        .send("POST", "/api/auth/login", &login_body("admin", PASSWORD))
        .await;
    assert_eq!((status, &body["totp_required"]), (401, &true.into()));
    let with_code = |offset| {
        login_body("admin", PASSWORD)
            .replace('}', &format!(r#","code":"{}"}}"#, totp(secret, offset)))
    };
    assert_eq!(
        client
            .status("POST", "/api/auth/login", &with_code(-1))
            .await,
        401,
        "replayed code"
    );
    assert_eq!(
        client
            .status("POST", "/api/auth/login", &with_code(0))
            .await,
        204
    );
    assert_eq!(
        client
            .status("POST", "/api/admin/totp/disable", &code(1))
            .await,
        204
    );
    assert_eq!(
        client
            .status("POST", "/api/auth/login", &login_body("admin", PASSWORD))
            .await,
        204
    );
}

/// Every change requires the current password.
async fn accounts(client: &Client) {
    let hub = client.hub;
    let users = "/api/admin/users";
    let new_user = |name: &str, password: &str, current: &str| {
        format!(r#"{{"username":"{name}","password":"{password}","current_password":"{current}"}}"#)
    };
    let second = "another long password";
    for (body, status) in [
        (new_user("bob", second, "wrong"), 403),
        (new_user("bob", "short", PASSWORD), 422),
        (new_user("  ", second, PASSWORD), 422),
        (new_user("ADMIN", second, PASSWORD), 409),
        (new_user("bob", second, PASSWORD), 201),
    ] {
        assert_eq!(client.status("POST", users, &body).await, status, "{body}");
    }
    let account = |name: &str, new: &str, current: &str| {
        format!(r#"{{"username":"{name}","new_password":{new},"current_password":"{current}"}}"#)
    };
    for (body, status) in [
        (account("arthur", "null", "wrong"), 403),
        (account("bob", "null", PASSWORD), 409),
        (account("arthur", "null", PASSWORD), 204),
    ] {
        let sent = client.send("PUT", "/api/admin/account", &body).await;
        assert_eq!(sent.0, status, "{body}");
    }
    let overview = client.get("/api/admin/overview").await;
    assert_eq!(overview["users"][0]["username"], "arthur");
    assert_eq!(overview["users"][0]["id"], overview["user_id"]);
    assert!(!overview["users"].to_string().contains("argon2"));
    let own = format!("{users}/{}", overview["user_id"]);
    assert_eq!(client.status("DELETE", &own, "").await, 409);

    let sign_in = async |name: &str, password: &str| {
        let sent = client
            .send("POST", "/api/auth/login", &login_body(name, password))
            .await;
        let cookie = sent.1.lines().find_map(|l| l.strip_prefix("set-cookie: "));
        let cookie = cookie.map(|c| c.split(';').next().unwrap().to_owned());
        (sent.0, cookie.unwrap_or_default())
    };
    assert_eq!(sign_in("admin", PASSWORD).await.0, 401);
    let elsewhere = Client {
        hub,
        cookie: sign_in("arthur", PASSWORD).await.1,
    };
    let bob = Client {
        hub,
        cookie: sign_in("Bob", second).await.1,
    };
    elsewhere.get("/api/admin/overview").await;
    bob.get("/api/admin/overview").await;
    // A new password closes the other sessions of the account, a deletion closes them all.
    let body = account("arthur", r#""yet another password""#, PASSWORD);
    let changed = client.send("PUT", "/api/admin/account", &body).await;
    assert_eq!(changed.0, 204);
    let closed = |c: (u16, String, Value)| assert_eq!(c.0, 401);
    closed(elsewhere.send("GET", "/api/admin/overview", "").await);
    let bob_path = format!("{users}/{}", overview["users"][1]["id"]);
    bob.get("/api/admin/overview").await;
    assert_eq!(client.status("DELETE", &bob_path, "").await, 204);
    closed(bob.send("GET", "/api/admin/overview", "").await);
    assert_eq!(sign_in("bob", second).await.0, 401);
}
