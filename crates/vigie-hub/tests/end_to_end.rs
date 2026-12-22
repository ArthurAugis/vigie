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
};
use tokio_tungstenite::{
    connect_async,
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

#[tokio::test]
async fn full_stack() {
    let dir = std::env::temp_dir().join(format!("vigie-e2e-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let hash = vigie_hub::hash_password(PASSWORD).unwrap();
    let (discord, mut notifications) = fake_discord().await;
    let mut config = HubConfig::parse(&format!(
        "[hub]\nagent_token = \"{TOKEN}\"\nadmin_user = \"admin\"\nadmin_password_hash = \"{hash}\"\n[alerts]\ngrace_sec = 1\nram_percent = 100\ndisk_percent = 100\ncpu_percent = 100"
    ))
    .unwrap();
    config.database = dir.join("vigie.db");
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let hub = listener.local_addr().unwrap();
    tokio::spawn(vigie_hub::serve(config, listener));

    // Without a session, the whole admin area is closed.
    let mut client = Client {
        hub,
        cookie: String::new(),
    };
    for (method, path) in [
        ("GET", "/api/admin/overview"),
        ("GET", "/api/admin/nodes/x/metrics?range=1h"),
        ("PATCH", "/api/admin/services/x"),
        ("POST", "/api/admin/services/x/action"),
        ("DELETE", "/api/admin/nodes/x"),
        ("PUT", "/api/admin/settings"),
        ("GET", "/api/admin/agent-token"),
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
        assert_eq!(client.send(method, path, "{}").await.0, 401, "{path}");
    }
    let mut bad_agent = format!("ws://{hub}/ws/agent")
        .into_client_request()
        .unwrap();
    bad_agent
        .headers_mut()
        .insert("authorization", "Bearer 0123456789abcdeX".parse().unwrap());
    assert!(matches!(connect_async(bad_agent).await, Err(Error::Http(r)) if r.status() == 401));

    // Login.
    let login =
        |user: &str, password: &str| format!(r#"{{"username":"{user}","password":"{password}"}}"#);
    assert_eq!(
        client
            .send("POST", "/api/auth/login", &login("admin", "wrong"))
            .await
            .0,
        401
    );
    assert_eq!(
        client
            .send("POST", "/api/auth/login", &login("other", PASSWORD))
            .await
            .0,
        401
    );
    let (status, headers, _) = client
        .send("POST", "/api/auth/login", &login("admin", PASSWORD))
        .await;
    assert_eq!(status, 204);
    let set_cookie = headers
        .lines()
        .find_map(|l| l.strip_prefix("set-cookie: "))
        .unwrap();
    assert!(set_cookie.contains("HttpOnly; Secure; SameSite=Strict"));
    client.cookie = set_cookie.split(';').next().unwrap().to_owned();

    // Settings changed from the panel, the webhook being a secret.
    let settings = "/api/admin/settings";
    assert_eq!(
        client.send("POST", "/api/admin/alerts/test", "").await.0,
        502
    );
    for bad in [
        r#"{"discord_webhook":"http://example.com/hook"}"#,
        r#"{"discord_webhook":"nonsense"}"#,
        r#"{"cpu_percent":0}"#,
        r#"{"grace_sec":3601}"#,
        r#"{"retention_days":0}"#,
    ] {
        assert_eq!(client.send("PUT", settings, bad).await.0, 422, "{bad}");
    }
    let hook = format!(r#"{{"discord_webhook":"http://{discord}/hook","retention_days":30}}"#);
    assert_eq!(client.send("PUT", settings, &hook).await.0, 204);
    let overview = client.get("/api/admin/overview").await;
    assert_eq!(overview["settings"]["webhook_set"], true);
    assert_eq!(overview["settings"]["retention_days"], 30);
    assert_eq!(overview["settings"]["grace_sec"], 1);
    assert!(!overview.to_string().contains("/hook"));
    assert_eq!(client.get("/api/admin/agent-token").await["token"], TOKEN);

    // Live stream, opened before the agent arrives.
    let mut request = format!("ws://{hub}/ws/admin")
        .into_client_request()
        .unwrap();
    request
        .headers_mut()
        .insert("cookie", client.cookie.parse().unwrap());
    let (mut events, _) = connect_async(request).await.unwrap();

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
    let agent = tokio::spawn(vigie_agent::run(agent));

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
            .send("GET", "/api/admin/nodes/srv/metrics?range=1y", "")
            .await
            .0,
        400
    );
    assert_eq!(
        client
            .send("GET", "/api/admin/nodes/none/metrics?range=1h", "")
            .await
            .0,
        404
    );

    // Nothing is public by default.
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
    assert_eq!(client.send("PATCH", site, update).await.0, 204);
    assert_eq!(
        client
            .send("PATCH", "/api/admin/services/none", update)
            .await
            .0,
        404
    );
    let public = client.get("/api/public/status").await;
    assert_eq!(public["services"][0]["name"], "Showcase site");
    assert_eq!(public["services"][0]["status"], "operational");
    assert!(!public.to_string().contains("srv"), "internal name exposed");

    let action = r#"{"action":"restart"}"#;
    assert_eq!(
        client
            .send("POST", &format!("{site}/action"), action)
            .await
            .0,
        400
    );
    assert_eq!(
        client
            .send("POST", &format!("{site}/action"), r#"{"action":"exec"}"#)
            .await
            .0,
        422
    );
    assert_eq!(
        client
            .send("POST", "/api/admin/services/srv:pm2:x/action", action)
            .await
            .0,
        404
    );

    // Website added from the panel: probed by the agent, then forgotten for good.
    let website = format!(r#"{{"node_id":"srv","url":"http://{hub}/api/public/status?a=1"}}"#);
    let websites = "/api/admin/websites";
    assert_eq!(client.send("POST", websites, &website).await.0, 201);
    assert_eq!(client.send("POST", websites, &website).await.0, 409);
    for (body, status) in [
        (r#"{"node_id":"none","url":"example.com"}"#, 404),
        (r#"{"node_id":"srv","url":"file:///etc/passwd"}"#, 422),
    ] {
        assert_eq!(client.send("POST", websites, body).await.0, status);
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
    assert_eq!(client.send("DELETE", &path(&id), "").await.0, 204);
    assert_eq!(client.send("DELETE", &path(&id), "").await.0, 404);
    assert_eq!(
        client.send("DELETE", &path("srv:http:dead"), "").await.0,
        404
    );
    tokio::time::sleep(Duration::from_millis(2500)).await;
    let overview = client.get("/api/admin/overview").await;
    assert!(find(&overview).is_none());
    let checks = &overview["nodes"][0]["latest"]["http_results"];
    assert_eq!(checks.as_array().unwrap().len(), 2);

    // Alert on the failing probe, then loss of the agent.
    assert_eq!(
        notifications.recv().await.unwrap(),
        "dead (srv): Unavailable"
    );
    let incidents = client.get("/api/admin/overview").await["incidents"].clone();
    assert_eq!(incidents[0]["service_id"], "srv:http:dead");
    assert_eq!(
        client.send("DELETE", "/api/admin/nodes/srv", "").await.0,
        409
    );
    assert_eq!(
        client.send("POST", "/api/admin/alerts/test", "").await.0,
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
    assert!(public["services"][0]["uptime"].as_f64().unwrap() < 1.0);

    // Deletion of the retired server.
    assert_eq!(
        client.send("DELETE", "/api/admin/nodes/srv", "").await.0,
        204
    );
    let overview = client.get("/api/admin/overview").await;
    for list in ["nodes", "services", "incidents"] {
        assert!(overview[list].as_array().unwrap().is_empty(), "{list}");
    }

    let maintenance = r#"{"message":" Update tonight "}"#;
    assert_eq!(
        client
            .send("PUT", "/api/admin/maintenance", maintenance)
            .await
            .0,
        204
    );
    assert_eq!(
        client.get("/api/public/status").await["maintenance"],
        "Update tonight"
    );
    assert_eq!(
        client
            .send("PUT", "/api/admin/maintenance", r#"{"message":""}"#)
            .await
            .0,
        204
    );
    assert!(client.get("/api/public/status").await["maintenance"].is_null());

    // Two-factor authentication.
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
            .send("POST", "/api/admin/totp/enable", r#"{"code":"abc"}"#)
            .await
            .0,
        422
    );
    assert_eq!(
        client
            .send("POST", "/api/admin/totp/enable", &code(-1))
            .await
            .0,
        204
    );
    let (status, _, body) = client
        .send("POST", "/api/auth/login", &login("admin", PASSWORD))
        .await;
    assert_eq!((status, &body["totp_required"]), (401, &true.into()));
    let with_code = |offset| {
        login("admin", PASSWORD).replace('}', &format!(r#","code":"{}"}}"#, totp(secret, offset)))
    };
    assert_eq!(
        client
            .send("POST", "/api/auth/login", &with_code(-1))
            .await
            .0,
        401,
        "replayed code"
    );
    assert_eq!(
        client
            .send("POST", "/api/auth/login", &with_code(0))
            .await
            .0,
        204
    );
    assert_eq!(
        client
            .send("POST", "/api/admin/totp/disable", &code(1))
            .await
            .0,
        204
    );
    assert_eq!(
        client
            .send("POST", "/api/auth/login", &login("admin", PASSWORD))
            .await
            .0,
        204
    );

    // Accounts: every change requires the current password.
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
        assert_eq!(client.send("POST", users, &body).await.0, status, "{body}");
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
    assert_eq!(client.send("DELETE", &own, "").await.0, 409);

    let sign_in = async |name: &str, password: &str| {
        let sent = client
            .send("POST", "/api/auth/login", &login(name, password))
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
    assert_eq!(client.send("DELETE", &bob_path, "").await.0, 204);
    closed(bob.send("GET", "/api/admin/overview", "").await);
    assert_eq!(sign_in("bob", second).await.0, 401);

    assert_eq!(client.send("POST", "/api/auth/logout", "").await.0, 204);
    assert_eq!(client.send("GET", "/api/admin/overview", "").await.0, 401);
}
