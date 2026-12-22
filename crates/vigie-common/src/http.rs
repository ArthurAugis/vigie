//! Minimal HTTP client: one request per connection.

use std::{sync::Arc, time::Duration};

use anyhow::{Context, Result, ensure};
use rustls::{ClientConfig, RootCertStore, pki_types::ServerName};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    net::TcpStream,
    time::timeout,
};
use tokio_rustls::TlsConnector;
use url::{Position, Url};

const TIMEOUT: Duration = Duration::from_secs(15);
const MAX_BODY: u64 = 8 * 1024 * 1024;

pub fn tls_config() -> Result<Arc<ClientConfig>> {
    let roots = RootCertStore {
        roots: webpki_roots::TLS_SERVER_ROOTS.to_vec(),
    };
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let config = ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()?
        .with_root_certificates(roots)
        .with_no_client_auth();
    Ok(Arc::new(config))
}

pub async fn connect(url: &Url) -> Result<TcpStream> {
    let host = host(url)?;
    let port = url.port_or_known_default().context("url without a port")?;
    TcpStream::connect((host, port)).await.context("connection")
}

pub fn host(url: &Url) -> Result<&str> {
    Ok(url
        .host_str()
        .context("url without a host")?
        .trim_matches(['[', ']']))
}

pub async fn get(stream: impl AsyncRead + AsyncWrite + Unpin, url: &Url) -> Result<u16> {
    exchange(stream, url, "GET", "", "").await
}

/// `http://` or `https://`.
pub async fn post_json(url: &Url, tls: &Arc<ClientConfig>, body: &str) -> Result<u16> {
    let send = async {
        let headers = format!(
            "Content-Type: application/json\r\nContent-Length: {}\r\n",
            body.len()
        );
        let tcp = connect(url).await?;
        if url.scheme() == "https" {
            let name = ServerName::try_from(host(url)?.to_owned())?;
            let stream = TlsConnector::from(tls.clone())
                .connect(name, tcp)
                .await
                .context("TLS")?;
            exchange(stream, url, "POST", &headers, body).await
        } else {
            exchange(tcp, url, "POST", &headers, body).await
        }
    };
    timeout(TIMEOUT, send).await.context("timed out")?
}

/// Status and body, with a bearer token. Redirects are not followed: the token stays here.
pub async fn get_body(url: &Url, tls: &Arc<ClientConfig>, token: &str) -> Result<(u16, Vec<u8>)> {
    let receive = async {
        let tcp = connect(url).await?;
        if url.scheme() == "https" {
            let name = ServerName::try_from(host(url)?.to_owned())?;
            let stream = TlsConnector::from(tls.clone())
                .connect(name, tcp)
                .await
                .context("TLS")?;
            download(stream, url, token).await
        } else {
            download(tcp, url, token).await
        }
    };
    timeout(TIMEOUT, receive).await.context("timed out")?
}

async fn download(
    mut stream: impl AsyncRead + AsyncWrite + Unpin,
    url: &Url,
    token: &str,
) -> Result<(u16, Vec<u8>)> {
    // HTTP/1.0: the server cannot answer in chunks, the body ends with the connection.
    let request = format!(
        "GET {} HTTP/1.0\r\nHost: {}\r\nUser-Agent: vigie/{}\r\nAccept: application/json\r\nAuthorization: Bearer {token}\r\nConnection: close\r\n\r\n",
        &url[Position::BeforePath..Position::AfterQuery],
        &url[Position::BeforeHost..Position::AfterPort],
        env!("CARGO_PKG_VERSION"),
    );
    stream.write_all(request.as_bytes()).await.context("send")?;
    stream.flush().await.context("send")?;
    let mut response = Vec::new();
    let read = stream.take(MAX_BODY).read_to_end(&mut response).await;
    // Many servers close without a TLS goodbye. A truncated body will not be valid JSON.
    if let Err(e) = read {
        ensure!(
            e.kind() == std::io::ErrorKind::UnexpectedEof,
            "response: {e}"
        );
    }
    let end = response
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .context("not an HTTP response")?;
    let status = status(&response)?;
    Ok((status, response.split_off(end + 4)))
}

async fn exchange(
    mut stream: impl AsyncRead + AsyncWrite + Unpin,
    url: &Url,
    method: &str,
    headers: &str,
    body: &str,
) -> Result<u16> {
    let request = format!(
        "{method} {} HTTP/1.1\r\nHost: {}\r\nUser-Agent: vigie/{}\r\nAccept: */*\r\nConnection: close\r\n{headers}\r\n{body}",
        &url[Position::BeforePath..Position::AfterQuery],
        &url[Position::BeforeHost..Position::AfterPort],
        env!("CARGO_PKG_VERSION"),
    );
    stream.write_all(request.as_bytes()).await.context("send")?;
    stream.flush().await.context("send")?;

    // "HTTP/1.1 200": the body is not downloaded.
    let mut head = [0; 12];
    stream.read_exact(&mut head).await.context("response")?;
    status(&head)
}

fn status(response: &[u8]) -> Result<u16> {
    response
        .get(..12)
        .and_then(|head| std::str::from_utf8(head).ok())
        .and_then(|head| head.strip_prefix("HTTP/1."))
        .and_then(|rest| rest.get(2..)?.parse().ok())
        .context("not an HTTP response")
}
