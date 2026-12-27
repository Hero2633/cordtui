//! 统一出口 IP、常用服务延迟探针与短 TTL 缓存（有 mixed-port 时使用实际分流路径）。

use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, UdpSocket};
use std::time::{Duration, Instant};

use cordtui_concord_ipc::IpcClient;
use cordtui_concord_ipc::types::{OutboundIpParams, ServicesParams};
use cordtui_domain::{BackendError, ExitIpInfo, ServiceProbeResult, ServiceProbeTarget};
use reqwest::{Client, Proxy, redirect};
use serde::Deserialize;
use tokio::sync::RwLock;
use tracing::debug;

const PROBE_CACHE_TTL: Duration = Duration::from_secs(60);
const EXIT_IP_PROBE_TIMEOUT_MS: u32 = 3_000;
const PROBE_USER_AGENT: &str = concat!("cordd/", env!("CARGO_PKG_VERSION"));

const DEFAULT_EXIT_IP_URLS: &[&str] = &[
    "https://api.ip.sb/geoip",
    "https://ipinfo.io/json",
    "https://ipwho.is/",
];

/// 多客户端共享的探针缓存服务，避免多终端并发打开时重复外发探测请求。
#[derive(Default)]
pub struct ProbeService {
    cache: RwLock<ProbeCache>,
}

#[derive(Default)]
struct ProbeCache {
    generation: u64,
    exit_ip: Option<(Instant, ExitIpInfo)>,
    services: HashMap<String, (Instant, ServiceProbeResult)>,
}

impl ProbeService {
    pub fn new() -> Self {
        Self::default()
    }

    /// 清除全部探针缓存（切换节点或重载配置后调用，使下次探测立即反映新出口）。
    pub async fn invalidate(&self) {
        let mut cache = self.cache.write().await;
        cache.generation = cache.generation.wrapping_add(1);
        cache.exit_ip = None;
        cache.services.clear();
    }

    /// 探测当前代理出口 IP 与归属地。
    pub async fn probe_exit_ip(
        &self,
        client: Option<&IpcClient>,
        proxy_name: Option<&str>,
        mixed_port: u16,
    ) -> Result<ExitIpInfo, BackendError> {
        let cache = self.cache.read().await;
        if let Some((at, cached)) = cache.exit_ip.as_ref()
            && at.elapsed() < PROBE_CACHE_TTL
        {
            return Ok(cached.clone());
        }

        let generation = cache.generation;
        drop(cache);
        let info = Self::fetch_exit_ip(client, proxy_name, mixed_port).await?;
        let mut cache = self.cache.write().await;
        // 节点或模式切换时，旧请求可以结束，但不能覆盖新路由的缓存。
        if generation == cache.generation {
            cache.exit_ip = Some((Instant::now(), info.clone()));
        }
        Ok(info)
    }

    async fn fetch_exit_ip(
        client: Option<&IpcClient>,
        proxy_name: Option<&str>,
        mixed_port: u16,
    ) -> Result<ExitIpInfo, BackendError> {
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
                Ok(info) => return Ok(info),
                Err(err) => {
                    debug!(url, error = %err, "fallback exit ip probe source failed");
                    last_error = Some(err);
                }
            }
        }

        Err(last_error.unwrap_or(BackendError::Unsupported("exit ip probe")))
    }

    /// 使用缓存探测单个常用服务，供自动刷新复用。
    pub async fn probe_service_delay(
        &self,
        client: Option<&IpcClient>,
        proxy_name: Option<&str>,
        mixed_port: u16,
        target: &ServiceProbeTarget,
        timeout_ms: u32,
    ) -> ServiceProbeResult {
        let cache_key = format!("{}|{}", target.name, target.url);
        let cache = self.cache.read().await;
        if let Some((at, cached)) = cache.services.get(&cache_key)
            && at.elapsed() < PROBE_CACHE_TTL
        {
            return cached.clone();
        }

        self.run_service_probe(client, proxy_name, mixed_port, target, timeout_ms)
            .await
    }

    /// 手动测速绕过缓存，确保每次用户操作都产生实际的新探测。
    pub async fn refresh_service_delay(
        &self,
        client: Option<&IpcClient>,
        proxy_name: Option<&str>,
        mixed_port: u16,
        target: &ServiceProbeTarget,
        timeout_ms: u32,
    ) -> ServiceProbeResult {
        self.run_service_probe(client, proxy_name, mixed_port, target, timeout_ms)
            .await
    }

    async fn run_service_probe(
        &self,
        client: Option<&IpcClient>,
        proxy_name: Option<&str>,
        mixed_port: u16,
        target: &ServiceProbeTarget,
        timeout_ms: u32,
    ) -> ServiceProbeResult {
        let cache_key = format!("{}|{}", target.name, target.url);
        let cache = self.cache.read().await;
        let generation = cache.generation;
        drop(cache);
        let result =
            Self::fetch_service_delay(client, proxy_name, mixed_port, target, timeout_ms).await;
        let mut cache = self.cache.write().await;
        if result.ok && generation == cache.generation {
            cache
                .services
                .insert(cache_key, (Instant::now(), result.clone()));
        }
        result
    }

    async fn fetch_service_delay(
        client: Option<&IpcClient>,
        proxy_name: Option<&str>,
        mixed_port: u16,
        target: &ServiceProbeTarget,
        timeout_ms: u32,
    ) -> ServiceProbeResult {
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
                return result;
            }
        }

        // 2. 回退通过本机 mixed-port 直发 HTTP 探测
        probe_service_via_mixed_port(mixed_port, target, timeout_ms).await
    }
}

fn default_gateway(routes: &str) -> Option<Ipv4Addr> {
    routes
        .lines()
        .filter_map(|line| {
            let mut columns = line.split_whitespace();
            let destination = columns.nth(1)?;
            let gateway = u32::from_str_radix(columns.next()?, 16).ok()?;
            let flags = u32::from_str_radix(columns.next()?, 16).ok()?;
            let metric = columns.nth(2)?.parse::<u32>().ok()?;
            let mask = columns.next()?;
            (destination == "00000000" && mask == "00000000" && flags & 3 == 3 && gateway != 0)
                .then_some((metric, Ipv4Addr::from(gateway.to_ne_bytes())))
        })
        .min_by_key(|(metric, _)| *metric)
        .map(|(_, ip)| ip)
}

/// 查询直连网关的选源地址，避免外网目标被 TUN 的策略路由接管。UDP connect 不发送数据。
pub fn detect_local_intranet_ip() -> Option<String> {
    let gateway = std::fs::read_to_string("/proc/net/route")
        .ok()
        .and_then(|routes| default_gateway(&routes));
    gateway
        .into_iter()
        .chain([Ipv4Addr::new(192, 0, 2, 1)])
        .find_map(|target| {
            let socket = UdpSocket::bind("0.0.0.0:0").ok()?;
            socket.connect((target, 80)).ok()?;
            let IpAddr::V4(ip) = socket.local_addr().ok()?.ip() else {
                return None;
            };
            (!ip.is_loopback()
                && !ip.is_unspecified()
                && !matches!(ip.octets(), [198, 18 | 19, _, _]))
            .then(|| ip.to_string())
        })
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
    connection: Option<NetworkInfo>,
}

#[derive(Default, Deserialize)]
struct NetworkInfo {
    org: Option<String>,
    asn: Option<serde_json::Value>,
}

/// 解析常见 GeoIP JSON 或纯文本 IP 响应。
pub fn parse_exit_ip_body(body: &str) -> Option<ExitIpInfo> {
    let trimmed = body.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Ok(raw) = serde_json::from_str::<RawExitIpPayload>(trimmed) {
        let ip = raw
            .ip
            .or(raw.query)?
            .trim()
            .parse::<IpAddr>()
            .ok()?
            .to_string();
        let network = raw.connection.unwrap_or_default();
        let code = |value: &str| {
            let value = value.trim();
            (value.len() == 2 && value.bytes().all(|b| b.is_ascii_alphabetic()))
                .then(|| value.to_ascii_uppercase())
        };
        let country_code = raw
            .country_code
            .as_deref()
            .and_then(code)
            .or_else(|| raw.country.as_deref().and_then(code));
        let asn = raw.asn.or(network.asn).and_then(|val| match val {
            serde_json::Value::String(s) if !s.trim().is_empty() => Some(s),
            serde_json::Value::Number(n) => Some(format!("AS{n}")),
            _ => None,
        });
        let org = raw
            .organization
            .or(raw.asn_organization)
            .or(raw.org)
            .or(network.org)
            .or(raw.isp);
        return Some(ExitIpInfo {
            ip,
            country_code,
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gateway_requires_an_up_default_route_and_prefers_lower_metric() {
        let gw = u32::from_ne_bytes([192, 0, 2, 1]);
        let routes = format!(
            "tun0 00000000 00000000 0001 0 0 0 00000000
            eth0 00000000 01000000 0003 0 0 200 00000000
            eth1 00000000 01000000 0002 0 0 1 00000000
            eth2 00000000 01000000 0003 0 0 1 00000080
            eth3 00000000 {gw:08X} 0003 0 0 10 00000000"
        );
        assert_eq!(default_gateway(&routes), Some(Ipv4Addr::new(192, 0, 2, 1)));
        assert_eq!(default_gateway("broken"), None);
    }

    #[test]
    fn alternate_geoip_providers_keep_ip_and_country_together() {
        let v6 =
            parse_exit_ip_body(r#"{"ip":"2001:db8::1","country":"jp","org":"Example"}"#).unwrap();
        assert_eq!(v6.country_code.as_deref(), Some("JP"));
        assert_eq!(v6.ip, "2001:db8::1");
        let v4 = parse_exit_ip_body(r#"{"ip":"192.0.2.2","country":"Japan","country_code":"jp","connection":{"asn":64512,"org":"Example"}}"#).unwrap();
        assert_eq!(v4.org.as_deref(), Some("Example"));
        assert_eq!(v4.asn.as_deref(), Some("AS64512"));
        assert_eq!(v4.country_code.as_deref(), Some("JP"));
        assert!(parse_exit_ip_body(r#"{"ip":"unknown","country":"US"}"#).is_none());
    }

    #[tokio::test]
    async fn manual_service_probe_bypasses_the_automatic_probe_cache() {
        let probes = ProbeService::new();
        let target = ServiceProbeTarget {
            name: "Example".into(),
            url: "https://example.com/health".into(),
        };
        let cached = ServiceProbeResult {
            name: target.name.clone(),
            url: target.url.clone(),
            delay_ms: Some(42),
            ok: true,
        };
        probes.cache.write().await.services.insert(
            format!("{}|{}", target.name, target.url),
            (Instant::now(), cached.clone()),
        );

        assert_eq!(
            probes
                .probe_service_delay(None, None, 0, &target, 1000)
                .await,
            cached
        );
        let refreshed = probes
            .refresh_service_delay(None, None, 0, &target, 1000)
            .await;
        assert_eq!(refreshed.delay_ms, None);
        assert!(!refreshed.ok);
    }

    #[tokio::test]
    async fn invalidating_a_route_drops_cached_exit() {
        let probes = ProbeService::new();
        let info = parse_exit_ip_body("192.0.2.9").unwrap();
        probes.cache.write().await.exit_ip = Some((Instant::now(), info.clone()));
        assert_eq!(probes.probe_exit_ip(None, None, 0).await.unwrap(), info);
        probes.invalidate().await;
        assert!(probes.probe_exit_ip(None, None, 0).await.is_err());
    }
}
