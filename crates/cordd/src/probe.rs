//! 统一出口 IP、常用服务延迟探针与短 TTL 缓存（优先 Concord 原生探针，不可用时回退本机 mixed-port）。

use std::collections::HashMap;
use std::net::{IpAddr, UdpSocket};
use std::time::{Duration, Instant};

use cordtui_concord_ipc::IpcClient;
use cordtui_concord_ipc::types::{OutboundIpParams, ServicesParams};
use cordtui_domain::{BackendError, ExitIpInfo, ServiceProbeResult, ServiceProbeTarget};
use reqwest::{Client, Proxy, redirect};
use serde::Deserialize;
use tokio::sync::RwLock;
use tracing::debug;

const PROBE_CACHE_TTL: Duration = Duration::from_secs(60);
const EXIT_IP_PROBE_TIMEOUT_MS: u32 = 8_000;
const PROBE_USER_AGENT: &str = concat!("cordd/", env!("CARGO_PKG_VERSION"));

const DEFAULT_EXIT_IP_URLS: &[&str] = &[
    "https://api.ip.sb/geoip",
    "https://ipinfo.io/json",
    "https://ipwho.is/",
];

/// 多客户端共享的探针缓存服务，避免多终端并发打开时重复外发探测请求。
#[derive(Default)]
pub struct ProbeService {
    exit_ip_cache: RwLock<Option<(Instant, ExitIpInfo)>>,
    service_cache: RwLock<HashMap<String, (Instant, ServiceProbeResult)>>,
}

impl ProbeService {
    pub fn new() -> Self {
        Self::default()
    }

    /// 清除全部探针缓存（切换节点或重载配置后调用，使下次探测立即反映新出口）。
    pub async fn invalidate(&self) {
        *self.exit_ip_cache.write().await = None;
        self.service_cache.write().await.clear();
    }

    /// 探测当前代理出口 IP 与归属地。
    pub async fn probe_exit_ip(
        &self,
        client: Option<&IpcClient>,
        proxy_name: Option<&str>,
        mixed_port: u16,
    ) -> Result<ExitIpInfo, BackendError> {
        if let Some((at, cached)) = self.exit_ip_cache.read().await.as_ref()
            && at.elapsed() < PROBE_CACHE_TTL
        {
            return Ok(cached.clone());
        }

        // 1. 优先尝试 Concord 原生 `probe.outboundIp`
        if let Some(ipc) = client
            && let Some(proxy) = proxy_name.filter(|p| !p.is_empty())
        {
            let params = OutboundIpParams {
                proxy: proxy.to_string(),
                urls: DEFAULT_EXIT_IP_URLS
                    .iter()
                    .map(|s| (*s).to_string())
                    .collect(),
                timeout: Some(EXIT_IP_PROBE_TIMEOUT_MS),
                reuse: None,
            };
            match ipc.probe_outbound_ip(&params).await {
                Ok(resp) if resp.error.is_none() && !resp.body.trim().is_empty() => {
                    if let Some(info) = parse_exit_ip_body(&resp.body) {
                        *self.exit_ip_cache.write().await = Some((Instant::now(), info.clone()));
                        return Ok(info);
                    }
                }
                Ok(resp) => {
                    debug!(error = ?resp.error, "native probe.outboundIp returned error; trying fallback");
                }
                Err(err) => {
                    debug!(error = %err, "native probe.outboundIp unavailable; trying mixed-port fallback");
                }
            }
        }

        // 2. 回退通过本机 mixed-port 代理探测
        if mixed_port == 0 {
            return Err(BackendError::Unsupported("mixed-port is disabled"));
        }
        let http = build_proxied_client(mixed_port, u64::from(EXIT_IP_PROBE_TIMEOUT_MS), 3)?;
        let mut last_error: Option<BackendError> = None;

        for url in DEFAULT_EXIT_IP_URLS {
            match fetch_exit_ip(&http, url).await {
                Ok(info) => {
                    *self.exit_ip_cache.write().await = Some((Instant::now(), info.clone()));
                    return Ok(info);
                }
                Err(err) => {
                    debug!(url, error = %err, "fallback exit ip probe source failed");
                    last_error = Some(err);
                }
            }
        }

        Err(last_error.unwrap_or(BackendError::Unsupported("exit ip probe")))
    }

    /// 探测单个常用服务连通性与延迟。
    pub async fn probe_service_delay(
        &self,
        client: Option<&IpcClient>,
        proxy_name: Option<&str>,
        mixed_port: u16,
        target: &ServiceProbeTarget,
        timeout_ms: u32,
    ) -> ServiceProbeResult {
        let cache_key = format!("{}|{}", target.name, target.url);
        if let Some((at, cached)) = self.service_cache.read().await.get(&cache_key)
            && at.elapsed() < PROBE_CACHE_TTL
        {
            return cached.clone();
        }

        // 1. 优先尝试 Concord 原生 `probe.services`
        if let Some(ipc) = client
            && let Some(proxy) = proxy_name.filter(|p| !p.is_empty())
        {
            let params = ServicesParams {
                proxy: proxy.to_string(),
                names: vec![target.name.clone()],
                timeout: Some(timeout_ms.max(1000)),
            };
            if let Ok(list) = ipc.probe_services(&params).await
                && let Some(item) = list.items.into_iter().next()
                && item.delay > 0
            {
                let status_lower = item.status.to_ascii_lowercase();
                let ok = !status_lower.contains("fail")
                    && !status_lower.contains("error")
                    && !status_lower.contains("block");
                let result = ServiceProbeResult {
                    name: target.name.clone(),
                    url: target.url.clone(),
                    delay_ms: u32::try_from(item.delay).ok(),
                    ok,
                };
                self.service_cache
                    .write()
                    .await
                    .insert(cache_key, (Instant::now(), result.clone()));
                return result;
            }
        }

        // 2. 回退通过本机 mixed-port 直发 HTTP 探测
        let result = probe_service_via_mixed_port(mixed_port, target, timeout_ms).await;
        if result.ok {
            self.service_cache
                .write()
                .await
                .insert(cache_key, (Instant::now(), result.clone()));
        }
        result
    }
}

/// 探测宿主机内网 IPv4（通过 UDP `connect` 读取内核路由选源，无实际发包）。
pub fn detect_local_intranet_ip() -> Option<String> {
    let socket = UdpSocket::bind("0.0.0.0:0").ok()?;
    socket.connect("192.0.2.1:80").ok()?;
    match socket.local_addr().ok()?.ip() {
        IpAddr::V4(ip) if !ip.is_loopback() && !ip.is_unspecified() => Some(ip.to_string()),
        _ => None,
    }
}

async fn probe_service_via_mixed_port(
    mixed_port: u16,
    target: &ServiceProbeTarget,
    timeout_ms: u32,
) -> ServiceProbeResult {
    let failed = ServiceProbeResult {
        name: target.name.clone(),
        url: target.url.clone(),
        delay_ms: None,
        ok: false,
    };
    if timeout_ms == 0 || mixed_port == 0 {
        return failed;
    }
    let Ok(client) = build_proxied_client(mixed_port, u64::from(timeout_ms), 2) else {
        return failed;
    };

    let started = Instant::now();
    match client.get(&target.url).send().await {
        Ok(resp) if resp.status().as_u16() < 500 => {
            let elapsed_ms = u32::try_from(started.elapsed().as_millis()).unwrap_or(u32::MAX);
            ServiceProbeResult {
                name: target.name.clone(),
                url: target.url.clone(),
                delay_ms: Some(elapsed_ms),
                ok: true,
            }
        }
        _ => failed,
    }
}

fn build_proxied_client(
    mixed_port: u16,
    timeout_ms: u64,
    max_redirects: usize,
) -> Result<Client, BackendError> {
    let proxy_url = format!("http://127.0.0.1:{mixed_port}");
    let proxy = Proxy::all(&proxy_url)
        .map_err(|err| BackendError::Internal {
            message: format!("failed to construct local proxy configuration: {err}"),
        })?
        .no_proxy(None);

    Client::builder()
        .proxy(proxy)
        .timeout(Duration::from_millis(timeout_ms))
        .redirect(redirect::Policy::limited(max_redirects))
        .user_agent(PROBE_USER_AGENT)
        .build()
        .map_err(|err| BackendError::Internal {
            message: format!("failed to build proxied HTTP client: {err}"),
        })
}

async fn fetch_exit_ip(client: &Client, url: &str) -> Result<ExitIpInfo, BackendError> {
    let resp = client.get(url).send().await.map_err(|err| {
        if err.is_timeout() {
            BackendError::Timeout {
                timeout_ms: u64::from(EXIT_IP_PROBE_TIMEOUT_MS),
            }
        } else {
            BackendError::Unreachable {
                message: err.to_string(),
            }
        }
    })?;
    if !resp.status().is_success() {
        return Err(BackendError::Rejected {
            status: Some(resp.status().as_u16()),
            code: None,
            message: format!("exit ip probe returned HTTP {}", resp.status()),
        });
    }
    let body = resp.text().await.map_err(|err| BackendError::Protocol {
        message: err.to_string(),
    })?;
    parse_exit_ip_body(&body).ok_or_else(|| BackendError::Protocol {
        message: "unrecognized exit ip probe payload".to_string(),
    })
}

#[derive(Deserialize)]
struct RawExitIpPayload {
    ip: Option<String>,
    query: Option<String>,
    country_code: Option<String>,
    country: Option<String>,
    city: Option<String>,
    organization: Option<String>,
    org: Option<String>,
    isp: Option<String>,
    asn: Option<serde_json::Value>,
    asn_organization: Option<String>,
}

/// 解析常见 GeoIP JSON 或纯文本 IP 响应。
pub fn parse_exit_ip_body(body: &str) -> Option<ExitIpInfo> {
    let trimmed = body.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Ok(raw) = serde_json::from_str::<RawExitIpPayload>(trimmed) {
        let ip = raw.ip.or(raw.query)?.trim().to_string();
        if ip.is_empty() {
            return None;
        }
        let asn = raw.asn.and_then(|val| match val {
            serde_json::Value::String(s) if !s.trim().is_empty() => Some(s),
            serde_json::Value::Number(n) => Some(format!("AS{n}")),
            _ => None,
        });
        let org = raw
            .organization
            .or(raw.asn_organization)
            .or(raw.org)
            .or(raw.isp);
        return Some(ExitIpInfo {
            ip,
            country_code: raw.country_code.filter(|s| !s.is_empty()),
            country: raw.country.filter(|s| !s.is_empty()),
            city: raw.city.filter(|s| !s.is_empty()),
            org: org.filter(|s| !s.is_empty()),
            asn,
        });
    }

    // 纯文本 IP 兜底
    if trimmed.parse::<IpAddr>().is_ok() {
        return Some(ExitIpInfo {
            ip: trimmed.to_string(),
            ..ExitIpInfo::default()
        });
    }
    None
}
