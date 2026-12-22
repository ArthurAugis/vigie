//! Real agent against a fake hub: reconnection, authentication, telemetry, actions.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::result_large_err)]

use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use tokio::net::{TcpListener, TcpStream};
use tokio_tungstenite::{
    WebSocketStream, accept_hdr_async,
    tungstenite::{
        Message,
        handshake::server::{Request, Response},
    },
};
use vigie_common::{
    config::AgentConfig,
    protocol::{AgentMessage, AllowedAction, HubCommand, ServiceKind},
};

async fn next(ws: &mut WebSocketStream<TcpStream>) -> AgentMessage {
    loop {
        if let Message::Text(text) = ws.next().await.unwrap().unwrap() {
            return serde_json::from_str(&text).unwrap();
        }
    }
}

#[tokio::test]
async fn full_session() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let config = AgentConfig::parse(&format!(
        "[agent]\nserver_name = \"test\"\nhub_url = \"ws://127.0.0.1:{port}/ws/agent\"\ntoken = \"secret\"\ncollect_interval_sec = 1"
    ))
    .unwrap();
    tokio::spawn(vigie_agent::run(config));

    let scenario = async {
        // First connection dropped: the agent must come back.
        drop(listener.accept().await.unwrap());

        let (tcp, _) = listener.accept().await.unwrap();
        let check = |request: &Request, response: Response| {
            assert_eq!(request.uri().path(), "/ws/agent");
            assert_eq!(request.headers()["authorization"], "Bearer secret");
            Ok(response)
        };
        let mut ws = accept_hdr_async(tcp, check).await.unwrap();

        assert!(
            matches!(next(&mut ws).await, AgentMessage::Register { node_id, .. } if node_id == "test")
        );
        let AgentMessage::Telemetry { system, .. } = next(&mut ws).await else {
            panic!("expected telemetry");
        };
        assert!(
            system.ram_total > 0 && !system.cpu_per_core.is_empty() && !system.disks.is_empty()
        );

        // An unreadable command must not end the session.
        ws.send(Message::text("{\"type\":\"shell\"}"))
            .await
            .unwrap();
        let command = HubCommand::ExecuteAction {
            request_id: "r1".into(),
            target_kind: ServiceKind::Docker,
            target_id: "missing-container".into(),
            action: AllowedAction::Stop,
        };
        ws.send(Message::text(serde_json::to_string(&command).unwrap()))
            .await
            .unwrap();
        loop {
            if let AgentMessage::ActionResult {
                request_id,
                success,
                message,
            } = next(&mut ws).await
            {
                assert_eq!(request_id, "r1");
                assert!(!success && message.contains("unknown"), "{message}");
                break;
            }
        }
    };
    tokio::time::timeout(Duration::from_secs(30), scenario)
        .await
        .unwrap();
}
