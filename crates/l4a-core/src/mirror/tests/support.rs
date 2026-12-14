use crate::mirror::MirrorRule;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

// Self-signed EC P-256 test certificate (SAN: IP:127.0.0.1, DNS:localhost) for TLS isolation tests.
const TEST_TLS_CERT_DER: &[u8] = &[
    0x30, 0x82, 0x01, 0x9c, 0x30, 0x82, 0x01, 0x41, 0xa0, 0x03, 0x02, 0x01, 0x02, 0x02, 0x14, 0x72,
    0xf1, 0x13, 0x79, 0x50, 0x84, 0xf2, 0x3b, 0xaf, 0x53, 0xd8, 0xb1, 0x72, 0x9a, 0x80, 0xc2, 0xe7,
    0x2e, 0x80, 0xc5, 0x30, 0x0a, 0x06, 0x08, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x04, 0x03, 0x02, 0x30,
    0x14, 0x31, 0x12, 0x30, 0x10, 0x06, 0x03, 0x55, 0x04, 0x03, 0x0c, 0x09, 0x6c, 0x6f, 0x63, 0x61,
    0x6c, 0x68, 0x6f, 0x73, 0x74, 0x30, 0x20, 0x17, 0x0d, 0x32, 0x36, 0x31, 0x31, 0x32, 0x37, 0x30,
    0x38, 0x34, 0x30, 0x35, 0x35, 0x5a, 0x18, 0x0f, 0x32, 0x31, 0x32, 0x36, 0x31, 0x31, 0x30, 0x33,
    0x30, 0x38, 0x34, 0x30, 0x35, 0x35, 0x5a, 0x30, 0x14, 0x31, 0x12, 0x30, 0x10, 0x06, 0x03, 0x55,
    0x04, 0x03, 0x0c, 0x09, 0x6c, 0x6f, 0x63, 0x61, 0x6c, 0x68, 0x6f, 0x73, 0x74, 0x30, 0x59, 0x30,
    0x13, 0x06, 0x07, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x02, 0x01, 0x06, 0x08, 0x2a, 0x86, 0x48, 0xce,
    0x3d, 0x03, 0x01, 0x07, 0x03, 0x42, 0x00, 0x04, 0x53, 0xaf, 0x03, 0xb6, 0x54, 0xe3, 0xb8, 0x40,
    0x09, 0x55, 0x62, 0x72, 0x53, 0x1d, 0x4c, 0xcc, 0xa0, 0x31, 0x01, 0x08, 0x62, 0xfe, 0xd1, 0xff,
    0x7d, 0x85, 0x53, 0x26, 0x5c, 0x4e, 0xcf, 0x3c, 0x6c, 0x04, 0xf7, 0x0a, 0xfb, 0xe6, 0x07, 0xa6,
    0xa7, 0x6a, 0x65, 0x56, 0xae, 0xe5, 0x06, 0xc4, 0xa6, 0x70, 0x65, 0xe4, 0x09, 0x29, 0xcf, 0xa9,
    0x1a, 0x60, 0x02, 0xda, 0x99, 0xc1, 0xa5, 0xa0, 0xa3, 0x6f, 0x30, 0x6d, 0x30, 0x1d, 0x06, 0x03,
    0x55, 0x1d, 0x0e, 0x04, 0x16, 0x04, 0x14, 0x5f, 0x04, 0x7c, 0x64, 0x4e, 0xd5, 0xee, 0x24, 0x16,
    0xc3, 0x1b, 0x2d, 0x5f, 0x8c, 0xf5, 0x86, 0xd8, 0x59, 0xe0, 0x4b, 0x30, 0x1f, 0x06, 0x03, 0x55,
    0x1d, 0x23, 0x04, 0x18, 0x30, 0x16, 0x80, 0x14, 0x5f, 0x04, 0x7c, 0x64, 0x4e, 0xd5, 0xee, 0x24,
    0x16, 0xc3, 0x1b, 0x2d, 0x5f, 0x8c, 0xf5, 0x86, 0xd8, 0x59, 0xe0, 0x4b, 0x30, 0x0f, 0x06, 0x03,
    0x55, 0x1d, 0x13, 0x01, 0x01, 0xff, 0x04, 0x05, 0x30, 0x03, 0x01, 0x01, 0xff, 0x30, 0x1a, 0x06,
    0x03, 0x55, 0x1d, 0x11, 0x04, 0x13, 0x30, 0x11, 0x87, 0x04, 0x7f, 0x00, 0x00, 0x01, 0x82, 0x09,
    0x6c, 0x6f, 0x63, 0x61, 0x6c, 0x68, 0x6f, 0x73, 0x74, 0x30, 0x0a, 0x06, 0x08, 0x2a, 0x86, 0x48,
    0xce, 0x3d, 0x04, 0x03, 0x02, 0x03, 0x49, 0x00, 0x30, 0x46, 0x02, 0x21, 0x00, 0xf5, 0xca, 0x1c,
    0x3f, 0x13, 0xe8, 0x5d, 0x04, 0xc9, 0xea, 0x4e, 0xec, 0x5c, 0xf6, 0x52, 0xf9, 0x22, 0xda, 0xa8,
    0x14, 0xba, 0xec, 0x60, 0x06, 0xcb, 0x1d, 0x1f, 0xf8, 0x36, 0x41, 0x22, 0x02, 0x02, 0x21, 0x00,
    0xee, 0xfb, 0xa1, 0xeb, 0xb1, 0x73, 0xfb, 0x43, 0xf8, 0x9a, 0xfa, 0xbc, 0x8d, 0xbc, 0x2c, 0xe8,
    0x28, 0x13, 0x67, 0x48, 0xc3, 0xa4, 0x17, 0xae, 0x1b, 0x78, 0xc8, 0xa9, 0xba, 0xc6, 0x23, 0x42,
];

const TEST_TLS_KEY_DER: &[u8] = &[
    0x30, 0x81, 0x87, 0x02, 0x01, 0x00, 0x30, 0x13, 0x06, 0x07, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x02,
    0x01, 0x06, 0x08, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x03, 0x01, 0x07, 0x04, 0x6d, 0x30, 0x6b, 0x02,
    0x01, 0x01, 0x04, 0x20, 0x03, 0xd3, 0x30, 0xec, 0x10, 0xbd, 0xd5, 0xb6, 0xbd, 0xe6, 0x6c, 0x37,
    0xf7, 0x99, 0x33, 0x80, 0x5e, 0xe2, 0xa7, 0xfc, 0xe2, 0x47, 0x61, 0x87, 0x35, 0x6d, 0xe6, 0xdf,
    0x1f, 0xa5, 0xcd, 0x83, 0xa1, 0x44, 0x03, 0x42, 0x00, 0x04, 0x53, 0xaf, 0x03, 0xb6, 0x54, 0xe3,
    0xb8, 0x40, 0x09, 0x55, 0x62, 0x72, 0x53, 0x1d, 0x4c, 0xcc, 0xa0, 0x31, 0x01, 0x08, 0x62, 0xfe,
    0xd1, 0xff, 0x7d, 0x85, 0x53, 0x26, 0x5c, 0x4e, 0xcf, 0x3c, 0x6c, 0x04, 0xf7, 0x0a, 0xfb, 0xe6,
    0x07, 0xa6, 0xa7, 0x6a, 0x65, 0x56, 0xae, 0xe5, 0x06, 0xc4, 0xa6, 0x70, 0x65, 0xe4, 0x09, 0x29,
    0xcf, 0xa9, 0x1a, 0x60, 0x02, 0xda, 0x99, 0xc1, 0xa5, 0xa0,
];

pub(super) fn base_rule(target: &str) -> MirrorRule {
    MirrorRule {
        rules: None,
        domain: None,
        subdomains: None,
        allow_www: false,
        regex: None,
        target: target.to_string(),
        keep_host: false,
        insecure_tls: false,
        headers: None,
    }
}

pub(super) fn rule_with(rules: &str, target: &str) -> MirrorRule {
    MirrorRule {
        rules: Some(rules.to_string()),
        ..base_rule(target)
    }
}

pub(super) fn test_router(rules: Vec<MirrorRule>) -> crate::mirror::MirrorRouter {
    let router = crate::mirror::MirrorRouter::from_rules(rules);
    router.set_no_proxy_for_testing(true);
    router
}

pub(super) fn empty_router() -> crate::mirror::MirrorRouter {
    let router = crate::mirror::MirrorRouter::empty();
    router.set_no_proxy_for_testing(true);
    router
}

pub(super) async fn send_get(
    router: &crate::mirror::MirrorRouter,
    url: &str,
) -> Result<crate::mirror::RedirectedResponse, crate::mirror::RedirectSendError<()>> {
    router
        .send_with_redirects(
            reqwest::Method::GET,
            url,
            crate::mirror::RedirectRequestOptions {
                timeout: Some(std::time::Duration::from_secs(5)),
                ..Default::default()
            },
            |r, _, _| r,
            |_| Ok(()),
            |r, _| r.send(),
        )
        .await
}

pub(super) async fn routed_send(
    router: &crate::mirror::MirrorRouter,
    method: reqwest::Method,
    url: &str,
    timeout: Option<std::time::Duration>,
    connect_timeout: Option<std::time::Duration>,
    read_timeout: Option<std::time::Duration>,
    body: Option<&'static str>,
) -> reqwest::Response {
    let (client, resolved) = router
        .resolve_and_client(
            url,
            false,
            crate::mirror::pool::RedirectMode::None,
            None,
            connect_timeout,
            read_timeout,
        )
        .unwrap();
    let mut req = crate::mirror::rules::apply_resolved_headers(
        client.request(method, &resolved.url),
        &resolved,
    );
    if let Some(t) = timeout {
        req = req.timeout(t);
    }
    if let Some(b) = body {
        req = req.body(b);
    }
    req.send().await.unwrap()
}

/// Gives hyper's background HTTP/1.1 connection driver a brief window to return an idle
/// keep-alive socket to the pool even on contended multi-threaded Tokio schedulers.
pub(crate) async fn settle_keep_alive_pool() {
    tokio::task::yield_now().await;
    tokio::time::sleep(std::time::Duration::from_millis(5)).await;
}

#[derive(Debug, Clone)]
pub(super) struct RecordedRequest {
    pub(super) conn_id: usize,
    pub(super) method: String,
    pub(super) path: String,
    pub(super) headers: HashMap<String, String>,
}

pub(super) async fn serve_http_stream<S, F>(
    mut stream: S,
    conn_id: usize,
    log: Arc<Mutex<Vec<RecordedRequest>>>,
    handler: Arc<F>,
) where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
    F: Fn(&RecordedRequest) -> (String, String, String) + Send + Sync + 'static,
{
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let mut buf = vec![0u8; 4096];
    let mut pending = Vec::new();
    loop {
        let header_end = loop {
            if let Some(pos) = pending.windows(4).position(|w| w == b"\r\n\r\n") {
                break Some(pos + 4);
            }
            match stream.read(&mut buf).await {
                Ok(0) | Err(_) => break None,
                Ok(n) => pending.extend_from_slice(&buf[..n]),
            }
        };
        let Some(end) = header_end else {
            break;
        };
        let header_text = String::from_utf8_lossy(&pending[..end]).into_owned();
        let mut lines = header_text.lines();
        let req_line = lines.next().unwrap_or_default();
        let mut parts = req_line.split_whitespace();
        let method = parts.next().unwrap_or_default().to_string();
        let path = parts.next().unwrap_or_default().to_string();
        let mut headers = HashMap::new();
        for line in lines {
            if let Some((k, v)) = line.split_once(':') {
                headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
            }
        }
        let content_length = headers
            .get("content-length")
            .and_then(|v| v.parse::<usize>().ok())
            .unwrap_or(0);
        pending.drain(..end);
        while pending.len() < content_length {
            match stream.read(&mut buf).await {
                Ok(0) | Err(_) => return,
                Ok(n) => pending.extend_from_slice(&buf[..n]),
            }
        }
        pending.drain(..content_length);

        let recorded = RecordedRequest {
            conn_id,
            method,
            path,
            headers,
        };
        log.lock().unwrap().push(recorded.clone());
        let (status_line, extra_headers, body) = handler(&recorded);
        let response = format!(
            "HTTP/1.1 {status_line}\r\nContent-Length: {}\r\nConnection: keep-alive\r\n{extra_headers}\r\n{body}",
            body.len()
        );
        if stream.write_all(response.as_bytes()).await.is_err() {
            break;
        }
    }
}

async fn start_test_server_inner<F>(
    tls: Option<tokio_rustls::TlsAcceptor>,
    handler: F,
) -> (String, Arc<Mutex<Vec<RecordedRequest>>>)
where
    F: Fn(&RecordedRequest) -> (String, String, String) + Send + Sync + 'static,
{
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let scheme = if tls.is_some() { "https" } else { "http" };
    let log = Arc::new(Mutex::new(Vec::new()));
    let next_conn_id = Arc::new(AtomicUsize::new(1));
    let handler = Arc::new(handler);

    let log_bg = Arc::clone(&log);
    tokio::spawn(async move {
        while let Ok((socket, _)) = listener.accept().await {
            let conn_id = next_conn_id.fetch_add(1, Ordering::SeqCst);
            let tls_conn = tls.clone();
            let log_conn = Arc::clone(&log_bg);
            let handler_conn = Arc::clone(&handler);
            tokio::spawn(async move {
                if let Some(acceptor) = tls_conn {
                    if let Ok(tls_stream) = acceptor.accept(socket).await {
                        serve_http_stream(tls_stream, conn_id, log_conn, handler_conn).await;
                    }
                } else {
                    serve_http_stream(socket, conn_id, log_conn, handler_conn).await;
                }
            });
        }
    });

    (format!("{scheme}://{addr}"), log)
}

pub(super) async fn start_keep_alive_server<F>(
    handler: F,
) -> (String, Arc<Mutex<Vec<RecordedRequest>>>)
where
    F: Fn(&RecordedRequest) -> (String, String, String) + Send + Sync + 'static,
{
    start_test_server_inner(None, handler).await
}

pub(super) fn test_tls_config() -> rustls::ServerConfig {
    use rustls_pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};

    let cert = CertificateDer::from(TEST_TLS_CERT_DER.to_vec());
    let key = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(TEST_TLS_KEY_DER.to_vec()));
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    rustls::ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(vec![cert], key)
        .unwrap()
}

pub(super) async fn start_self_signed_tls_server<F>(
    handler: F,
) -> (String, Arc<Mutex<Vec<RecordedRequest>>>)
where
    F: Fn(&RecordedRequest) -> (String, String, String) + Send + Sync + 'static,
{
    let acceptor = tokio_rustls::TlsAcceptor::from(Arc::new(test_tls_config()));
    start_test_server_inner(Some(acceptor), handler).await
}

pub(super) fn distinct_serving_conns(log: &Mutex<Vec<RecordedRequest>>) -> usize {
    log.lock()
        .unwrap()
        .iter()
        .map(|r| r.conn_id)
        .collect::<HashSet<_>>()
        .len()
}
