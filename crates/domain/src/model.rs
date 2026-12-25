use std::path::PathBuf;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CoreVersion {
    pub version: String,
    pub meta: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TunnelMode {
    Rule,
    Global,
    Direct,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LogLevel {
    Debug,
    Info,
    Warning,
    Error,
    Silent,
}

/// 策略组类型（保留 `Other` 以向前兼容上游新增分组类型；外部原始字符串应经 `from_raw` 映射）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ProxyGroupType {
    Selector,
    UrlTest,
    Fallback,
    LoadBalance,
    Smart,
    Relay,
    Other(String),
}

impl ProxyGroupType {
    pub fn from_raw(raw: &str) -> Self {
        match raw.to_ascii_lowercase().as_str() {
            "selector" | "select" => Self::Selector,
            "urltest" | "url-test" => Self::UrlTest,
            "fallback" => Self::Fallback,
            "loadbalance" | "load-balance" => Self::LoadBalance,
            "smart" => Self::Smart,
            "relay" => Self::Relay,
            _ => Self::Other(raw.to_owned()),
        }
    }
}

/// 热重载配置源：
/// - `Path`：先原子落盘至 `StorePaths.active_config_path` 再重载，支持 SIGHUP 与服务重启后持久化；
/// - `Payload`：仅对当前运行实例临时生效，服务重启或 SIGHUP 将回读启动配置。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ConfigReloadSource {
    Path(PathBuf),
    Payload(String),
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TunConfig {
    pub enable: bool,
    pub device: Option<String>,
    pub auto_route: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GeneralConfig {
    pub mode: TunnelMode,
    pub log_level: LogLevel,
    pub mixed_port: u16,
    pub allow_lan: bool,
    pub ipv6: bool,
    pub tcp_concurrent: bool,
    pub find_process_mode: String,
    pub tun: TunConfig,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GeneralPatch {
    pub mode: Option<TunnelMode>,
    pub log_level: Option<LogLevel>,
    pub mixed_port: Option<u16>,
    pub allow_lan: Option<bool>,
    pub ipv6: Option<bool>,
    pub tcp_concurrent: Option<bool>,
    pub find_process_mode: Option<String>,
    pub tun: Option<TunConfig>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProxyGroup {
    pub name: String,
    pub group_type: ProxyGroupType,
    pub now: Option<String>,
    pub fixed: Option<String>,
    pub members: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProxyNode {
    pub name: String,
    pub node_type: String,
    pub udp: bool,
    pub alive: bool,
    pub delay_ms: Option<u32>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProxyCatalog {
    pub groups: Vec<ProxyGroup>,
    pub nodes: Vec<ProxyNode>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrafficSample {
    pub up_bytes_per_sec: u64,
    pub down_bytes_per_sec: u64,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemorySample {
    pub in_use_bytes: u64,
    pub os_limit_bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConnectionItem {
    pub id: String,
    pub host: String,
    pub destination_ip: String,
    pub destination_port: String,
    pub network: String,
    pub rule: String,
    pub chains: Vec<String>,
    pub upload_bytes: u64,
    pub download_bytes: u64,
    /// RFC 3339 时间戳字符串（原样保留以便零依赖展示与按字典序排序）。
    pub start_rfc3339: String,
    pub process: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConnectionSnapshot {
    pub download_total: u64,
    pub upload_total: u64,
    pub connections: Vec<ConnectionItem>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LogEntry {
    pub level: LogLevel,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuleItem {
    pub index: usize,
    pub rule_type: String,
    pub payload: String,
    pub proxy: String,
    pub disabled: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProviderItem {
    pub name: String,
    pub vehicle_type: String,
    pub count: usize,
    pub updated_at_rfc3339: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProviderCatalog {
    pub proxies: Vec<ProviderItem>,
    pub rules: Vec<ProviderItem>,
}
