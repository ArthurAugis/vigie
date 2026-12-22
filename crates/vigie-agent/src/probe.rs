//! HTTP, HTTPS and TCP probes.

use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, bail};
use rustls::{CertificateError, ClientConfig, pki_types::ServerName};
use tokio::{
    sync::watch,
    task::JoinSet,
    time::{MissedTickBehavior, timeout},
};
use tokio_rustls::TlsConnector;
use url::Url;
use vigie_common::{config::HttpCheck, http, protocol::HttpResult};

use crate::client::unix_now;

const PROBE_TIMEOUT: Duration = Duration::from_secs(10);
const SECONDS_PER_DAY: i64 = 86_400;

/// A set of probes. Dropping it stops them.
pub struct Probes {
    pub results: watch::Receiver<Vec<Option<HttpResult>>>,
    _tasks: JoinSet<()>,
}

pub fn start(checks: Vec<HttpCheck>, tls: &Arc<ClientConfig>, managed: bool) -> Probes {
    let (tx, results) = watch::channel(vec![None; checks.len()]);
    let tx = Arc::new(tx);
    let mut tasks = JoinSet::new();
    for (index, check) in checks.into_iter().enumerate() {
        let (tx, tls) = (tx.clone(), tls.clone());
        tasks.spawn(crate::supervise("probe", move || {
            run(tx.clone(), index, check.clone(), tls.clone(), managed)
        }));
    }
    Probes {
        results,
        _tasks: tasks,
    }
}

async fn run(
    tx: Arc<watch::Sender<Vec<Option<HttpResult>>>>,
    index: usize,
    check: HttpCheck,
    tls: Arc<ClientConfig>,
    managed: bool,
) -> Result<()> {
    let mut interval = tokio::time::interval(Duration::from_secs(check.interval_sec));
    interval.set_missed_tick_behavior(MissedTickBehavior::Delay);
    loop {
        interval.tick().await;
        // The set was dropped: aborting the supervisor does not reach this task.
        if tx.is_closed() {
            return Ok(());
        }
        let result = HttpResult {
            managed,
            ..probe(&check, &tls).await
        };
        tx.send_modify(|results| {
            if let Some(slot) = results.get_mut(index) {
                *slot = Some(result);
            }
        });
    }
}

async fn probe(check: &HttpCheck, tls: &Arc<ClientConfig>) -> HttpResult {
    let started = Instant::now();
    let mut ssl_days_left = None;
    let outcome = timeout(PROBE_TIMEOUT, request(&check.url, tls, &mut ssl_days_left))
        .await
        .context("timed out")
        .flatten();
    let (status_code, error) = match outcome {
        Ok(Some(code)) => {
            let error = match check.expected_status {
                Some(expected) if code != expected => {
                    Some(format!("status {code}, expected {expected}"))
                }
                None if code >= 400 => Some(format!("status {code}")),
                _ => None,
            };
            (Some(code), error)
        }
        Ok(code) => (code, None),
        Err(e) => (None, Some(format!("{e:#}"))),
    };
    HttpResult {
        name: check.name.clone(),
        url: check.url.to_string(),
        status_code,
        latency_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
        ssl_days_left,
        ok: error.is_none(),
        error,
        managed: false,
    }
}

/// HTTP status code, or `None` for a successful TCP probe.
async fn request(
    url: &Url,
    tls: &Arc<ClientConfig>,
    ssl_days_left: &mut Option<i64>,
) -> Result<Option<u16>> {
    let tcp = http::connect(url).await?;
    match url.scheme() {
        "tcp" => Ok(None),
        "http" => http::get(tcp, url).await.map(Some),
        "https" => {
            let name = ServerName::try_from(http::host(url)?.to_owned())?;
            let stream = match TlsConnector::from(tls.clone()).connect(name, tcp).await {
                Ok(stream) => stream,
                Err(e) => {
                    *ssl_days_left = expired_since(&e);
                    return Err(e).context("TLS");
                }
            };
            *ssl_days_left = stream
                .get_ref()
                .1
                .peer_certificates()
                .and_then(|chain| not_after(chain.first()?))
                .map(days_left);
            http::get(stream, url).await.map(Some)
        }
        other => bail!("unsupported scheme: {other}"),
    }
}

fn days_left(not_after: i64) -> i64 {
    (not_after - unix_now()).div_euclid(SECONDS_PER_DAY)
}

/// The handshake fails on an expired certificate, but the error carries its date.
fn expired_since(error: &std::io::Error) -> Option<i64> {
    match error.get_ref()?.downcast_ref()? {
        rustls::Error::InvalidCertificate(CertificateError::ExpiredContext {
            not_after, ..
        }) => Some(days_left(i64::try_from(not_after.as_secs()).ok()?)),
        _ => None,
    }
}

/// Expiry date of an X.509 certificate (DER), in Unix seconds.
fn not_after(certificate: &[u8]) -> Option<i64> {
    const SEQUENCE: u8 = 0x30;
    const EXPLICIT_VERSION: u8 = 0xa0;

    let (_, certificate, _) = der_element(certificate)?;
    let (_, mut fields, _) = der_element(certificate)?; // tbsCertificate
    let (tag, _, rest) = der_element(fields)?;
    if tag == EXPLICIT_VERSION {
        fields = rest;
    }
    // Serial number, algorithm, issuer.
    for _ in 0..3 {
        fields = der_element(fields)?.2;
    }
    let (tag, validity, _) = der_element(fields)?;
    if tag != SEQUENCE {
        return None;
    }
    let (_, _, rest) = der_element(validity)?; // notBefore
    let (tag, date, _) = der_element(rest)?;
    parse_date(tag, std::str::from_utf8(date).ok()?)
}

/// Splits off the first element: (tag, content, rest).
fn der_element(input: &[u8]) -> Option<(u8, &[u8], &[u8])> {
    let (&tag, rest) = input.split_first()?;
    let (&first, mut rest) = rest.split_first()?;
    let mut length = usize::from(first);
    if first & 0x80 != 0 {
        let count = usize::from(first & 0x7f);
        if count > 4 {
            return None;
        }
        let (bytes, after) = rest.split_at_checked(count)?;
        length = bytes.iter().fold(0, |n, b| n << 8 | usize::from(*b));
        rest = after;
    }
    let (content, rest) = rest.split_at_checked(length)?;
    Some((tag, content, rest))
}

fn parse_date(tag: u8, date: &str) -> Option<i64> {
    let digits = date.strip_suffix('Z')?;
    let (year, rest) = match tag {
        // UTCTime: implicit century, pivot at 1950.
        0x17 => {
            let year: i64 = digits.get(..2)?.parse().ok()?;
            (year + if year < 50 { 2000 } else { 1900 }, digits.get(2..)?)
        }
        // GeneralizedTime
        0x18 => (digits.get(..4)?.parse().ok()?, digits.get(4..)?),
        _ => return None,
    };
    let field = |i: usize| rest.get(i * 2..i * 2 + 2)?.parse::<i64>().ok();
    let (month, day) = (field(0)?, field(1)?);
    let seconds = field(2)? * 3600 + field(3)? * 60 + field(4)?;

    // Days since 1970, with the year shifted to end in February (Gregorian calendar).
    let shifted = if month <= 2 { year - 1 } else { year };
    let day_of_year = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    let days = 365 * shifted + shifted.div_euclid(4) - shifted.div_euclid(100)
        + shifted.div_euclid(400)
        + day_of_year
        - 719_468;
    Some(days * SECONDS_PER_DAY + seconds)
}

#[cfg(test)]
mod tests {
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::TcpListener,
    };

    use super::*;

    #[test]
    fn certificate_expiry() {
        // Dates obtained with `openssl x509 -enddate`.
        let utc = include_bytes!("../tests/fixtures/utc.der");
        let generalized = include_bytes!("../tests/fixtures/generalized.der");
        assert_eq!(not_after(utc), Some(2_229_894_317));
        assert_eq!(not_after(generalized), Some(2_877_894_318));
        for end in 0..utc.len() {
            assert_eq!(
                not_after(&utc[..end]),
                None,
                "certificate truncated at {end}"
            );
        }
        assert_eq!(parse_date(0x18, "20240229000000Z"), Some(1_709_164_800));
    }

    async fn run_probe(url: &str) -> HttpResult {
        run_expecting(url, Some(200)).await
    }

    async fn run_expecting(url: &str, expected_status: Option<u16>) -> HttpResult {
        let check = HttpCheck {
            name: "test".to_owned(),
            url: Url::parse(url).unwrap(),
            expected_status,
            interval_sec: 1,
        };
        probe(&check, &http::tls_config().unwrap()).await
    }

    #[tokio::test]
    async fn http_and_tcp() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let mut requests = Vec::new();
            for reply in [
                "HTTP/1.1 200 OK\r\n\r\n",
                "HTTP/1.1 503 X\r\n\r\n",
                "SSH-2.0-OpenSSH\r\n",
                "HTTP/1.1 301 X\r\n\r\n",
                "HTTP/1.1 404 X\r\n\r\n",
            ] {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut request = [0; 1024];
                let n = stream.read(&mut request).await.unwrap();
                requests.push(String::from_utf8_lossy(&request[..n]).into_owned());
                stream.write_all(reply.as_bytes()).await.unwrap();
            }
            // TCP probe: the connection is enough.
            listener.accept().await.unwrap();
            requests
        });

        let ok = run_probe(&format!("http://{address}/health?x=1#anchor")).await;
        assert!(ok.ok && ok.status_code == Some(200), "{ok:?}");
        let down = run_probe(&format!("http://{address}/")).await;
        assert!(!down.ok && down.status_code == Some(503), "{down:?}");
        let other = run_probe(&format!("http://{address}/")).await;
        assert!(!other.ok && other.status_code.is_none(), "{other:?}");
        let redirect = run_expecting(&format!("http://{address}/"), None).await;
        assert!(redirect.ok, "{redirect:?}");
        let missing = run_expecting(&format!("http://{address}/"), None).await;
        assert_eq!(missing.error.as_deref(), Some("status 404"));
        let tcp = run_probe(&format!("tcp://{address}")).await;
        assert!(tcp.ok && tcp.status_code.is_none(), "{tcp:?}");

        let requests = server.await.unwrap();
        assert!(requests[0].starts_with("GET /health?x=1 HTTP/1.1\r\n"));
        assert!(requests[0].contains(&format!("\r\nHost: {address}\r\n")));
        // The server is stopped: closed port.
        assert!(!run_probe(&format!("tcp://{address}")).await.ok);
    }
}
