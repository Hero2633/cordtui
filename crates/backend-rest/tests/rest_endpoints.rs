use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use cordtui_backend_rest::{RestBackend, RestBackendConfig};
use cordtui_domain::{
    BackendCapabilities, BackendError, ConfigReloadSource, CoreBackend, GeneralPatch, LogLevel,
    ProxyGroupType, ServiceProbeTarget, TunPatch, TunnelMode,
};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::oneshot;

#[derive(Debug, Clone)]
struct RecordedRequest {
    method: String,
    target: String,
    headers: HashMap<String, String>,
    body: String,
}

#[derive(Debug, Clone)]
struct MockResponse {
    status: u16,
    reason: &'static str,
    body: String,
    delay: Duration,
}

impl MockResponse {
    fn json(status: u16, value: Value) -> Self {
        Self {
            status,
            reason: reason_phrase(status),
            body: value.to_string(),
            delay: Duration::ZERO,
        }
    }

    fn empty(status: u16) -> Self {
        Self {
            status,
            reason: reason_phrase(status),
            body: String::new(),
            delay: Duration::ZERO,
        }
    }

    fn text(status: u16, body: impl Into<String>) -> Self {
        Self {
            status,
            reason: reason_phrase(status),
            body: body.into(),
            delay: Duration::ZERO,
        }
    }

    fn with_delay(mut self, delay: Duration) -> Self {
        self.delay = delay;
        self
    }
}

fn reason_phrase(status: u16) -> &'static str {
    match status {
        200 => "OK",
        204 => "No Content",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        502 => "Bad Gateway",
        503 => "Service Unavailable",
        _ => "Unknown",
    }
}

type Handler = Arc<dyn Fn(&RecordedRequest) -> MockResponse + Send + Sync>;

struct MockHttpServer {
    base_url: String,
    requests: Arc<Mutex<Vec<RecordedRequest>>>,
    shutdown_tx: Option<oneshot::Sender<()>>,
}

impl MockHttpServer {
    async fn start(handler: Handler) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let requests = Arc::new(Mutex::new(Vec::new()));
        let recorded = Arc::clone(&requests);
        let (shutdown_tx, mut shutdown_rx) = oneshot::channel();

        tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = &mut shutdown_rx => break,
                    accept = listener.accept() => {
                        let Ok((mut stream, _)) = accept else {
                            break;
                        };
                        let handler = Arc::clone(&handler);
                        let recorded = Arc::clone(&recorded);
                        tokio::spawn(async move {
                            if let Some(req) = read_http_request(&mut stream).await {
                                recorded.lock().unwrap().push(req.clone());
                                let resp = handler(&req);
                                if !resp.delay.is_zero() {
                                    tokio::time::sleep(resp.delay).await;
                                }
                                let content_type = if resp.body.starts_with('{') || resp.body.starts_with('[') {
                                    "application/json"
                                } else {
                                    "text/plain"
                                };
                                let raw = format!(
                                    "HTTP/1.1 {} {}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                                    resp.status,
                                    resp.reason,
                                    resp.body.len(),
                                    resp.body
                                );
                                let _ = stream.write_all(raw.as_bytes()).await;
                                let _ = stream.shutdown().await;
                            }
                        });
                    }
                }
            }
        });

        Self {
            base_url: format!("http://{addr}"),
            requests,
            shutdown_tx: Some(shutdown_tx),
        }
    }

    fn take_requests(&self) -> Vec<RecordedRequest> {
        std::mem::take(&mut *self.requests.lock().unwrap())
    }
}

impl Drop for MockHttpServer {
    fn drop(&mut self) {
        if let Some(tx) = self.shutdown_tx.take() {
            let _ = tx.send(());
        }
    }
}

async fn read_http_request(stream: &mut tokio::net::TcpStream) -> Option<RecordedRequest> {
    let mut buf = Vec::with_capacity(1024);
    let mut chunk = [0u8; 1024];

    let header_end = loop {
        let n = stream.read(&mut chunk).await.ok()?;
        if n == 0 {
            return None;
        }
        buf.extend_from_slice(&chunk[..n]);
        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break pos + 4;
        }
    };

    let header_text = String::from_utf8_lossy(&buf[..header_end]);
    let mut lines = header_text.split("\r\n");
    let request_line = lines.next()?;
    let mut parts = request_line.split_whitespace();
    let method = parts.next()?.to_owned();
    let target = parts.next()?.to_owned();

    let mut headers = HashMap::new();
    for line in lines {
        if let Some((name, value)) = line.split_once(':') {
            headers.insert(name.trim().to_ascii_lowercase(), value.trim().to_owned());
        }
    }

    let content_length = headers
        .get("content-length")
        .and_then(|v| v.parse::<usize>().ok())
        .unwrap_or(0);

    while buf.len() < header_end + content_length {
        let n = stream.read(&mut chunk).await.ok()?;
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&chunk[..n]);
    }

    let body_end = (header_end + content_length).min(buf.len());
    let body = String::from_utf8_lossy(&buf[header_end..body_end]).into_owned();

    Some(RecordedRequest {
        method,
        target,
        headers,
        body,
    })
}

fn require_auth(req: &RecordedRequest, expected_secret: &str) -> Option<MockResponse> {
    let expected = format!("Bearer {expected_secret}");
    match req.headers.get("authorization") {
        Some(actual) if actual == &expected => None,
        _ => Some(MockResponse::json(
            401,
            json!({ "message": "Unauthorized" }),
        )),
    }
}

#[tokio::test]
async fn covers_all_rest_endpoints_encoding_and_tolerant_decoding() {
    let secret = "test-secret-token";
    let server = MockHttpServer::start(Arc::new(move |req| {
        if let Some(unauth) = require_auth(req, secret) {
            return unauth;
        }

        match (req.method.as_str(), req.target.as_str()) {
            ("GET", "/version") => MockResponse::json(
                200,
                json!({
                    "meta": true,
                    "version": "v0.1.1",
                    "unknownFutureField": { "nested": 123 }
                }),
            ),
            ("GET", "/configs") => MockResponse::json(
                200,
                json!({
                    "mode": "Global",
                    "log-level": "warn",
                    "mixed-port": 7890,
                    "allow-lan": true,
                    "ipv6": true,
                    "tcp-concurrent": true,
                    "find-process-mode": "strict",
                    "bind-address": "127.0.0.1",
                    "lan-allowed-ips": ["10.0.0.0/8"],
                    "lan-disallowed-ips": null,
                    "tun": {
                        "enable": true,
                        "device": "concord0",
                        "auto-route": true,
                        "stack": "system"
                    },
                    "extra-unknown-config": "ignored"
                }),
            ),
            ("PATCH", "/configs") => MockResponse::empty(204),
            ("PUT", "/configs?force=true") => MockResponse::empty(204),
            ("GET", "/proxies") => MockResponse::json(
                200,
                json!({
                    "proxies": {
                        "Proxy": {
                            "name": "Proxy",
                            "type": "Selector",
                            "all": ["HK 01/IEPL 🇭🇰", "DIRECT"],
                            "now": "HK 01/IEPL 🇭🇰",
                            "extraUnknown": true
                        },
                        "AutoSmart": {
                            "name": "AutoSmart",
                            "type": "Smart",
                            "all": ["HK 01/IEPL 🇭🇰"],
                            "now": "HK 01/IEPL 🇭🇰",
                            "fixed": "HK 01/IEPL 🇭🇰"
                        },
                        "FutureGroup": {
                            "name": "FutureGroup",
                            "type": "AdaptiveNext",
                            "all": ["HK 01/IEPL 🇭🇰"],
                            "now": ""
                        },
                        "HK 01/IEPL 🇭🇰": {
                            "name": "HK 01/IEPL 🇭🇰",
                            "type": "Shadowsocks",
                            "udp": true,
                            "alive": true,
                            "history": [
                                { "time": "2026-01-01T00:00:00Z", "delay": 180 },
                                { "time": "2026-01-01T00:01:00Z", "delay": 42 }
                            ]
                        },
                        "DeadNode": {
                            "type": "Trojan",
                            "udp": false,
                            "history": [
                                { "delay": 0 }
                            ]
                        }
                    }
                }),
            ),
            ("PUT", "/proxies/HK%2001%2FIEPL%20%F0%9F%87%AD%F0%9F%87%B0") => {
                MockResponse::empty(204)
            }
            ("DELETE", "/proxies/Auto%20Smart%2F01") => MockResponse::empty(204),
            (
                "GET",
                "/proxies/HK%2001%2FIEPL%20%F0%9F%87%AD%F0%9F%87%B0/delay?url=https%3A%2F%2Fexample.com%2Fgenerate_204&timeout=1500",
            ) => MockResponse::json(200, json!({ "delay": 88, "extra": "ok" })),
            (
                "GET",
                "/group/Proxy%20Group%2FA/delay?url=https%3A%2F%2Fexample.com%2Fgenerate_204&timeout=1500",
            ) => MockResponse::json(
                200,
                json!({
                    "NodeA": 55,
                    "NodeB": null,
                    "NodeC": "timeout"
                }),
            ),
            ("GET", "/connections") => MockResponse::json(
                200,
                json!({
                    "downloadTotal": 4096,
                    "uploadTotal": 1024,
                    "connections": [
                        {
                            "id": "conn/1 2",
                            "metadata": {
                                "network": "tcp",
                                "type": "HTTP",
                                "sourceIP": "127.0.0.1",
                                "sourcePort": 54321,
                                "destinationIP": "93.184.216.34",
                                "destinationPort": "443",
                                "host": "example.com",
                                "process": "",
                                "processPath": "/usr/bin/curl"
                            },
                            "upload": 256,
                            "download": 512,
                            "start": "2026-01-01T00:00:00Z",
                            "chains": ["HK 01/IEPL 🇭🇰", "Proxy"],
                            "rule": "DOMAIN-SUFFIX",
                            "rulePayload": "example.com",
                            "unknownMeta": 99
                        }
                    ]
                }),
            ),
            ("DELETE", "/connections/conn%2F1%202") => MockResponse::empty(204),
            ("DELETE", "/connections") => MockResponse::empty(204),
            ("GET", "/rules") => MockResponse::json(
                200,
                json!({
                    "rules": [
                        {
                            "type": "DomainSuffix",
                            "payload": "example.com",
                            "proxy": "Proxy",
                            "extra": { "disabled": true }
                        },
                        {
                            "type": "Match",
                            "payload": "",
                            "proxy": "DIRECT",
                            "disabled": false
                        }
                    ]
                }),
            ),
            ("PATCH", "/rules/disable") => MockResponse::empty(204),
            ("GET", "/providers/proxies") => MockResponse::json(
                200,
                json!({
                    "providers": {
                        "sub-a": {
                            "name": "sub-a",
                            "vehicleType": "HTTP",
                            "proxies": [{ "name": "n1" }, { "name": "n2" }],
                            "updatedAt": "2026-01-01T00:00:00Z",
                            "subscriptionInfo": {
                                "Upload": 100,
                                "Download": 200,
                                "Total": 1000,
                                "Expire": 1800000000
                            }
                        }
                    }
                }),
            ),
            ("GET", "/providers/rules") => MockResponse::json(
                200,
                json!({
                    "providers": {
                        "reject-set": {
                            "vehicleType": "File",
                            "behavior": "domain",
                            "ruleCount": 321,
                            "updatedAt": "2026-01-02T00:00:00Z"
                        }
                    }
                }),
            ),
            ("PUT", "/providers/proxies/sub%20a%2F1") => MockResponse::empty(204),
            ("GET", "/providers/proxies/sub%20a%2F1/healthcheck") => MockResponse::empty(204),
            ("PUT", "/providers/rules/rule%20set%2F1") => MockResponse::empty(204),
            ("POST", "/configs/geo") => MockResponse::empty(204),
            ("GET", "/dns/query?name=example.com&type=AAAA") => MockResponse::json(
                200,
                json!({
                    "Status": 0,
                    "Answer": [
                        {
                            "name": "example.com.",
                            "type": 28,
                            "TTL": 300,
                            "data": "2606:2800:220:1:248:1893:25c8:1946"
                        }
                    ],
                    "Question": [{ "name": "example.com." }]
                }),
            ),
            ("POST", "/cache/dns/flush") => MockResponse::empty(204),
            ("POST", "/cache/fakeip/flush") => MockResponse::empty(204),
            _ => MockResponse::json(
                404,
                json!({ "message": format!("unexpected {} {}", req.method, req.target) }),
            ),
        }
    }))
    .await;

    let backend = RestBackend::new(RestBackendConfig::new(
        format!("{}/", server.base_url),
        Some(secret.to_owned()),
    ))
    .unwrap();

    assert_eq!(
        backend.capabilities(),
        BackendCapabilities::rest_standalone()
    );

    let ver = backend.version().await.unwrap();
    assert_eq!(ver.version, "v0.1.1");
    assert!(ver.meta);

    let cfg = backend.general().await.unwrap();
    assert_eq!(cfg.mode, TunnelMode::Global);
    assert_eq!(cfg.log_level, LogLevel::Warning);
    assert_eq!(cfg.mixed_port, 7890);
    assert!(cfg.allow_lan);
    assert!(cfg.ipv6);
    assert!(cfg.tcp_concurrent);
    assert_eq!(cfg.find_process_mode, "strict");
    assert_eq!(cfg.bind_address.as_deref(), Some("127.0.0.1"));
    assert_eq!(cfg.lan_allowed_ips, vec!["10.0.0.0/8"]);
    assert!(cfg.lan_disallowed_ips.is_empty());
    assert!(cfg.tun.enable);
    assert_eq!(cfg.tun.device.as_deref(), Some("concord0"));
    assert_eq!(cfg.tun.auto_route, Some(true));

    // 验证 PATCH /configs 仅发送非 None 字段，且空 TunPatch 不发送 "tun": {}。
    server.take_requests();
    backend
        .patch_general(GeneralPatch {
            mode: Some(TunnelMode::Direct),
            mixed_port: Some(7891),
            tun: Some(TunPatch::default()),
            ..GeneralPatch::default()
        })
        .await
        .unwrap();
    let patch_reqs = server.take_requests();
    assert_eq!(patch_reqs.len(), 1);
    let patch_body: Value = serde_json::from_str(&patch_reqs[0].body).unwrap();
    assert_eq!(patch_body, json!({ "mode": "direct", "mixed-port": 7891 }));

    backend
        .patch_general(GeneralPatch {
            tun: Some(TunPatch {
                enable: Some(false),
                device: None,
                auto_route: Some(false),
            }),
            ..GeneralPatch::default()
        })
        .await
        .unwrap();
    let tun_patch_reqs = server.take_requests();
    let tun_patch_body: Value = serde_json::from_str(&tun_patch_reqs[0].body).unwrap();
    assert_eq!(
        tun_patch_body,
        json!({ "tun": { "enable": false, "auto-route": false } })
    );

    // 验证 reload_config Path 与 Payload 分支。
    backend
        .reload_config(ConfigReloadSource::Path(PathBuf::from(
            "/etc/cordtui/active.yaml",
        )))
        .await
        .unwrap();
    backend
        .reload_config(ConfigReloadSource::Payload("mode: rule\n".to_owned()))
        .await
        .unwrap();
    let reload_reqs = server.take_requests();
    assert_eq!(reload_reqs.len(), 2);
    assert_eq!(
        serde_json::from_str::<Value>(&reload_reqs[0].body).unwrap(),
        json!({ "path": "/etc/cordtui/active.yaml" })
    );
    assert_eq!(
        serde_json::from_str::<Value>(&reload_reqs[1].body).unwrap(),
        json!({ "payload": "mode: rule\n" })
    );

    // 验证 proxies 解析与未知策略组类型映射。
    let catalog = backend.proxies().await.unwrap();
    let future_group = catalog.group("FutureGroup").unwrap();
    assert_eq!(
        future_group.group_type,
        ProxyGroupType::Other("AdaptiveNext".to_owned())
    );
    assert_eq!(future_group.now, None);
    let smart_group = catalog.group("AutoSmart").unwrap();
    assert_eq!(smart_group.group_type, ProxyGroupType::Smart);
    assert_eq!(smart_group.fixed.as_deref(), Some("HK 01/IEPL 🇭🇰"));
    let hk_node = catalog.node("HK 01/IEPL 🇭🇰").unwrap();
    assert!(hk_node.alive);
    assert!(hk_node.udp);
    assert_eq!(hk_node.delay_ms, Some(42));
    let dead_node = catalog.node("DeadNode").unwrap();
    assert!(!dead_node.alive);
    assert_eq!(dead_node.delay_ms, None);

    // 验证代理切换、取消固定与延迟测试（含特殊字符编码）。
    backend
        .select_proxy("HK 01/IEPL 🇭🇰", "Node A")
        .await
        .unwrap();
    let select_reqs = server.take_requests();
    assert_eq!(
        serde_json::from_str::<Value>(&select_reqs.last().unwrap().body).unwrap(),
        json!({ "name": "Node A" })
    );

    backend.unfix_proxy("Auto Smart/01").await.unwrap();

    let delay = backend
        .test_proxy_delay("HK 01/IEPL 🇭🇰", "https://example.com/generate_204", 1500)
        .await
        .unwrap();
    assert_eq!(delay, 88);

    let group_delays = backend
        .test_group_delay("Proxy Group/A", "https://example.com/generate_204", 1500)
        .await
        .unwrap();
    assert_eq!(group_delays.len(), 1);
    assert_eq!(group_delays.get("NodeA"), Some(&55));

    // 验证连接快照与关闭连接。
    let snapshot = backend.connections_snapshot().await.unwrap();
    assert_eq!(snapshot.download_total, 4096);
    assert_eq!(snapshot.upload_total, 1024);
    assert_eq!(snapshot.connections.len(), 1);
    let conn = &snapshot.connections[0];
    assert_eq!(conn.id, "conn/1 2");
    assert_eq!(conn.source_port, "54321");
    assert_eq!(conn.destination_port, "443");
    assert_eq!(conn.process.as_deref(), Some("/usr/bin/curl"));
    backend.close_connection("conn/1 2").await.unwrap();
    backend.close_all_connections().await.unwrap();

    // 验证规则读取与禁用切换。
    let rules = backend.rules().await.unwrap();
    assert_eq!(rules.len(), 2);
    assert_eq!(rules[0].index, 0);
    assert!(rules[0].disabled);
    assert_eq!(rules[1].index, 1);
    assert!(!rules[1].disabled);

    server.take_requests();
    let mut toggles = HashMap::new();
    toggles.insert(0, false);
    toggles.insert(1, true);
    backend.set_rules_disabled(toggles).await.unwrap();
    let rule_toggle_reqs = server.take_requests();
    let rule_toggle_body: Value = serde_json::from_str(&rule_toggle_reqs[0].body).unwrap();
    assert_eq!(rule_toggle_body, json!({ "0": false, "1": true }));

    // 验证 providers、更新与健康检查。
    let providers = backend.providers().await.unwrap();
    assert_eq!(providers.proxies.len(), 1);
    assert_eq!(providers.proxies[0].name, "sub-a");
    assert_eq!(providers.proxies[0].count, 2);
    let sub_info = providers.proxies[0].subscription_info.as_ref().unwrap();
    assert_eq!(sub_info.upload_bytes, 100);
    assert_eq!(sub_info.download_bytes, 200);
    assert_eq!(sub_info.total_bytes, 1000);
    assert_eq!(sub_info.expire_unix, Some(1800000000));
    assert_eq!(providers.rules.len(), 1);
    assert_eq!(providers.rules[0].name, "reject-set");
    assert_eq!(providers.rules[0].behavior.as_deref(), Some("domain"));
    assert_eq!(providers.rules[0].count, 321);

    backend.update_proxy_provider("sub a/1").await.unwrap();
    backend.healthcheck_proxy_provider("sub a/1").await.unwrap();
    backend.update_rule_provider("rule set/1").await.unwrap();

    // 验证 geo、DNS 查询与缓存清理。
    backend.update_geo().await.unwrap();
    let dns = backend.dns_query("example.com", "AAAA").await.unwrap();
    assert_eq!(dns.status, 0);
    assert_eq!(dns.answers.len(), 1);
    assert_eq!(dns.answers[0].record_type, 28);
    assert_eq!(dns.answers[0].ttl, 300);

    backend.flush_dns_cache().await.unwrap();
    backend.flush_fakeip_cache().await.unwrap();
}

#[tokio::test]
async fn omits_authorization_header_when_secret_is_empty() {
    let server = MockHttpServer::start(Arc::new(|req| {
        if req.headers.contains_key("authorization") {
            return MockResponse::json(400, json!({ "message": "unexpected auth header" }));
        }
        MockResponse::json(200, json!({ "version": "v0.1.1", "meta": true }))
    }))
    .await;

    let backend = RestBackend::new(RestBackendConfig::new(
        server.base_url.clone(),
        Some(String::new()),
    ))
    .unwrap();
    let version = backend.version().await.unwrap();
    assert_eq!(version.version, "v0.1.1");
}

#[tokio::test]
async fn maps_http_errors_protocol_errors_timeouts_and_unreachable() {
    let server = MockHttpServer::start(Arc::new(|req| match req.target.as_str() {
        "/version" => MockResponse::json(401, json!({ "message": "bad token" })),
        "/configs" => MockResponse::json(
            400,
            json!({ "code": "IMMUTABLE_FIELD", "message": "port cannot be patched" }),
        ),
        "/rules" => MockResponse::json(503, json!({ "message": "engine starting" })),
        "/connections" => MockResponse::text(200, "not-valid-json"),
        "/cache/dns/flush" => MockResponse::empty(204).with_delay(Duration::from_millis(300)),
        "/proxies/SlowNode/delay?url=https%3A%2F%2Fexample.com&timeout=50" => {
            // 200ms 超过默认请求超时 80ms，但在 50ms + 1000ms 延迟测试缓冲内，必须成功返回。
            MockResponse::json(200, json!({ "delay": 195 })).with_delay(Duration::from_millis(200))
        }
        _ => MockResponse::empty(404),
    }))
    .await;

    let backend = RestBackend::new(RestBackendConfig {
        base_url: server.base_url.clone(),
        secret: Some("wrong-secret".to_owned()),
        request_timeout_ms: 80,
        exit_ip_urls: Vec::new(),
    })
    .unwrap();

    assert!(matches!(
        backend.version().await,
        Err(BackendError::Unauthorized { message }) if message == "bad token"
    ));

    assert!(matches!(
        backend.general().await,
        Err(BackendError::Rejected {
            status: Some(400),
            code: Some(code),
            message,
        }) if code == "IMMUTABLE_FIELD" && message == "port cannot be patched"
    ));

    assert!(matches!(
        backend.rules().await,
        Err(BackendError::Unreachable { message }) if message == "engine starting"
    ));

    assert!(matches!(
        backend.connections_snapshot().await,
        Err(BackendError::Protocol { .. })
    ));

    assert!(matches!(
        backend.flush_dns_cache().await,
        Err(BackendError::Timeout { timeout_ms: 80 })
    ));

    let delay = backend
        .test_proxy_delay("SlowNode", "https://example.com", 50)
        .await
        .unwrap();
    assert_eq!(delay, 195);

    // 关闭端口后请求应映射为 Unreachable。
    let dead_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let dead_addr = dead_listener.local_addr().unwrap();
    drop(dead_listener);

    let dead_backend =
        RestBackend::new(RestBackendConfig::new(format!("http://{dead_addr}"), None)).unwrap();
    assert!(matches!(
        dead_backend.version().await,
        Err(BackendError::Unreachable { .. })
    ));
}

static TEMP_DIR_SEQ: AtomicU64 = AtomicU64::new(0);

struct ScopedTempDir {
    path: PathBuf,
}

impl ScopedTempDir {
    fn new(label: &str) -> Self {
        let seq = TEMP_DIR_SEQ.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "cordtui-rest-test-{label}-{}-{seq}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        Self { path }
    }
}

impl Drop for ScopedTempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

#[tokio::test]
async fn reload_config_falls_back_to_payload_on_400_permission_denied() {
    let temp_dir = ScopedTempDir::new("reload-fallback");
    let yaml_content = "mixed-port: 7890\nmode: rule\nexternal-controller: 127.0.0.1:9090\n";
    let active_path = temp_dir.path.join("active.yaml");
    fs::write(&active_path, yaml_content).unwrap();

    let server = MockHttpServer::start(Arc::new(|req| {
        if req.method == "PUT" && req.target == "/configs?force=true" {
            let body: Value = serde_json::from_str(&req.body).unwrap();
            if body.get("path").is_some() {
                return MockResponse::json(
                    400,
                    json!({ "message": "open /sandbox/outside/active.yaml: Permission Denied" }),
                );
            }
            if body.get("payload").is_some() {
                return MockResponse::empty(204);
            }
        }
        MockResponse::json(404, json!({ "message": "unexpected request" }))
    }))
    .await;

    let backend = RestBackend::new(RestBackendConfig::new(server.base_url.clone(), None)).unwrap();
    backend
        .reload_config(ConfigReloadSource::Path(active_path.clone()))
        .await
        .unwrap();

    let reqs = server.take_requests();
    assert_eq!(reqs.len(), 2);
    assert_eq!(reqs[0].method, "PUT");
    assert_eq!(reqs[0].target, "/configs?force=true");
    assert_eq!(
        serde_json::from_str::<Value>(&reqs[0].body).unwrap(),
        json!({ "path": active_path.to_str().unwrap() })
    );
    assert_eq!(reqs[1].method, "PUT");
    assert_eq!(reqs[1].target, "/configs?force=true");
    assert_eq!(
        serde_json::from_str::<Value>(&reqs[1].body).unwrap(),
        json!({ "payload": yaml_content })
    );
}

#[tokio::test]
async fn reload_config_does_not_fall_back_on_other_400_errors() {
    let temp_dir = ScopedTempDir::new("reload-no-fallback");
    let active_path = temp_dir.path.join("active.yaml");
    fs::write(&active_path, "mode: rule\n").unwrap();

    let server = MockHttpServer::start(Arc::new(|req| {
        if req.method == "PUT" && req.target == "/configs?force=true" {
            return MockResponse::json(400, json!({ "message": "invalid configuration format" }));
        }
        MockResponse::json(404, json!({ "message": "unexpected request" }))
    }))
    .await;

    let backend = RestBackend::new(RestBackendConfig::new(server.base_url.clone(), None)).unwrap();
    let err = backend
        .reload_config(ConfigReloadSource::Path(active_path))
        .await
        .unwrap_err();

    assert!(matches!(
        err,
        BackendError::Rejected {
            status: Some(400),
            message,
            ..
        } if message == "invalid configuration format"
    ));

    // 非 permission denied 的 400 错误不得触发二次 payload 回退。
    let reqs = server.take_requests();
    assert_eq!(reqs.len(), 1);
}

#[cfg(unix)]
#[tokio::test]
async fn reload_config_payload_fallback_rejects_symlink_path() {
    use std::os::unix::fs::symlink;

    let temp_dir = ScopedTempDir::new("reload-symlink");
    let secret_target = temp_dir.path.join("outside.yaml");
    fs::write(&secret_target, "mode: rule\n").unwrap();
    let link_path = temp_dir.path.join("active.yaml");
    symlink(&secret_target, &link_path).unwrap();

    let server = MockHttpServer::start(Arc::new(|req| {
        if req.method == "PUT" && req.target == "/configs?force=true" {
            return MockResponse::json(
                400,
                json!({ "message": "open active.yaml: permission denied" }),
            );
        }
        MockResponse::json(404, json!({ "message": "unexpected request" }))
    }))
    .await;

    let backend = RestBackend::new(RestBackendConfig::new(server.base_url.clone(), None)).unwrap();
    let err = backend
        .reload_config(ConfigReloadSource::Path(link_path))
        .await
        .unwrap_err();

    assert!(matches!(
        err,
        BackendError::Rejected {
            code: Some(ref code),
            ..
        } if code == "symlink_rejected"
    ));

    // 符号链接在本地即被拦截，不应发起第二次 payload 请求。
    let reqs = server.take_requests();
    assert_eq!(reqs.len(), 1);
}

#[tokio::test]
async fn probe_exit_ip_uses_local_proxy_and_falls_back_across_sources() {
    // 模拟本地 mixed-port HTTP 代理：接收绝对 URI 代理请求并按目标 URL 响应，零外网依赖。
    let proxy_server = MockHttpServer::start(Arc::new(|req| match req.target.as_str() {
        "http://geo1.example.test/geoip" => {
            MockResponse::json(503, json!({ "message": "source 1 unavailable" }))
        }
        "http://geo2.example.test/ipwho" => {
            MockResponse::json(200, json!({ "success": false, "message": "rate limited" }))
        }
        "http://geo3.example.test/ipinfo" => MockResponse::json(
            200,
            json!({
                "ip": "203.0.113.88",
                "city": "Seoul",
                "country": "KR",
                "org": "AS64512 Example Telecom"
            }),
        ),
        "http://geo4.example.test/ipwho-ok" => MockResponse::json(
            200,
            json!({
                "ip": "198.51.100.77",
                "success": true,
                "country": "Japan",
                "country_code": "jp",
                "city": "Tokyo",
                "connection": {
                    "asn": 64513,
                    "org": "Example JP Corp",
                    "isp": "Example ISP"
                }
            }),
        ),
        _ => MockResponse::json(404, json!({ "message": "unexpected proxy target" })),
    }))
    .await;

    let proxy_port: u16 = proxy_server
        .base_url
        .rsplit(':')
        .next()
        .unwrap()
        .parse()
        .unwrap();

    let controller = MockHttpServer::start(Arc::new(move |req| {
        if req.method == "GET" && req.target == "/configs" {
            return MockResponse::json(
                200,
                json!({
                    "mode": "rule",
                    "log-level": "info",
                    "mixed-port": proxy_port,
                    "allow-lan": false
                }),
            );
        }
        MockResponse::empty(404)
    }))
    .await;

    let backend = RestBackend::new(RestBackendConfig {
        base_url: controller.base_url.clone(),
        secret: None,
        request_timeout_ms: 5000,
        exit_ip_urls: vec![
            "http://geo1.example.test/geoip".to_owned(),
            "http://geo2.example.test/ipwho".to_owned(),
            "http://geo3.example.test/ipinfo".to_owned(),
        ],
    })
    .unwrap();

    let info = backend.probe_exit_ip().await.unwrap();
    assert_eq!(info.ip, "203.0.113.88");
    assert_eq!(info.country_code.as_deref(), Some("KR"));
    assert_eq!(info.flag_emoji().as_deref(), Some("🇰🇷"));
    assert_eq!(info.city.as_deref(), Some("Seoul"));
    assert_eq!(info.org.as_deref(), Some("AS64512 Example Telecom"));
    assert_eq!(info.asn.as_deref(), Some("AS64512"));

    // 强断言 3 个源依次经本地代理发起请求。
    let proxied_targets: Vec<String> = proxy_server
        .take_requests()
        .into_iter()
        .map(|r| r.target)
        .collect();
    assert_eq!(
        proxied_targets,
        vec![
            "http://geo1.example.test/geoip",
            "http://geo2.example.test/ipwho",
            "http://geo3.example.test/ipinfo",
        ]
    );

    // 验证 ipwho.is 嵌套 connection 对象宽容解析。
    let backend_ipwho = RestBackend::new(RestBackendConfig {
        base_url: controller.base_url.clone(),
        secret: None,
        request_timeout_ms: 5000,
        exit_ip_urls: vec!["http://geo4.example.test/ipwho-ok".to_owned()],
    })
    .unwrap();
    let info2 = backend_ipwho.probe_exit_ip().await.unwrap();
    assert_eq!(info2.ip, "198.51.100.77");
    assert_eq!(info2.country_code.as_deref(), Some("JP"));
    assert_eq!(info2.flag_emoji().as_deref(), Some("🇯🇵"));
    assert_eq!(info2.country.as_deref(), Some("Japan"));
    assert_eq!(info2.city.as_deref(), Some("Tokyo"));
    assert_eq!(info2.org.as_deref(), Some("Example JP Corp"));
    assert_eq!(info2.asn.as_deref(), Some("AS64513"));
}

#[tokio::test]
async fn probe_exit_ip_rejects_when_mixed_port_is_disabled() {
    let controller = MockHttpServer::start(Arc::new(|req| {
        if req.method == "GET" && req.target == "/configs" {
            return MockResponse::json(
                200,
                json!({
                    "mode": "rule",
                    "log-level": "info",
                    "mixed-port": 0
                }),
            );
        }
        MockResponse::empty(404)
    }))
    .await;

    let backend = RestBackend::new(RestBackendConfig {
        base_url: controller.base_url.clone(),
        secret: None,
        request_timeout_ms: 5000,
        exit_ip_urls: vec!["http://never-direct.example.test/geoip".to_owned()],
    })
    .unwrap();

    let err = backend.probe_exit_ip().await.unwrap_err();
    assert!(matches!(err, BackendError::Unsupported(_)));

    let probe_res = backend
        .probe_service_delay(
            &ServiceProbeTarget {
                name: "Test".into(),
                url: "http://never-direct.example.test/204".into(),
            },
            1000,
        )
        .await;
    assert!(!probe_res.ok);
    assert_eq!(probe_res.delay_ms, None);
}

#[tokio::test]
async fn probe_service_delay_measures_latency_via_proxy_and_handles_errors() {
    let proxy_server = MockHttpServer::start(Arc::new(|req| match req.target.as_str() {
        "http://svc.example.test/fast-204" => {
            MockResponse::empty(204).with_delay(Duration::from_millis(25))
        }
        "http://svc.example.test/not-found-404" => MockResponse::empty(404),
        "http://svc.example.test/error-502" => MockResponse::empty(502),
        "http://svc.example.test/slow" => {
            MockResponse::empty(204).with_delay(Duration::from_millis(250))
        }
        _ => MockResponse::empty(500),
    }))
    .await;

    let proxy_port: u16 = proxy_server
        .base_url
        .rsplit(':')
        .next()
        .unwrap()
        .parse()
        .unwrap();

    let controller = MockHttpServer::start(Arc::new(move |req| {
        if req.method == "GET" && req.target == "/configs" {
            return MockResponse::json(200, json!({ "mixed-port": proxy_port }));
        }
        MockResponse::empty(404)
    }))
    .await;

    let backend =
        RestBackend::new(RestBackendConfig::new(controller.base_url.clone(), None)).unwrap();

    let ok_res = backend
        .probe_service_delay(
            &ServiceProbeTarget {
                name: "Fast".into(),
                url: "http://svc.example.test/fast-204".into(),
            },
            1500,
        )
        .await;
    assert!(ok_res.ok);
    assert!(ok_res.delay_ms.unwrap() >= 15);

    // 404 < 500，视为链路连通。
    let r404 = backend
        .probe_service_delay(
            &ServiceProbeTarget {
                name: "Reachable404".into(),
                url: "http://svc.example.test/not-found-404".into(),
            },
            1500,
        )
        .await;
    assert!(r404.ok);
    assert!(r404.delay_ms.is_some());

    // 502 >= 500，视为探测失败。
    let r502 = backend
        .probe_service_delay(
            &ServiceProbeTarget {
                name: "BadGateway".into(),
                url: "http://svc.example.test/error-502".into(),
            },
            1500,
        )
        .await;
    assert!(!r502.ok);
    assert_eq!(r502.delay_ms, None);

    // 超过 timeout_ms 视为失败。
    let timeout_res = backend
        .probe_service_delay(
            &ServiceProbeTarget {
                name: "Slow".into(),
                url: "http://svc.example.test/slow".into(),
            },
            60,
        )
        .await;
    assert!(!timeout_res.ok);
    assert_eq!(timeout_res.delay_ms, None);

    // 确认所有 4 次探测均经由本地代理。
    assert_eq!(proxy_server.take_requests().len(), 4);
}

#[tokio::test]
async fn local_intranet_ip_returns_valid_non_loopback_ipv4_or_none() {
    let backend = RestBackend::new(RestBackendConfig::new("http://127.0.0.1:9090", None)).unwrap();
    if let Some(ip_str) = backend.local_intranet_ip().await {
        let addr: std::net::Ipv4Addr = ip_str.parse().expect("valid IPv4 address");
        assert!(!addr.is_loopback());
        assert!(!addr.is_unspecified());
    }
}
