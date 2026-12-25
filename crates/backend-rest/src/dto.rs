use std::collections::HashMap;
use std::str::FromStr;

use cordtui_domain::{
    ConnectionItem, ConnectionSnapshot, CoreVersion, DnsAnswer, DnsQueryResult, GeneralConfig,
    GeneralPatch, LogEntry, LogLevel, MemorySample, ProviderItem, ProxyCatalog, ProxyGroup,
    ProxyGroupType, ProxyNode, RuleItem, SubscriptionUserInfo, TrafficSample, TunConfig, TunPatch,
    TunnelMode,
};
use serde::{Deserialize, Deserializer, Serialize};

/// 将 JSON 中的 `null` 宽容反序列化为类型默认值，避免 Go/Clash 风格接口返回空数组为 `null` 时报错。
fn null_as_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: Default + Deserialize<'de>,
{
    Ok(Option::<T>::deserialize(deserializer)?.unwrap_or_default())
}

/// 兼容端口等字段在部分实现中同时可能返回字符串或整数的情况。
fn string_or_number<'de, D>(deserializer: D) -> Result<String, D::Error>
where
    D: Deserializer<'de>,
{
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Value {
        Str(String),
        Unsigned(u64),
        Signed(i64),
    }

    Ok(match Option::<Value>::deserialize(deserializer)? {
        Some(Value::Str(s)) => s,
        Some(Value::Unsigned(n)) => n.to_string(),
        Some(Value::Signed(n)) => n.to_string(),
        None => String::new(),
    })
}

fn non_empty(value: Option<String>) -> Option<String> {
    value.filter(|s| !s.is_empty())
}

#[derive(Debug, Default, Deserialize)]
pub(crate) struct ErrorBodyDto {
    #[serde(default)]
    pub message: Option<String>,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub code: Option<serde_json::Value>,
}

impl ErrorBodyDto {
    pub(crate) fn into_parts(self) -> (Option<String>, Option<String>) {
        let code = self.code.and_then(|value| match value {
            serde_json::Value::String(s) if !s.is_empty() => Some(s),
            serde_json::Value::Number(n) => Some(n.to_string()),
            _ => None,
        });
        let message = non_empty(self.message).or_else(|| non_empty(self.error));
        (code, message)
    }
}

#[derive(Debug, Default, Deserialize)]
pub(crate) struct VersionDto {
    #[serde(default, deserialize_with = "null_as_default")]
    pub version: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub meta: bool,
}

impl From<VersionDto> for CoreVersion {
    fn from(dto: VersionDto) -> Self {
        Self {
            version: dto.version,
            meta: dto.meta,
        }
    }
}

#[derive(Debug, Default, Deserialize)]
pub(crate) struct TunConfigDto {
    #[serde(default, deserialize_with = "null_as_default")]
    pub enable: bool,
    #[serde(default)]
    pub device: Option<String>,
    #[serde(default, rename = "auto-route", alias = "auto_route")]
    pub auto_route: Option<bool>,
}

impl From<TunConfigDto> for TunConfig {
    fn from(dto: TunConfigDto) -> Self {
        Self {
            enable: dto.enable,
            device: non_empty(dto.device),
            auto_route: dto.auto_route,
        }
    }
}

#[derive(Debug, Default, Deserialize)]
pub(crate) struct GeneralConfigDto {
    #[serde(default)]
    pub mode: Option<String>,
    #[serde(default, rename = "log-level", alias = "log_level")]
    pub log_level: Option<String>,
    #[serde(
        default,
        rename = "mixed-port",
        alias = "mixed_port",
        deserialize_with = "null_as_default"
    )]
    pub mixed_port: u16,
    #[serde(
        default,
        rename = "allow-lan",
        alias = "allow_lan",
        deserialize_with = "null_as_default"
    )]
    pub allow_lan: bool,
    #[serde(default, deserialize_with = "null_as_default")]
    pub ipv6: bool,
    #[serde(
        default,
        rename = "tcp-concurrent",
        alias = "tcp_concurrent",
        deserialize_with = "null_as_default"
    )]
    pub tcp_concurrent: bool,
    #[serde(
        default,
        rename = "find-process-mode",
        alias = "find_process_mode",
        deserialize_with = "null_as_default"
    )]
    pub find_process_mode: String,
    #[serde(default, rename = "bind-address", alias = "bind_address")]
    pub bind_address: Option<String>,
    #[serde(
        default,
        rename = "lan-allowed-ips",
        alias = "lan_allowed_ips",
        deserialize_with = "null_as_default"
    )]
    pub lan_allowed_ips: Vec<String>,
    #[serde(
        default,
        rename = "lan-disallowed-ips",
        alias = "lan_disallowed_ips",
        deserialize_with = "null_as_default"
    )]
    pub lan_disallowed_ips: Vec<String>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub tun: TunConfigDto,
}

impl From<GeneralConfigDto> for GeneralConfig {
    fn from(dto: GeneralConfigDto) -> Self {
        let mode = dto
            .mode
            .as_deref()
            .and_then(|raw| TunnelMode::from_str(raw).ok())
            .unwrap_or_default();
        let log_level = dto
            .log_level
            .as_deref()
            .and_then(|raw| LogLevel::from_str(raw).ok())
            .unwrap_or_default();

        Self {
            mode,
            log_level,
            mixed_port: dto.mixed_port,
            allow_lan: dto.allow_lan,
            ipv6: dto.ipv6,
            tcp_concurrent: dto.tcp_concurrent,
            find_process_mode: dto.find_process_mode,
            bind_address: non_empty(dto.bind_address),
            lan_allowed_ips: dto.lan_allowed_ips,
            lan_disallowed_ips: dto.lan_disallowed_ips,
            tun: dto.tun.into(),
        }
    }
}

#[derive(Debug, Default, Serialize)]
pub(crate) struct TunPatchDto {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub enable: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub device: Option<String>,
    #[serde(rename = "auto-route", skip_serializing_if = "Option::is_none")]
    pub auto_route: Option<bool>,
}

impl From<TunPatch> for TunPatchDto {
    fn from(patch: TunPatch) -> Self {
        Self {
            enable: patch.enable,
            device: patch.device,
            auto_route: patch.auto_route,
        }
    }
}

#[derive(Debug, Default, Serialize)]
pub(crate) struct GeneralPatchDto {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mode: Option<TunnelMode>,
    #[serde(rename = "log-level", skip_serializing_if = "Option::is_none")]
    pub log_level: Option<LogLevel>,
    #[serde(rename = "mixed-port", skip_serializing_if = "Option::is_none")]
    pub mixed_port: Option<u16>,
    #[serde(rename = "allow-lan", skip_serializing_if = "Option::is_none")]
    pub allow_lan: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ipv6: Option<bool>,
    #[serde(rename = "tcp-concurrent", skip_serializing_if = "Option::is_none")]
    pub tcp_concurrent: Option<bool>,
    #[serde(rename = "find-process-mode", skip_serializing_if = "Option::is_none")]
    pub find_process_mode: Option<String>,
    #[serde(rename = "bind-address", skip_serializing_if = "Option::is_none")]
    pub bind_address: Option<String>,
    #[serde(rename = "lan-allowed-ips", skip_serializing_if = "Option::is_none")]
    pub lan_allowed_ips: Option<Vec<String>>,
    #[serde(rename = "lan-disallowed-ips", skip_serializing_if = "Option::is_none")]
    pub lan_disallowed_ips: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tun: Option<TunPatchDto>,
}

impl From<GeneralPatch> for GeneralPatchDto {
    fn from(patch: GeneralPatch) -> Self {
        let tun = patch
            .tun
            .filter(|tun| !tun.is_empty())
            .map(TunPatchDto::from);

        Self {
            mode: patch.mode,
            log_level: patch.log_level,
            mixed_port: patch.mixed_port,
            allow_lan: patch.allow_lan,
            ipv6: patch.ipv6,
            tcp_concurrent: patch.tcp_concurrent,
            find_process_mode: patch.find_process_mode,
            bind_address: patch.bind_address,
            lan_allowed_ips: patch.lan_allowed_ips,
            lan_disallowed_ips: patch.lan_disallowed_ips,
            tun,
        }
    }
}

#[derive(Debug, Serialize)]
pub(crate) struct ReloadConfigPathDto<'a> {
    pub path: &'a str,
}

#[derive(Debug, Serialize)]
pub(crate) struct ReloadConfigPayloadDto<'a> {
    pub payload: &'a str,
}

#[derive(Debug, Serialize)]
pub(crate) struct SelectProxyDto<'a> {
    pub name: &'a str,
}

#[derive(Debug, Default, Deserialize)]
pub(crate) struct DelayHistoryDto {
    #[serde(default, deserialize_with = "null_as_default")]
    pub delay: u32,
}

#[derive(Debug, Default, Deserialize)]
pub(crate) struct ProxyEntryDto {
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default, rename = "type", deserialize_with = "null_as_default")]
    pub proxy_type: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub udp: bool,
    #[serde(default)]
    pub alive: Option<bool>,
    #[serde(default)]
    pub all: Option<Vec<String>>,
    #[serde(default)]
    pub now: Option<String>,
    #[serde(default)]
    pub fixed: Option<String>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub history: Vec<DelayHistoryDto>,
    #[serde(default)]
    pub delay: Option<u32>,
}

#[derive(Debug, Default, Deserialize)]
pub(crate) struct ProxiesResponseDto {
    #[serde(default, deserialize_with = "null_as_default")]
    pub proxies: HashMap<String, ProxyEntryDto>,
}

impl From<ProxiesResponseDto> for ProxyCatalog {
    fn from(dto: ProxiesResponseDto) -> Self {
        let mut groups = Vec::new();
        let mut nodes = Vec::new();

        for (key, entry) in dto.proxies {
            let name = non_empty(entry.name).unwrap_or(key);
            let group_type = ProxyGroupType::from_raw(&entry.proxy_type);
            let is_known_group = !matches!(group_type, ProxyGroupType::Other(_));

            if entry.all.is_some() || is_known_group {
                groups.push(ProxyGroup {
                    name,
                    group_type,
                    now: non_empty(entry.now),
                    fixed: non_empty(entry.fixed),
                    members: entry.all.unwrap_or_default(),
                });
            } else {
                let latest_history_delay = entry.history.last().map(|item| item.delay);
                let raw_delay = latest_history_delay.or(entry.delay);
                let alive = entry
                    .alive
                    .unwrap_or_else(|| raw_delay.is_none_or(|ms| ms > 0));
                let delay_ms = raw_delay.filter(|&ms| ms > 0);

                nodes.push(ProxyNode {
                    name,
                    node_type: entry.proxy_type,
                    udp: entry.udp,
                    alive,
                    delay_ms,
                });
            }
        }

        // 统一按名称排序，保证前端展示与测试断言的顺序确定性。
        groups.sort_by(|a, b| a.name.cmp(&b.name));
        nodes.sort_by(|a, b| a.name.cmp(&b.name));

        Self { groups, nodes }
    }
}

#[derive(Debug, Deserialize)]
pub(crate) struct ProxyDelayDto {
    pub delay: u32,
}

#[derive(Debug, Default, Deserialize)]
pub(crate) struct ConnectionMetadataDto {
    #[serde(default, deserialize_with = "null_as_default")]
    pub network: String,
    #[serde(default, rename = "type", deserialize_with = "null_as_default")]
    pub connection_type: String,
    #[serde(
        default,
        rename = "sourceIP",
        alias = "source_ip",
        deserialize_with = "null_as_default"
    )]
    pub source_ip: String,
    #[serde(
        default,
        rename = "sourcePort",
        alias = "source_port",
        deserialize_with = "string_or_number"
    )]
    pub source_port: String,
    #[serde(
        default,
        rename = "destinationIP",
        alias = "destination_ip",
        deserialize_with = "null_as_default"
    )]
    pub destination_ip: String,
    #[serde(
        default,
        rename = "destinationPort",
        alias = "destination_port",
        deserialize_with = "string_or_number"
    )]
    pub destination_port: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub host: String,
    #[serde(default)]
    pub process: Option<String>,
    #[serde(default, rename = "processPath", alias = "process_path")]
    pub process_path: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
pub(crate) struct ConnectionItemDto {
    #[serde(default, deserialize_with = "null_as_default")]
    pub id: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub metadata: ConnectionMetadataDto,
    #[serde(default, deserialize_with = "null_as_default")]
    pub upload: u64,
    #[serde(default, deserialize_with = "null_as_default")]
    pub download: u64,
    #[serde(default, deserialize_with = "null_as_default")]
    pub start: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub chains: Vec<String>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub rule: String,
    #[serde(
        default,
        rename = "rulePayload",
        alias = "rule_payload",
        deserialize_with = "null_as_default"
    )]
    pub rule_payload: String,
}

impl From<ConnectionItemDto> for ConnectionItem {
    fn from(dto: ConnectionItemDto) -> Self {
        let process =
            non_empty(dto.metadata.process).or_else(|| non_empty(dto.metadata.process_path));
        Self {
            source_ip: dto.metadata.source_ip,
            source_port: dto.metadata.source_port,
            rule_payload: dto.rule_payload,
            connection_type: dto.metadata.connection_type,
            id: dto.id,
            host: dto.metadata.host,
            destination_ip: dto.metadata.destination_ip,
            destination_port: dto.metadata.destination_port,
            network: dto.metadata.network,
            rule: dto.rule,
            chains: dto.chains,
            upload_bytes: dto.upload,
            download_bytes: dto.download,
            start_rfc3339: dto.start,
            process,
        }
    }
}

#[derive(Debug, Default, Deserialize)]
pub(crate) struct ConnectionSnapshotDto {
    #[serde(
        default,
        rename = "downloadTotal",
        alias = "download_total",
        deserialize_with = "null_as_default"
    )]
    pub download_total: u64,
    #[serde(
        default,
        rename = "uploadTotal",
        alias = "upload_total",
        deserialize_with = "null_as_default"
    )]
    pub upload_total: u64,
    #[serde(default, deserialize_with = "null_as_default")]
    pub connections: Vec<ConnectionItemDto>,
}

impl From<ConnectionSnapshotDto> for ConnectionSnapshot {
    fn from(dto: ConnectionSnapshotDto) -> Self {
        Self {
            download_total: dto.download_total,
            upload_total: dto.upload_total,
            connections: dto.connections.into_iter().map(Into::into).collect(),
        }
    }
}

#[derive(Debug, Default, Deserialize)]
pub(crate) struct RuleExtraDto {
    #[serde(default)]
    pub disabled: Option<bool>,
}

#[derive(Debug, Default, Deserialize)]
pub(crate) struct RuleItemDto {
    #[serde(default)]
    pub index: Option<usize>,
    #[serde(default, rename = "type", deserialize_with = "null_as_default")]
    pub rule_type: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub payload: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub proxy: String,
    #[serde(default)]
    pub disabled: Option<bool>,
    #[serde(default)]
    pub extra: Option<RuleExtraDto>,
}

#[derive(Debug, Default, Deserialize)]
pub(crate) struct RulesResponseDto {
    #[serde(default, deserialize_with = "null_as_default")]
    pub rules: Vec<RuleItemDto>,
}

impl From<RulesResponseDto> for Vec<RuleItem> {
    fn from(dto: RulesResponseDto) -> Self {
        dto.rules
            .into_iter()
            .enumerate()
            .map(|(idx, item)| {
                let disabled = item
                    .disabled
                    .or_else(|| item.extra.and_then(|extra| extra.disabled))
                    .unwrap_or(false);
                RuleItem {
                    index: item.index.unwrap_or(idx),
                    rule_type: item.rule_type,
                    payload: item.payload,
                    proxy: item.proxy,
                    disabled,
                }
            })
            .collect()
    }
}

#[derive(Debug, Default, Deserialize)]
pub(crate) struct SubscriptionUserInfoDto {
    #[serde(
        default,
        rename = "Upload",
        alias = "upload",
        deserialize_with = "null_as_default"
    )]
    pub upload: u64,
    #[serde(
        default,
        rename = "Download",
        alias = "download",
        deserialize_with = "null_as_default"
    )]
    pub download: u64,
    #[serde(
        default,
        rename = "Total",
        alias = "total",
        deserialize_with = "null_as_default"
    )]
    pub total: u64,
    #[serde(default, rename = "Expire", alias = "expire")]
    pub expire: Option<u64>,
}

impl From<SubscriptionUserInfoDto> for SubscriptionUserInfo {
    fn from(dto: SubscriptionUserInfoDto) -> Self {
        Self {
            upload_bytes: dto.upload,
            download_bytes: dto.download,
            total_bytes: dto.total,
            expire_unix: dto.expire.filter(|&ts| ts > 0),
        }
    }
}

#[derive(Debug, Default, Deserialize)]
pub(crate) struct ProviderEntryDto {
    #[serde(default)]
    pub name: Option<String>,
    #[serde(
        default,
        rename = "vehicleType",
        alias = "vehicle_type",
        alias = "vehicle-type",
        deserialize_with = "null_as_default"
    )]
    pub vehicle_type: String,
    #[serde(default)]
    pub behavior: Option<String>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub proxies: Vec<serde_json::Value>,
    #[serde(default, rename = "ruleCount", alias = "rule_count")]
    pub rule_count: Option<usize>,
    #[serde(default, alias = "proxyCount", alias = "proxy_count")]
    pub count: Option<usize>,
    #[serde(default, rename = "updatedAt", alias = "updated_at")]
    pub updated_at: Option<String>,
    #[serde(default, rename = "subscriptionInfo", alias = "subscription_info")]
    pub subscription_info: Option<SubscriptionUserInfoDto>,
}

#[derive(Debug, Default, Deserialize)]
pub(crate) struct ProvidersResponseDto {
    #[serde(default, deserialize_with = "null_as_default")]
    pub providers: HashMap<String, ProviderEntryDto>,
}

impl ProvidersResponseDto {
    pub(crate) fn into_items(self, is_rule_provider: bool) -> Vec<ProviderItem> {
        let mut items: Vec<ProviderItem> = self
            .providers
            .into_iter()
            .map(|(key, entry)| {
                let count = if is_rule_provider {
                    entry.rule_count.or(entry.count).unwrap_or(0)
                } else if !entry.proxies.is_empty() {
                    entry.proxies.len()
                } else {
                    entry.count.unwrap_or(0)
                };
                ProviderItem {
                    behavior: non_empty(entry.behavior),
                    subscription_info: entry.subscription_info.map(Into::into),
                    name: non_empty(entry.name).unwrap_or(key),
                    vehicle_type: entry.vehicle_type,
                    count,
                    updated_at_rfc3339: non_empty(entry.updated_at),
                }
            })
            .collect();
        items.sort_by(|a, b| a.name.cmp(&b.name));
        items
    }
}

#[derive(Debug, Default, Deserialize)]
pub(crate) struct DnsAnswerDto {
    #[serde(default, alias = "Name", deserialize_with = "null_as_default")]
    pub name: String,
    #[serde(
        default,
        rename = "type",
        alias = "Type",
        alias = "record_type",
        deserialize_with = "null_as_default"
    )]
    pub record_type: u16,
    #[serde(
        default,
        rename = "TTL",
        alias = "ttl",
        deserialize_with = "null_as_default"
    )]
    pub ttl: u32,
    #[serde(default, alias = "Data", deserialize_with = "null_as_default")]
    pub data: String,
}

#[derive(Debug, Default, Deserialize)]
pub(crate) struct DnsQueryResponseDto {
    #[serde(
        default,
        rename = "Status",
        alias = "status",
        deserialize_with = "null_as_default"
    )]
    pub status: u32,
    #[serde(
        default,
        rename = "Answer",
        alias = "answer",
        alias = "answers",
        deserialize_with = "null_as_default"
    )]
    pub answers: Vec<DnsAnswerDto>,
}

impl From<DnsQueryResponseDto> for DnsQueryResult {
    fn from(dto: DnsQueryResponseDto) -> Self {
        Self {
            status: dto.status,
            answers: dto
                .answers
                .into_iter()
                .map(|ans| DnsAnswer {
                    name: ans.name,
                    record_type: ans.record_type,
                    ttl: ans.ttl,
                    data: ans.data,
                })
                .collect(),
        }
    }
}

#[derive(Debug, Default, Deserialize)]
pub(crate) struct TrafficSampleDto {
    #[serde(default, deserialize_with = "null_as_default")]
    pub up: u64,
    #[serde(default, deserialize_with = "null_as_default")]
    pub down: u64,
}

impl From<TrafficSampleDto> for TrafficSample {
    fn from(dto: TrafficSampleDto) -> Self {
        Self {
            up_bytes_per_sec: dto.up,
            down_bytes_per_sec: dto.down,
        }
    }
}

#[derive(Debug, Default, Deserialize)]
pub(crate) struct MemorySampleDto {
    #[serde(
        default,
        alias = "in_use",
        alias = "inUse",
        deserialize_with = "null_as_default"
    )]
    pub inuse: u64,
    #[serde(
        default,
        alias = "os_limit",
        alias = "osLimit",
        deserialize_with = "null_as_default"
    )]
    pub oslimit: u64,
}

impl From<MemorySampleDto> for MemorySample {
    fn from(dto: MemorySampleDto) -> Self {
        Self {
            in_use_bytes: dto.inuse,
            os_limit_bytes: dto.oslimit,
        }
    }
}

#[derive(Debug, Default, Deserialize)]
pub(crate) struct LogEntryDto {
    #[serde(default, alias = "timestamp")]
    pub time: Option<String>,
    #[serde(default, rename = "type", alias = "level")]
    pub level: Option<String>,
    #[serde(default, alias = "message")]
    pub payload: Option<String>,
}

impl From<LogEntryDto> for LogEntry {
    fn from(dto: LogEntryDto) -> Self {
        let level = dto
            .level
            .as_deref()
            .and_then(|raw| LogLevel::from_str(raw).ok())
            .unwrap_or_default();
        Self {
            timestamp_rfc3339: non_empty(dto.time),
            level,
            message: dto.payload.unwrap_or_default(),
        }
    }
}
