//! 路线 1 后端实现：对接 Concord 独立模式下的 REST 与 WebSocket 控制器。
//! 协议契约见 `docs/concord-protocol.md`（第一节）。

mod dto;
mod ws;

use std::collections::HashMap;
use std::fmt::Write as _;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::time::Duration;

use async_trait::async_trait;
use cordtui_domain::{
    BackendCapabilities, BackendError, ConfigReloadSource, ConnectionSnapshot, CoreBackend,
    CoreVersion, DnsQueryResult, GeneralConfig, GeneralPatch, LogEntry, LogLevel, MemorySample,
    ProviderCatalog, ProxyCatalog, RuleItem, StreamSubscription, TrafficSample,
};
use reqwest::header::{AUTHORIZATION, HeaderMap, HeaderValue};
use reqwest::{Client, Method, Response, Url};
use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::dto::{
    ConnectionSnapshotDto, DnsQueryResponseDto, ErrorBodyDto, GeneralConfigDto, GeneralPatchDto,
    LogEntryDto, MemorySampleDto, ProvidersResponseDto, ProxiesResponseDto, ProxyDelayDto,
    ReloadConfigPathDto, ReloadConfigPayloadDto, RulesResponseDto, SelectProxyDto,
    TrafficSampleDto, VersionDto,
};
use crate::ws::spawn_ws_stream;

const DEFAULT_REQUEST_TIMEOUT_MS: u64 = 10_000;
const DELAY_TEST_TIMEOUT_BUFFER_MS: u64 = 1_000;
const MAX_RELOAD_CONFIG_BYTES: u64 = 32 * 1024 * 1024;

/// REST 后端连接配置。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RestBackendConfig {
    pub base_url: String,
    pub secret: Option<String>,
    pub request_timeout_ms: u64,
}

impl RestBackendConfig {
    pub fn new(base_url: impl Into<String>, secret: Option<String>) -> Self {
        Self {
            base_url: base_url.into(),
            secret,
            request_timeout_ms: DEFAULT_REQUEST_TIMEOUT_MS,
        }
    }
}

/// 基于 Concord REST/WebSocket 接口实现的 `CoreBackend`。
#[derive(Debug, Clone)]
pub struct RestBackend {
    client: Client,
    base_url: String,
    secret: Option<String>,
    request_timeout_ms: u64,
}

impl RestBackend {
    pub fn new(config: RestBackendConfig) -> Result<Self, BackendError> {
        let base_url = normalize_base_url(&config.base_url)?;
        let secret = config.secret.filter(|s| !s.is_empty());
        let request_timeout_ms = if config.request_timeout_ms == 0 {
            DEFAULT_REQUEST_TIMEOUT_MS
        } else {
            config.request_timeout_ms
        };

        let mut default_headers = HeaderMap::new();
        if let Some(token) = secret.as_deref() {
            let value = HeaderValue::from_str(&format!("Bearer {token}")).map_err(|err| {
                BackendError::Internal {
                    message: format!("invalid authorization secret: {err}"),
                }
            })?;
            default_headers.insert(AUTHORIZATION, value);
        }

        // 禁用环境变量代理，防止本机控制器请求被误路由到正在管理的代理端口。
        let client = Client::builder()
            .default_headers(default_headers)
            .timeout(Duration::from_millis(request_timeout_ms))
            .no_proxy()
            .build()
            .map_err(|err| BackendError::Internal {
                message: format!("failed to construct HTTP client: {err}"),
            })?;

        Ok(Self {
            client,
            base_url,
            secret,
            request_timeout_ms,
        })
    }

    fn endpoint_url(&self, path_and_query: &str) -> String {
        format!("{}{path_and_query}", self.base_url)
    }

    async fn send_request(
        &self,
        method: Method,
        path_and_query: &str,
        timeout_override_ms: Option<u64>,
    ) -> Result<Response, BackendError> {
        let timeout_ms = timeout_override_ms.unwrap_or(self.request_timeout_ms);
        let mut req = self
            .client
            .request(method, self.endpoint_url(path_and_query));
        if let Some(ms) = timeout_override_ms {
            req = req.timeout(Duration::from_millis(ms));
        }

        let response = req
            .send()
            .await
            .map_err(|err| map_transport_error(err, timeout_ms))?;
        ensure_success(response).await
    }

    async fn send_json<B: Serialize>(
        &self,
        method: Method,
        path_and_query: &str,
        body: &B,
    ) -> Result<Response, BackendError> {
        let response = self
            .client
            .request(method, self.endpoint_url(path_and_query))
            .json(body)
            .send()
            .await
            .map_err(|err| map_transport_error(err, self.request_timeout_ms))?;
        ensure_success(response).await
    }

    async fn get_json<T: DeserializeOwned>(
        &self,
        path_and_query: &str,
        timeout_override_ms: Option<u64>,
    ) -> Result<T, BackendError> {
        let timeout_ms = timeout_override_ms.unwrap_or(self.request_timeout_ms);
        let response = self
            .send_request(Method::GET, path_and_query, timeout_override_ms)
            .await?;
        decode_json(response, path_and_query, timeout_ms).await
    }
}

fn normalize_base_url(raw: &str) -> Result<String, BackendError> {
    let trimmed = raw.trim().trim_end_matches('/');
    let parsed = Url::parse(trimmed).map_err(|err| BackendError::Internal {
        message: format!("invalid controller base_url: {err}"),
    })?;

    if !matches!(parsed.scheme(), "http" | "https")
        || parsed.host_str().is_none()
        || parsed.query().is_some()
        || parsed.fragment().is_some()
    {
        return Err(BackendError::Internal {
            message: format!("controller base_url must be a valid http(s) origin/path: {raw}"),
        });
    }

    Ok(trimmed.to_owned())
}

/// RFC 3986 unreserved 百分号编码，用于安全拼接代理名、分组名及查询参数。
pub(crate) fn percent_encode(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for byte in input.bytes() {
        if matches!(
            byte,
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~'
        ) {
            out.push(char::from(byte));
        } else {
            let _ = write!(out, "%{byte:02X}");
        }
    }
    out
}

fn map_transport_error(err: reqwest::Error, timeout_ms: u64) -> BackendError {
    if err.is_timeout() {
        BackendError::Timeout { timeout_ms }
    } else {
        BackendError::Unreachable {
            message: err.to_string(),
        }
    }
}

async fn ensure_success(response: Response) -> Result<Response, BackendError> {
    let status = response.status();
    if status.is_success() {
        return Ok(response);
    }

    let status_code = status.as_u16();
    let body = response.text().await.unwrap_or_default();
    let (code, parsed_message) = serde_json::from_str::<ErrorBodyDto>(&body)
        .ok()
        .map(ErrorBodyDto::into_parts)
        .unwrap_or((None, None));

    let message = parsed_message
        .or_else(|| {
            let trimmed = body.trim();
            (!trimmed.is_empty()).then(|| trimmed.to_owned())
        })
        .unwrap_or_else(|| status.canonical_reason().unwrap_or("HTTP error").to_owned());

    Err(BackendError::from_http_status(status_code, code, message))
}

async fn decode_json<T: DeserializeOwned>(
    response: Response,
    endpoint: &str,
    timeout_ms: u64,
) -> Result<T, BackendError> {
    let bytes = response.bytes().await.map_err(|err| {
        if err.is_timeout() {
            BackendError::Timeout { timeout_ms }
        } else {
            BackendError::Protocol {
                message: format!("failed to read response body for {endpoint}: {err}"),
            }
        }
    })?;
    serde_json::from_slice(&bytes).map_err(|err| BackendError::Protocol {
        message: format!("failed to decode JSON for {endpoint}: {err}"),
    })
}

#[async_trait]
impl CoreBackend for RestBackend {
    fn capabilities(&self) -> BackendCapabilities {
        BackendCapabilities::rest_standalone()
    }

    async fn version(&self) -> Result<CoreVersion, BackendError> {
        let dto: VersionDto = self.get_json("/version", None).await?;
        Ok(dto.into())
    }

    async fn general(&self) -> Result<GeneralConfig, BackendError> {
        let dto: GeneralConfigDto = self.get_json("/configs", None).await?;
        Ok(dto.into())
    }

    async fn patch_general(&self, patch: GeneralPatch) -> Result<(), BackendError> {
        let dto = GeneralPatchDto::from(patch);
        let _ = self.send_json(Method::PATCH, "/configs", &dto).await?;
        Ok(())
    }

    async fn reload_config(&self, source: ConfigReloadSource) -> Result<(), BackendError> {
        match source {
            ConfigReloadSource::Path(path) => {
                let path_str = path.to_str().ok_or_else(|| BackendError::Internal {
                    message: "reload config path is not valid UTF-8".to_owned(),
                })?;
                let body = ReloadConfigPathDto { path: path_str };
                match self
                    .send_json(Method::PUT, "/configs?force=true", &body)
                    .await
                {
                    Ok(_) => Ok(()),
                    Err(err) if is_path_sandbox_permission_denied(&err) => {
                        // Concord 独立模式要求 PUT /configs 的 path 位于其 -d 目录内；
                        // 若 active.yaml 与 -d 分离触发 400 permission denied，则自动读取本地文件回退为 payload 热重载。
                        tracing::warn!(
                            status = 400,
                            "PUT /configs rejected path with permission denied; falling back to inline payload reload"
                        );
                        let payload = read_reload_file_no_symlink(path).await?;
                        let fallback_body = ReloadConfigPayloadDto { payload: &payload };
                        let _ = self
                            .send_json(Method::PUT, "/configs?force=true", &fallback_body)
                            .await?;
                        Ok(())
                    }
                    Err(err) => Err(err),
                }
            }
            ConfigReloadSource::Payload(payload) => {
                let body = ReloadConfigPayloadDto { payload: &payload };
                let _ = self
                    .send_json(Method::PUT, "/configs?force=true", &body)
                    .await?;
                Ok(())
            }
        }
    }

    async fn proxies(&self) -> Result<ProxyCatalog, BackendError> {
        let dto: ProxiesResponseDto = self.get_json("/proxies", None).await?;
        Ok(dto.into())
    }

    async fn select_proxy(&self, group: &str, proxy: &str) -> Result<(), BackendError> {
        let path = format!("/proxies/{}", percent_encode(group));
        let body = SelectProxyDto { name: proxy };
        let _ = self.send_json(Method::PUT, &path, &body).await?;
        Ok(())
    }

    async fn unfix_proxy(&self, group: &str) -> Result<(), BackendError> {
        let path = format!("/proxies/{}", percent_encode(group));
        let _ = self.send_request(Method::DELETE, &path, None).await?;
        Ok(())
    }

    async fn test_proxy_delay(
        &self,
        proxy: &str,
        url: &str,
        timeout_ms: u32,
    ) -> Result<u32, BackendError> {
        let path = format!(
            "/proxies/{}/delay?url={}&timeout={timeout_ms}",
            percent_encode(proxy),
            percent_encode(url)
        );
        let http_timeout_ms = u64::from(timeout_ms).saturating_add(DELAY_TEST_TIMEOUT_BUFFER_MS);
        let dto: ProxyDelayDto = self.get_json(&path, Some(http_timeout_ms)).await?;
        Ok(dto.delay)
    }

    async fn test_group_delay(
        &self,
        group: &str,
        url: &str,
        timeout_ms: u32,
    ) -> Result<HashMap<String, u32>, BackendError> {
        let path = format!(
            "/group/{}/delay?url={}&timeout={timeout_ms}",
            percent_encode(group),
            percent_encode(url)
        );
        let http_timeout_ms = u64::from(timeout_ms).saturating_add(DELAY_TEST_TIMEOUT_BUFFER_MS);
        let raw: HashMap<String, serde_json::Value> =
            self.get_json(&path, Some(http_timeout_ms)).await?;

        let mut delays = HashMap::with_capacity(raw.len());
        for (name, value) in raw {
            if let Some(ms) = value.as_u64().and_then(|v| u32::try_from(v).ok()) {
                delays.insert(name, ms);
            }
        }
        Ok(delays)
    }

    async fn connections_snapshot(&self) -> Result<ConnectionSnapshot, BackendError> {
        let dto: ConnectionSnapshotDto = self.get_json("/connections", None).await?;
        Ok(dto.into())
    }

    async fn close_connection(&self, id: &str) -> Result<(), BackendError> {
        let path = format!("/connections/{}", percent_encode(id));
        let _ = self.send_request(Method::DELETE, &path, None).await?;
        Ok(())
    }

    async fn close_all_connections(&self) -> Result<(), BackendError> {
        let _ = self
            .send_request(Method::DELETE, "/connections", None)
            .await?;
        Ok(())
    }

    async fn rules(&self) -> Result<Vec<RuleItem>, BackendError> {
        let dto: RulesResponseDto = self.get_json("/rules", None).await?;
        Ok(dto.into())
    }

    async fn set_rules_disabled(&self, toggles: HashMap<usize, bool>) -> Result<(), BackendError> {
        let body: HashMap<String, bool> = toggles
            .into_iter()
            .map(|(index, disabled)| (index.to_string(), disabled))
            .collect();
        let _ = self
            .send_json(Method::PATCH, "/rules/disable", &body)
            .await?;
        Ok(())
    }

    async fn providers(&self) -> Result<ProviderCatalog, BackendError> {
        let (proxy_dto, rule_dto): (ProvidersResponseDto, ProvidersResponseDto) = tokio::try_join!(
            self.get_json("/providers/proxies", None),
            self.get_json("/providers/rules", None)
        )?;
        Ok(ProviderCatalog {
            proxies: proxy_dto.into_items(false),
            rules: rule_dto.into_items(true),
        })
    }

    async fn update_proxy_provider(&self, name: &str) -> Result<(), BackendError> {
        let path = format!("/providers/proxies/{}", percent_encode(name));
        let _ = self.send_request(Method::PUT, &path, None).await?;
        Ok(())
    }

    async fn healthcheck_proxy_provider(&self, name: &str) -> Result<(), BackendError> {
        let path = format!("/providers/proxies/{}/healthcheck", percent_encode(name));
        let _ = self.send_request(Method::GET, &path, None).await?;
        Ok(())
    }

    async fn update_rule_provider(&self, name: &str) -> Result<(), BackendError> {
        let path = format!("/providers/rules/{}", percent_encode(name));
        let _ = self.send_request(Method::PUT, &path, None).await?;
        Ok(())
    }

    async fn update_geo(&self) -> Result<(), BackendError> {
        let _ = self
            .send_request(Method::POST, "/configs/geo", None)
            .await?;
        Ok(())
    }

    async fn dns_query(
        &self,
        name: &str,
        record_type: &str,
    ) -> Result<DnsQueryResult, BackendError> {
        let path = format!(
            "/dns/query?name={}&type={}",
            percent_encode(name),
            percent_encode(record_type)
        );
        let dto: DnsQueryResponseDto = self.get_json(&path, None).await?;
        Ok(dto.into())
    }

    async fn flush_dns_cache(&self) -> Result<(), BackendError> {
        let _ = self
            .send_request(Method::POST, "/cache/dns/flush", None)
            .await?;
        Ok(())
    }

    async fn flush_fakeip_cache(&self) -> Result<(), BackendError> {
        let _ = self
            .send_request(Method::POST, "/cache/fakeip/flush", None)
            .await?;
        Ok(())
    }

    async fn subscribe_traffic(&self) -> Result<StreamSubscription<TrafficSample>, BackendError> {
        spawn_ws_stream::<TrafficSampleDto, TrafficSample>(
            self.base_url.clone(),
            "/traffic".to_owned(),
            self.secret.clone(),
        )
    }

    async fn subscribe_memory(&self) -> Result<StreamSubscription<MemorySample>, BackendError> {
        spawn_ws_stream::<MemorySampleDto, MemorySample>(
            self.base_url.clone(),
            "/memory".to_owned(),
            self.secret.clone(),
        )
    }

    async fn subscribe_connections(
        &self,
    ) -> Result<StreamSubscription<ConnectionSnapshot>, BackendError> {
        spawn_ws_stream::<ConnectionSnapshotDto, ConnectionSnapshot>(
            self.base_url.clone(),
            "/connections".to_owned(),
            self.secret.clone(),
        )
    }

    async fn subscribe_logs(
        &self,
        level: LogLevel,
    ) -> Result<StreamSubscription<LogEntry>, BackendError> {
        let path = format!("/logs?level={}", percent_encode(level.as_str()));
        spawn_ws_stream::<LogEntryDto, LogEntry>(self.base_url.clone(), path, self.secret.clone())
    }
}

fn is_path_sandbox_permission_denied(err: &BackendError) -> bool {
    matches!(
        err,
        BackendError::Rejected {
            status: Some(400),
            message,
            ..
        } if message.to_ascii_lowercase().contains("permission denied")
    )
}

async fn read_reload_file_no_symlink(path: PathBuf) -> Result<String, BackendError> {
    tokio::task::spawn_blocking(move || read_reload_file_no_symlink_sync(&path))
        .await
        .map_err(|err| BackendError::Internal {
            message: format!("reload config read task panicked: {err}"),
        })?
}

fn read_reload_file_no_symlink_sync(path: &Path) -> Result<String, BackendError> {
    let meta = std::fs::symlink_metadata(path).map_err(|err| BackendError::Internal {
        message: format!(
            "failed to inspect reload config '{}' for payload fallback: {err}",
            path.display()
        ),
    })?;

    if meta.file_type().is_symlink() {
        return Err(BackendError::Rejected {
            status: None,
            code: Some("symlink_rejected".to_owned()),
            message: format!(
                "refusing to follow symlink at '{}' during payload fallback",
                path.display()
            ),
        });
    }

    if !meta.is_file() {
        return Err(BackendError::Internal {
            message: format!(
                "reload config '{}' is not a regular file for payload fallback",
                path.display()
            ),
        });
    }

    if meta.len() > MAX_RELOAD_CONFIG_BYTES {
        return Err(BackendError::Internal {
            message: format!(
                "reload config '{}' exceeds {MAX_RELOAD_CONFIG_BYTES} byte limit",
                path.display()
            ),
        });
    }

    let file = std::fs::File::open(path).map_err(|err| BackendError::Internal {
        message: format!(
            "failed to open reload config '{}' for payload fallback: {err}",
            path.display()
        ),
    })?;

    let opened_meta = file.metadata().map_err(|err| BackendError::Internal {
        message: format!(
            "failed to stat opened reload config '{}' for payload fallback: {err}",
            path.display()
        ),
    })?;
    if !opened_meta.is_file() {
        return Err(BackendError::Internal {
            message: format!(
                "reload config '{}' is not a regular file for payload fallback",
                path.display()
            ),
        });
    }

    let mut content = String::new();
    file.take(MAX_RELOAD_CONFIG_BYTES.saturating_add(1))
        .read_to_string(&mut content)
        .map_err(|err| BackendError::Internal {
            message: format!(
                "failed to read reload config '{}' for payload fallback: {err}",
                path.display()
            ),
        })?;

    if content.len() as u64 > MAX_RELOAD_CONFIG_BYTES {
        return Err(BackendError::Internal {
            message: format!(
                "reload config '{}' exceeds {MAX_RELOAD_CONFIG_BYTES} byte limit",
                path.display()
            ),
        });
    }

    Ok(content)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percent_encodes_spaces_slashes_and_unicode() {
        assert_eq!(
            percent_encode("HK 01/IEPL 🇭🇰"),
            "HK%2001%2FIEPL%20%F0%9F%87%AD%F0%9F%87%B0"
        );
        assert_eq!(percent_encode("alpha-1_2.3~"), "alpha-1_2.3~");
    }

    #[test]
    fn rejects_invalid_base_url() {
        let cfg = RestBackendConfig::new("ftp://127.0.0.1:9090", None);
        assert!(matches!(
            RestBackend::new(cfg),
            Err(BackendError::Internal { .. })
        ));
    }
}
