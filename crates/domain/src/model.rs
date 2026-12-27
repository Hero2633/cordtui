use std::collections::{BTreeSet, HashMap};
use std::fmt;
use std::path::PathBuf;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

use crate::{BackendCapabilities, BackendError};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CoreVersion {
    pub version: String,
    pub meta: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TunnelMode {
    #[default]
    Rule,
    Global,
    Direct,
}

#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(rename_all = "lowercase")]
pub enum LogLevel {
    Debug,
    #[default]
    Info,
    #[serde(alias = "warn")]
    Warning,
    Error,
    Silent,
}

impl TunnelMode {
    /// 规则模式的兜底目标仅代表未命中前序规则的流量。
    pub fn default_target(self, rules: &[RuleItem]) -> Option<&str> {
        match self {
            Self::Direct => Some("DIRECT"),
            Self::Global => Some("GLOBAL"),
            Self::Rule => rules
                .iter()
                .find(|rule| {
                    !rule.disabled
                        && (rule.rule_type.eq_ignore_ascii_case("match")
                            || rule.rule_type.eq_ignore_ascii_case("final"))
                })
                .map(|rule| rule.proxy.as_str())
                .filter(|name| !name.is_empty()),
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Rule => "rule",
            Self::Global => "global",
            Self::Direct => "direct",
        }
    }

    pub fn next(self) -> Self {
        match self {
            Self::Rule => Self::Global,
            Self::Global => Self::Direct,
            Self::Direct => Self::Rule,
        }
    }
}

impl FromStr for TunnelMode {
    type Err = BackendError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value.trim().to_ascii_lowercase().as_str() {
            "rule" => Ok(Self::Rule),
            "global" => Ok(Self::Global),
            "direct" => Ok(Self::Direct),
            _ => Err(BackendError::Protocol {
                message: "unknown tunnel mode".into(),
            }),
        }
    }
}

impl LogLevel {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Debug => "debug",
            Self::Info => "info",
            Self::Warning => "warning",
            Self::Error => "error",
            Self::Silent => "silent",
        }
    }

    pub fn matches_min_level(self, min: Self) -> bool {
        self != Self::Silent && self >= min
    }

    pub fn next_filter(self) -> Self {
        match self {
            Self::Debug => Self::Info,
            Self::Info => Self::Warning,
            Self::Warning => Self::Error,
            Self::Error | Self::Silent => Self::Debug,
        }
    }
}

impl FromStr for LogLevel {
    type Err = BackendError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value.trim().to_ascii_lowercase().as_str() {
            "debug" => Ok(Self::Debug),
            "info" => Ok(Self::Info),
            "warn" | "warning" => Ok(Self::Warning),
            "error" => Ok(Self::Error),
            "silent" => Ok(Self::Silent),
            _ => Err(BackendError::Protocol {
                message: "unknown log level".into(),
            }),
        }
    }
}

impl fmt::Display for TunnelMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl fmt::Display for LogLevel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl fmt::Display for ProxyGroupType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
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
    pub fn as_str(&self) -> &str {
        match self {
            Self::Selector => "Selector",
            Self::UrlTest => "URLTest",
            Self::Fallback => "Fallback",
            Self::LoadBalance => "LoadBalance",
            Self::Smart => "Smart",
            Self::Relay => "Relay",
            Self::Other(raw) => raw,
        }
    }

    pub fn supports_manual_select(&self) -> bool {
        matches!(self, Self::Selector) || self.supports_unfix()
    }

    pub fn supports_unfix(&self) -> bool {
        matches!(self, Self::UrlTest | Self::Fallback | Self::Smart)
    }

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

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TunPatch {
    pub enable: Option<bool>,
    pub device: Option<String>,
    pub auto_route: Option<bool>,
}

impl TunPatch {
    pub fn is_empty(&self) -> bool {
        self.enable.is_none() && self.device.is_none() && self.auto_route.is_none()
    }
}

impl TunConfig {
    pub fn apply_patch(&mut self, patch: &TunPatch) {
        if let Some(enable) = patch.enable {
            self.enable = enable;
        }
        if patch.device.is_some() {
            self.device.clone_from(&patch.device);
        }
        if patch.auto_route.is_some() {
            self.auto_route = patch.auto_route;
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GeneralConfig {
    pub mode: TunnelMode,
    pub log_level: LogLevel,
    pub mixed_port: u16,
    pub allow_lan: bool,
    pub ipv6: bool,
    pub tcp_concurrent: bool,
    pub find_process_mode: String,
    #[serde(default)]
    pub bind_address: Option<String>,
    #[serde(default)]
    pub lan_allowed_ips: Vec<String>,
    #[serde(default)]
    pub lan_disallowed_ips: Vec<String>,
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
    pub bind_address: Option<String>,
    pub lan_allowed_ips: Option<Vec<String>>,
    pub lan_disallowed_ips: Option<Vec<String>>,
    pub tun: Option<TunPatch>,
}

impl GeneralPatch {
    pub fn is_empty(&self) -> bool {
        self.mode.is_none()
            && self.log_level.is_none()
            && self.mixed_port.is_none()
            && self.allow_lan.is_none()
            && self.ipv6.is_none()
            && self.tcp_concurrent.is_none()
            && self.find_process_mode.is_none()
            && self.bind_address.is_none()
            && self.lan_allowed_ips.is_none()
            && self.lan_disallowed_ips.is_none()
            && self.tun.as_ref().is_none_or(TunPatch::is_empty)
    }
}

impl GeneralConfig {
    pub fn apply_patch(&mut self, patch: &GeneralPatch) {
        self.mode = patch.mode.unwrap_or(self.mode);
        self.log_level = patch.log_level.unwrap_or(self.log_level);
        self.mixed_port = patch.mixed_port.unwrap_or(self.mixed_port);
        self.allow_lan = patch.allow_lan.unwrap_or(self.allow_lan);
        self.ipv6 = patch.ipv6.unwrap_or(self.ipv6);
        self.tcp_concurrent = patch.tcp_concurrent.unwrap_or(self.tcp_concurrent);
        if let Some(mode) = &patch.find_process_mode {
            self.find_process_mode.clone_from(mode);
        }
        if patch.bind_address.is_some() {
            self.bind_address.clone_from(&patch.bind_address);
        }
        if let Some(ips) = &patch.lan_allowed_ips {
            self.lan_allowed_ips.clone_from(ips);
        }
        if let Some(ips) = &patch.lan_disallowed_ips {
            self.lan_disallowed_ips.clone_from(ips);
        }
        if let Some(tun) = &patch.tun {
            self.tun.apply_patch(tun);
        }
    }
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
    /// 激活配置的来源缺失标记与真实探针结果分开传递。旧服务缺省为空。
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub missing_nodes: BTreeSet<String>,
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

/// 内存/缓存预算使用量（严格对齐上游 `concord` `core.stats` 的 `Budget`）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemoryBudget {
    pub used: u64,
    pub limit: u64,
}

/// 内核 `core.stats(view: "detail")` 实报的分项内存与运行资源拆解。
/// 仅包含上游实际存在的字段，缺失项保持 `None`，禁止前端杜撰占位数值。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CoreMemoryDetail {
    #[serde(default)]
    pub rss_bytes: u64,
    #[serde(default)]
    pub rss_anon_bytes: Option<u64>,
    #[serde(default)]
    pub rss_file_bytes: Option<u64>,
    #[serde(default)]
    pub rss_shmem_bytes: Option<u64>,
    #[serde(default)]
    pub physical_footprint_bytes: Option<u64>,
    #[serde(default)]
    pub private_commit_bytes: Option<u64>,
    #[serde(default)]
    pub native_heap_in_use_bytes: Option<u64>,
    #[serde(default)]
    pub native_heap_reserved_bytes: Option<u64>,
    #[serde(default)]
    pub shared_idle_bytes: Option<u64>,
    #[serde(default)]
    pub mitm_capture: Option<MemoryBudget>,
    #[serde(default)]
    pub mitm_body: Option<MemoryBudget>,
    #[serde(default)]
    pub mitm_cached_leaf_count: Option<u64>,
    #[serde(default)]
    pub mitm_cached_leaf_der_bytes: Option<u64>,
    #[serde(default)]
    pub connections_open: Option<u64>,
    #[serde(default)]
    pub udp_flows: Option<u64>,
    #[serde(default)]
    pub nat_slots: Option<u64>,
    #[serde(default)]
    pub connection_record_estimated_bytes: Option<u64>,
    #[serde(default)]
    pub udp_state_estimated_bytes: Option<u64>,
    #[serde(default)]
    pub dns_main_cache: Option<MemoryBudget>,
    #[serde(default)]
    pub dns_cache_entries: Option<u64>,
    #[serde(default)]
    pub dns_cache_storage_estimated_bytes: Option<u64>,
    #[serde(default)]
    pub dns_fake_ip_v4: Option<MemoryBudget>,
    #[serde(default)]
    pub dns_fake_ip_v6: Option<MemoryBudget>,
    #[serde(default)]
    pub dns_fake_ip_storage_estimated_bytes: Option<u64>,
    #[serde(default)]
    pub rules_main_table_bytes: Option<u64>,
    #[serde(default)]
    pub rules_main_count: Option<u64>,
    #[serde(default)]
    pub rules_program_estimated_bytes: Option<u64>,
    #[serde(default)]
    pub rules_provider_estimated_bytes: Option<u64>,
    #[serde(default)]
    pub rules_provider_count: Option<u64>,
    #[serde(default)]
    pub tailscale_go_bytes: Option<u64>,
    #[serde(default)]
    pub runtime_workers: Option<u64>,
    #[serde(default)]
    pub runtime_alive_tasks: Option<u64>,
    #[serde(default)]
    pub runtime_global_queue_depth: Option<u64>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConnectionItem {
    #[serde(default)]
    pub source_ip: String,
    #[serde(default)]
    pub source_port: String,
    #[serde(default)]
    pub rule_payload: String,
    #[serde(default)]
    pub connection_type: String,
    pub id: String,
    pub host: String,
    pub destination_ip: String,
    pub destination_port: String,
    pub network: String,
    pub rule: String,
    pub chains: Vec<String>,
    pub upload_bytes: u64,
    pub download_bytes: u64,
    /// 保留原始 RFC 3339 字符串用于展示，排序时统一换算为 UTC。
    pub start_rfc3339: String,
    pub process: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConnectionSnapshot {
    pub download_total: u64,
    pub upload_total: u64,
    pub connections: Vec<ConnectionItem>,
    /// 仅用于展示，最新在前。首次快照含近期记录，后续流帧仅含当批关闭项。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub recent_closed: Vec<ConnectionItem>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LogEntry {
    #[serde(default)]
    pub timestamp_rfc3339: Option<String>,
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
    #[serde(default)]
    pub behavior: Option<String>,
    #[serde(default)]
    pub format: Option<String>,
    #[serde(default)]
    pub path: Option<String>,
    #[serde(default)]
    pub subscription_info: Option<SubscriptionUserInfo>,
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

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ProxySortOrder {
    #[default]
    Default,
    DelayAsc,
    NameAsc,
}

impl ProxySortOrder {
    pub fn next(self) -> Self {
        match self {
            Self::Default => Self::DelayAsc,
            Self::DelayAsc => Self::NameAsc,
            Self::NameAsc => Self::Default,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProxyMemberView {
    pub name: String,
    pub node_type: String,
    pub is_group: bool,
    pub udp: bool,
    pub alive: bool,
    pub delay_ms: Option<u32>,
    pub selected: bool,
    pub fixed: bool,
    #[serde(default)]
    pub upstream_missing: bool,
}

impl ProxyMemberView {
    pub fn timed_out(&self) -> bool {
        proxy_timed_out(
            self.is_group,
            self.upstream_missing,
            self.alive,
            self.delay_ms,
        )
    }
}

fn proxy_timed_out(group: bool, missing: bool, alive: bool, delay: Option<u32>) -> bool {
    !group && (missing || !alive || delay == Some(0))
}

impl ProxyCatalog {
    pub fn group(&self, name: &str) -> Option<&ProxyGroup> {
        self.groups.iter().find(|group| group.name == name)
    }

    pub fn node(&self, name: &str) -> Option<&ProxyNode> {
        self.nodes.iter().find(|node| node.name == name)
    }

    pub fn is_group(&self, name: &str) -> bool {
        self.group(name).is_some()
    }

    pub fn members_for_group(
        &self,
        group_name: &str,
        query: &str,
        sort: ProxySortOrder,
    ) -> Vec<ProxyMemberView> {
        let Some(group) = self.group(group_name) else {
            return Vec::new();
        };
        let index = ProxyIndex::new(self);
        index
            .order(self, group, query, sort, false)
            .into_iter()
            .filter_map(|member| index.row(self, group, member))
            .collect()
    }
}

/// 名称只在目录变化时建立一次索引。排序结果仅引用组内原始位置。
#[derive(Debug)]
pub struct ProxyIndex {
    nodes: HashMap<String, usize>,
    groups: HashMap<String, usize>,
}

impl ProxyIndex {
    pub fn new(catalog: &ProxyCatalog) -> Self {
        Self {
            nodes: catalog
                .nodes
                .iter()
                .enumerate()
                .map(|(i, n)| (n.name.clone(), i))
                .collect(),
            groups: catalog
                .groups
                .iter()
                .enumerate()
                .map(|(i, g)| (g.name.clone(), i))
                .collect(),
        }
    }

    fn resolve<'a>(
        &self,
        catalog: &'a ProxyCatalog,
        name: &str,
    ) -> (Option<&'a ProxyGroup>, Option<&'a ProxyNode>) {
        let child = self
            .groups
            .get(name)
            .and_then(|i| catalog.groups.get(*i))
            .filter(|g| g.name == name);
        let node = self
            .nodes
            .get(name)
            .and_then(|i| catalog.nodes.get(*i))
            .filter(|n| n.name == name);
        (child, node)
    }

    pub fn row(
        &self,
        catalog: &ProxyCatalog,
        group: &ProxyGroup,
        position: usize,
    ) -> Option<ProxyMemberView> {
        let name = group.members.get(position)?;
        let (child, node) = self.resolve(catalog, name);
        let node_type = match (child, node) {
            (Some(g), _) => g.group_type.as_str(),
            (_, Some(n)) => &n.node_type,
            _ => "Unknown",
        };
        Some(ProxyMemberView {
            name: name.clone(),
            node_type: node_type.into(),
            is_group: child.is_some(),
            udp: node.is_some_and(|n| n.udp),
            alive: node.map_or(child.is_some(), |n| n.alive),
            delay_ms: node.and_then(|n| n.delay_ms),
            selected: group.now.as_ref() == Some(name),
            fixed: group.fixed.as_ref() == Some(name),
            upstream_missing: child.is_none() && catalog.missing_nodes.contains(name),
        })
    }

    pub fn order(
        &self,
        catalog: &ProxyCatalog,
        group: &ProxyGroup,
        query: &str,
        sort: ProxySortOrder,
        hide_timeout: bool,
    ) -> Vec<usize> {
        let query = query.trim().to_lowercase();
        let mut positions: Vec<_> = group
            .members
            .iter()
            .enumerate()
            .filter_map(|(i, name)| {
                if !query.is_empty() && !name.to_lowercase().contains(&query) {
                    return None;
                }
                if hide_timeout {
                    let (child, node) = self.resolve(catalog, name);
                    if proxy_timed_out(
                        child.is_some(),
                        catalog.missing_nodes.contains(name),
                        node.is_some_and(|n| n.alive),
                        node.and_then(|n| n.delay_ms),
                    ) {
                        return None;
                    }
                }
                Some(i)
            })
            .collect();
        if sort != ProxySortOrder::Default {
            positions.sort_by_cached_key(|&i| {
                let name = &group.members[i];
                let delay = if sort == ProxySortOrder::DelayAsc {
                    let (child, node) = self.resolve(catalog, name);
                    let ms = node.and_then(|n| n.delay_ms);
                    let absent = proxy_timed_out(
                        child.is_some(),
                        catalog.missing_nodes.contains(name),
                        node.is_some_and(|n| n.alive),
                        ms,
                    );
                    ms.filter(|&v| !absent && v > 0).map_or(u64::MAX, u64::from)
                } else {
                    0
                };
                (delay, name.to_ascii_lowercase(), name)
            });
        }
        positions
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ConnectionSortField {
    #[default]
    StartTime,
    Download,
    Upload,
    TotalTraffic,
    Rate,
}

impl ConnectionSortField {
    pub fn next(self) -> Self {
        match self {
            Self::StartTime => Self::Download,
            Self::Download => Self::Upload,
            Self::Upload => Self::Rate,
            Self::Rate | Self::TotalTraffic => Self::StartTime,
        }
    }
}

fn contains_query<'a>(query: &str, fields: impl IntoIterator<Item = &'a str>) -> bool {
    let query = query.trim().to_lowercase();
    query.is_empty()
        || fields
            .into_iter()
            .any(|s| s.to_lowercase().contains(&query))
}

impl ConnectionItem {
    pub fn total_bytes(&self) -> u64 {
        self.upload_bytes.saturating_add(self.download_bytes)
    }

    pub fn matches(&self, query: &str) -> bool {
        let fields: [&str; 11] = [
            &self.id,
            &self.host,
            &self.destination_ip,
            &self.destination_port,
            &self.source_ip,
            &self.source_port,
            &self.network,
            &self.connection_type,
            &self.rule,
            &self.rule_payload,
            self.process.as_deref().unwrap_or_default(),
        ];
        let chains = self.chains.iter().map(String::as_str);
        contains_query(query, fields.into_iter().chain(chains))
    }
}

pub(crate) fn rfc3339_nanos(value: &str) -> Option<i128> {
    fn number(digits: &[u8]) -> Option<i128> {
        digits.iter().try_fold(0, |n, &digit| {
            digit
                .is_ascii_digit()
                .then(|| n * 10 + i128::from(digit - b'0'))
        })
    }

    let bytes = value.as_bytes();
    if bytes.len() < 20
        || bytes[4] != b'-'
        || bytes[7] != b'-'
        || !matches!(bytes[10], b'T' | b't')
        || bytes[13] != b':'
        || bytes[16] != b':'
    {
        return None;
    }
    let year = number(&bytes[..4])?;
    let month = usize::try_from(number(&bytes[5..7])?).ok()?;
    let day = number(&bytes[8..10])?;
    let hour = number(&bytes[11..13])?;
    let minute = number(&bytes[14..16])?;
    let second = number(&bytes[17..19])?;
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let feb = if leap { 29 } else { 28 };
    let months: [i128; 12] = [31, feb, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
    let index = month.checked_sub(1)?;
    if day == 0 || day > *months.get(index)? || hour > 23 || minute > 59 || second > 60 {
        return None;
    }

    let mut zone = &bytes[19..];
    let mut nanos = 0;
    if let Some(tail) = zone.strip_prefix(b".") {
        let len = tail.iter().take_while(|b| b.is_ascii_digit()).count();
        if len == 0 {
            return None;
        }
        // 超过纳秒精度的尾数直接截断，不进位到下一秒。
        let precision = len.min(9);
        nanos = number(&tail[..precision])? * 10_i128.pow((9 - precision) as u32);
        zone = &tail[len..];
    }
    let offset = match zone {
        [b'Z' | b'z'] => 0,
        [sign @ (b'+' | b'-'), h1, h2, b':', m1, m2] => {
            let hours = number(&[*h1, *h2])?;
            let minutes = number(&[*m1, *m2])?;
            if hours > 23 || minutes > 59 {
                return None;
            }
            let direction = if *sign == b'-' { -1 } else { 1 };
            direction * (hours * 3600 + minutes * 60)
        }
        _ => return None,
    };

    // 按公历闰年规则计算到当年元旦的天数，欧几里得除法兼容年份 0000。
    let before_year = |y: i128| {
        let n = y - 1;
        365 * n + n.div_euclid(4) - n.div_euclid(100) + n.div_euclid(400)
    };
    let days = before_year(year) - before_year(1970) + months[..index].iter().sum::<i128>();
    let seconds = (days + day - 1) * 86400 + hour * 3600 + minute * 60 + second - offset;
    if second == 60 && seconds.rem_euclid(86400) != 0 {
        return None;
    }
    Some(seconds * 1_000_000_000 + nanos)
}

/// 守护进程与客户端的内存历史上限。
pub const RECENT_CONNECTION_LIMIT: usize = 64;

impl ConnectionSnapshot {
    /// 只为两次采样中均存在的连接计算上下行合计速率（字节/秒）。
    pub fn compute_rates(
        &self,
        previous: &ConnectionSnapshot,
        elapsed_ms: u64,
    ) -> HashMap<String, u64> {
        if elapsed_ms == 0 {
            return HashMap::new();
        }
        let totals: HashMap<_, _> = previous
            .connections
            .iter()
            .map(|item| (item.id.as_str(), item.total_bytes()))
            .collect();
        self.connections
            .iter()
            .filter_map(|item| {
                let &before = totals.get(item.id.as_str())?;
                let delta = item.total_bytes().saturating_sub(before);
                let rate = u128::from(delta) * 1000 / u128::from(elapsed_ms);
                Some((item.id.clone(), u64::try_from(rate).unwrap_or(u64::MAX)))
            })
            .collect()
    }

    pub fn filtered_sorted(
        &self,
        query: &str,
        sort: ConnectionSortField,
        descending: bool,
    ) -> Vec<&ConnectionItem> {
        self.filtered_sorted_with_rates(query, sort, descending, &HashMap::new())
    }

    pub fn filtered_sorted_with_rates(
        &self,
        query: &str,
        sort: ConnectionSortField,
        descending: bool,
        rates: &HashMap<String, u64>,
    ) -> Vec<&ConnectionItem> {
        self.sorted_positions(query, sort, descending, rates)
            .into_iter()
            .map(|i| &self.connections[i])
            .collect()
    }

    pub fn sorted_positions(
        &self,
        query: &str,
        sort: ConnectionSortField,
        descending: bool,
        rates: &HashMap<String, u64>,
    ) -> Vec<usize> {
        let matches = self
            .connections
            .iter()
            .enumerate()
            .filter(|(_, c)| query.is_empty() || c.matches(query));
        // 每行只解析一次。非法时间单独按原串排序，避免混用两种比较规则破坏传递性。
        let mut rows: Vec<_> = matches
            .map(|(i, item)| {
                let key = match sort {
                    ConnectionSortField::StartTime => {
                        let raw = item.start_rfc3339.as_str();
                        rfc3339_nanos(raw).ok_or(raw)
                    }
                    ConnectionSortField::Download => Ok(i128::from(item.download_bytes)),
                    ConnectionSortField::Upload => Ok(i128::from(item.upload_bytes)),
                    ConnectionSortField::TotalTraffic => Ok(i128::from(item.total_bytes())),
                    ConnectionSortField::Rate => {
                        Ok(i128::from(rates.get(&item.id).copied().unwrap_or(0)))
                    }
                };
                (key, i)
            })
            .collect();
        rows.sort_by(|(left, a), (right, b)| {
            let order = if descending {
                right.cmp(left)
            } else {
                left.cmp(right)
            };
            order.then_with(|| self.connections[*a].id.cmp(&self.connections[*b].id))
        });
        rows.into_iter().map(|(_, item)| item).collect()
    }
}

impl LogEntry {
    pub fn matches(&self, min_level: LogLevel, query: &str) -> bool {
        self.level.matches_min_level(min_level) && contains_query(query, [self.message.as_str()])
    }

    /// 精确级别筛选：`exact_level == None` 表示 `All`（匹配所有非 Silent 日志），
    /// `Some(level)` 仅匹配与该级别完全一致的日志条目。
    pub fn matches_exact(&self, exact_level: Option<LogLevel>, query: &str) -> bool {
        let level_ok = match exact_level {
            None => self.level != LogLevel::Silent,
            Some(target) => self.level == target,
        };
        level_ok && contains_query(query, [self.message.as_str()])
    }

    /// 从日志正文开头的 `[TAG]` 前缀中提取来源标识（如 `TCP`、`UDP`、`DNS`、`MITM`、`TUN`）。
    pub fn extract_source(&self) -> Option<&str> {
        let trimmed = self.message.trim_start();
        let rest = trimmed.strip_prefix('[')?;
        let end = rest.find(']')?;
        let tag = rest[..end].trim();
        if tag.is_empty() || tag.len() > 24 || tag.contains('\n') {
            return None;
        }
        Some(tag)
    }

    /// 去除开头 `[TAG]` 前缀后的日志正文，用于独立 `source` 列展示时避免重复。
    pub fn message_without_source(&self) -> &str {
        let trimmed = self.message.trim_start();
        if let Some(rest) = trimmed.strip_prefix('[') {
            if let Some(end) = rest.find(']') {
                let tag = rest[..end].trim();
                if !tag.is_empty() && tag.len() <= 24 && !tag.contains('\n') {
                    return rest[end + 1..].trim_start();
                }
            }
        }
        trimmed
    }

    /// 判断是否为典型代理路由日志（例如 `[TCP] 127.0.0.1:51234 --> example.com:443 match DomainSuffix(...) using PROXY`）。
    pub fn is_route_log(&self) -> bool {
        let msg = self.message.as_str();
        (msg.contains("-->") && msg.contains("match "))
            || (msg.contains("match ") && msg.contains(" using "))
    }
}

impl RuleItem {
    pub fn matches(&self, query: &str) -> bool {
        let fields: [&str; 3] = [&self.rule_type, &self.payload, &self.proxy];
        contains_query(query, fields)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SubscriptionUserInfo {
    pub upload_bytes: u64,
    pub download_bytes: u64,
    pub total_bytes: u64,
    pub expire_unix: Option<u64>,
}

impl SubscriptionUserInfo {
    pub fn used_bytes(&self) -> u64 {
        self.upload_bytes.saturating_add(self.download_bytes)
    }

    pub fn remaining_bytes(&self) -> u64 {
        self.total_bytes.saturating_sub(self.used_bytes())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DnsAnswer {
    pub name: String,
    pub record_type: u16,
    pub ttl: u32,
    pub data: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DnsQueryResult {
    pub status: u32,
    pub answers: Vec<DnsAnswer>,
}

/// 界面显示语言（支持中英文切换）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum UiLanguage {
    #[default]
    #[serde(
        rename = "zh-CN",
        alias = "zh",
        alias = "zh-cn",
        alias = "zh_cn",
        alias = "zh_CN"
    )]
    ZhCn,
    #[serde(
        rename = "en-US",
        alias = "en",
        alias = "en-us",
        alias = "en_us",
        alias = "en_US"
    )]
    EnUs,
}

impl UiLanguage {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::ZhCn => "zh-CN",
            Self::EnUs => "en-US",
        }
    }

    pub fn toggle(self) -> Self {
        match self {
            Self::ZhCn => Self::EnUs,
            Self::EnUs => Self::ZhCn,
        }
    }
}

impl fmt::Display for UiLanguage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for UiLanguage {
    type Err = BackendError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value.trim().to_ascii_lowercase().as_str() {
            "zh" | "zh-cn" | "zh_cn" => Ok(Self::ZhCn),
            "en" | "en-us" | "en_us" => Ok(Self::EnUs),
            _ => Err(BackendError::Protocol {
                message: "unknown ui language".into(),
            }),
        }
    }
}

/// 代理出口 IP 与归属地探测信息。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExitIpInfo {
    pub ip: String,
    pub country_code: Option<String>,
    pub country: Option<String>,
    pub city: Option<String>,
    pub org: Option<String>,
    pub asn: Option<String>,
}

/// 将 2 位 ASCII 字母国家码（不区分大小写，如 `"KR"`/`"hk"`/`"US"`）
/// 转换为对应 Unicode Regional Indicator 国旗 Emoji；非法输入返回 `None`。
pub fn country_code_to_flag(code: &str) -> Option<String> {
    let bytes = code.as_bytes();
    if bytes.len() != 2 || !bytes[0].is_ascii_alphabetic() || !bytes[1].is_ascii_alphabetic() {
        return None;
    }
    let first = char::from_u32(0x1F1E6 + u32::from(bytes[0].to_ascii_uppercase() - b'A'))?;
    let second = char::from_u32(0x1F1E6 + u32::from(bytes[1].to_ascii_uppercase() - b'A'))?;
    let mut flag = String::with_capacity(8);
    flag.push(first);
    flag.push(second);
    Some(flag)
}

impl ExitIpInfo {
    pub fn flag_emoji(&self) -> Option<String> {
        self.country_code.as_deref().and_then(country_code_to_flag)
    }
}

/// 常用服务连通性与延迟探测目标。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServiceProbeTarget {
    pub name: String,
    pub url: String,
}

/// 返回默认的 4 个常用服务延迟探针目标。
pub fn default_service_probes() -> Vec<ServiceProbeTarget> {
    vec![
        ServiceProbeTarget {
            name: "Google".into(),
            url: "https://www.google.com/generate_204".into(),
        },
        ServiceProbeTarget {
            name: "GitHub".into(),
            url: "https://github.com".into(),
        },
        ServiceProbeTarget {
            name: "YouTube".into(),
            url: "https://www.youtube.com/generate_204".into(),
        },
        ServiceProbeTarget {
            name: "OpenAI".into(),
            url: "https://api.openai.com".into(),
        },
    ]
}

/// 单项服务延迟探测结果。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServiceProbeResult {
    pub name: String,
    pub url: String,
    pub delay_ms: Option<u32>,
    pub ok: bool,
}

/// `cordd` 守护进程上报的内核运行态与精确启动元信息。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CoreRuntimeInfo {
    #[serde(default)]
    pub daemon_version: Option<String>,
    #[serde(default)]
    pub daemon_restart_required: bool,
    #[serde(default)]
    pub core_restart_required: bool,
    #[serde(default)]
    pub core_sha256: Option<String>,
    #[serde(default)]
    pub core_release: Option<String>,
    #[serde(default)]
    pub using_fallback: bool,
    #[serde(default)]
    pub engine_state: String,
    #[serde(default)]
    pub started_at_unix: Option<u64>,
    #[serde(default)]
    pub faults: Vec<String>,
    #[serde(default)]
    pub config_seq: u64,
    #[serde(default)]
    pub backend_mode: String,
    #[serde(default)]
    pub capabilities: BackendCapabilities,
    #[serde(default)]
    pub has_active_profile: bool,
}

/// Geo 数据库默认自动更新间隔（小时）。
pub const DEFAULT_GEO_UPDATE_INTERVAL_HOURS: u32 = 24;

fn default_geo_update_interval_hours() -> u32 {
    DEFAULT_GEO_UPDATE_INTERVAL_HOURS
}

/// 持久化于 `cordd` 的运行设置（包含远端订阅与 Geo 数据库定时更新策略）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct DaemonSettings {
    /// 定时更新所有远端订阅的间隔秒数；`0` 表示关闭自动更新。
    #[serde(default)]
    pub subscription_update_interval_secs: u64,
    /// 是否由 `cordd` 后台按周期自动更新 Geo 数据库（MMDB / ASN / GEOSITE）。
    #[serde(default)]
    pub geo_auto_update: bool,
    /// Geo 数据库自动更新间隔（小时，默认 24，范围 1..=720）。
    #[serde(default = "default_geo_update_interval_hours")]
    pub geo_update_interval_hours: u32,
}

/// 单项更新以守护进程内的最新设置为基础，避免两个客户端互相覆盖独立的定时任务。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DaemonSetting {
    SubscriptionInterval(u64),
    GeoAutoUpdate(bool),
    GeoInterval(u32),
}

impl DaemonSettings {
    pub fn with_change(mut self, change: DaemonSetting) -> Self {
        match change {
            DaemonSetting::SubscriptionInterval(secs) => {
                self.subscription_update_interval_secs = secs
            }
            DaemonSetting::GeoAutoUpdate(enabled) => self.geo_auto_update = enabled,
            DaemonSetting::GeoInterval(hours) => self.geo_update_interval_hours = hours,
        }
        self
    }
}

impl Default for DaemonSettings {
    fn default() -> Self {
        Self {
            subscription_update_interval_secs: 0,
            geo_auto_update: false,
            geo_update_interval_hours: DEFAULT_GEO_UPDATE_INTERVAL_HOURS,
        }
    }
}

/// Geo 数据库分项枚举（严格对齐 Concord `geo.update` 与 `geox-url` 覆写键）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum GeoAssetKind {
    Mmdb,
    Asn,
    Geosite,
}

impl GeoAssetKind {
    pub const ALL: [Self; 3] = [Self::Mmdb, Self::Asn, Self::Geosite];

    /// 上游 `concord` `geo.update` 接受的 `type` 参数。
    pub fn as_ipc_type(self) -> &'static str {
        match self {
            Self::Mmdb => "MMDB",
            Self::Asn => "ASN",
            Self::Geosite => "GEOSITE",
        }
    }

    /// `overrides.yaml` 中 `geox-url` 子映射对应的键名。
    pub fn override_key(self) -> &'static str {
        match self {
            Self::Mmdb => "mmdb",
            Self::Asn => "asn",
            Self::Geosite => "geosite",
        }
    }

    /// `<state_dir>` 内可能存在的本地 Geo 文件候选名（按优先级顺序探测）。
    pub fn candidate_filenames(self) -> &'static [&'static str] {
        match self {
            Self::Mmdb => &["Country.mmdb", "geoip.db", "geoip.metadb", "GEOIP.metadb"],
            Self::Asn => &["ASN.mmdb"],
            Self::Geosite => &["GeoSite.dat", "GEOSITE.dat"],
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Self::Mmdb => "MMDB (GeoIP)",
            Self::Asn => "ASN (GeoLite2)",
            Self::Geosite => "GEOSITE",
        }
    }
}

/// 单个 Geo 数据库资产的本地元数据与自定义 URL 覆写状态。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GeoAssetInfo {
    pub kind: GeoAssetKind,
    #[serde(default)]
    pub file_name: Option<String>,
    #[serde(default)]
    pub size_bytes: Option<u64>,
    #[serde(default)]
    pub updated_at_rfc3339: Option<String>,
    #[serde(default)]
    pub custom_url: Option<String>,
}

/// `Resources -> Geo` 完整状态快照（本地元数据 + 自动更新策略）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GeoStatus {
    #[serde(default)]
    pub auto_update: bool,
    #[serde(default = "default_geo_update_interval_hours")]
    pub update_interval_hours: u32,
    #[serde(default)]
    pub assets: Vec<GeoAssetInfo>,
}

/// 规则集（含 `.mrs` 二进制规则集反编译）文本预览结果。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuleSetPreview {
    #[serde(default)]
    pub provider_name: String,
    #[serde(default)]
    pub format: Option<String>,
    #[serde(default)]
    pub path: String,
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub truncated: bool,
    #[serde(default)]
    pub total_lines: usize,
}

/// 「请求」页抓包概览聚合统计（由增量连接流与 MITM 能力填充）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CaptureOverview {
    #[serde(default)]
    pub http_requests: u64,
    #[serde(default)]
    pub failed_requests: u64,
    #[serde(default)]
    pub total_closed_connections: u64,
    #[serde(default)]
    pub mitm_enabled: bool,
}

/// Tailnet / Tailscale 虚拟组网运行状态（保留 `Unknown` 向前兼容上游新状态）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TailnetState {
    Running,
    #[default]
    Stopped,
    Starting,
    NeedsLogin,
    NeedsApproval,
    Failed,
    Unknown(String),
}

impl TailnetState {
    pub fn as_str(&self) -> &str {
        match self {
            Self::Running => "running",
            Self::Stopped => "stopped",
            Self::Starting => "starting",
            Self::NeedsLogin => "needsLogin",
            Self::NeedsApproval => "needsApproval",
            Self::Failed => "failed",
            Self::Unknown(raw) => raw,
        }
    }

    pub fn from_raw(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "running" => Self::Running,
            "stopped" => Self::Stopped,
            "starting" => Self::Starting,
            "needslogin" | "needs_login" | "needs-login" => Self::NeedsLogin,
            "needsapproval" | "needs_approval" | "needs-approval" => Self::NeedsApproval,
            "failed" => Self::Failed,
            _ => Self::Unknown(raw.trim().to_owned()),
        }
    }
}

impl fmt::Display for TailnetState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Tailnet 交互式登录链接状态。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TailnetLoginState {
    #[default]
    Idle,
    Fetching,
    Ready,
    Failed,
    Unknown,
}

/// Tailnet 对端节点详情。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TailnetPeer {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub dns_name: String,
    #[serde(default)]
    pub ips: Vec<String>,
    #[serde(default)]
    pub os: String,
    #[serde(default)]
    pub online: bool,
    #[serde(default)]
    pub active: bool,
    #[serde(default)]
    pub direct: bool,
    #[serde(default)]
    pub relay: Option<String>,
    #[serde(default)]
    pub exit_node: bool,
    #[serde(default)]
    pub exit_node_option: bool,
    #[serde(default)]
    pub last_seen: i64,
    #[serde(default)]
    pub key_expiry: i64,
    #[serde(default)]
    pub routes: Vec<String>,
    #[serde(default)]
    pub rx_bytes: u64,
    #[serde(default)]
    pub tx_bytes: u64,
}

/// Tailnet / Tailscale 整体运行状态与对端列表。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TailnetStatus {
    #[serde(default)]
    pub network: String,
    #[serde(default)]
    pub state: TailnetState,
    #[serde(default)]
    pub login_state: TailnetLoginState,
    #[serde(default)]
    pub login_url: Option<String>,
    #[serde(default)]
    pub login_error: Option<String>,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub own_ips: Vec<String>,
    #[serde(default)]
    pub exit_node: Option<String>,
    #[serde(default)]
    pub peers: Vec<TailnetPeer>,
}

/// Tailnet `mesh.ping` 探测路径分类（与上游 `MeshPath` 对齐）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TailnetPingPath {
    #[default]
    Direct,
    Relay,
    Peer,
}

/// Tailnet `mesh.ping` 单次对端连通性与延迟结果。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TailnetPingResult {
    #[serde(default)]
    pub addr: String,
    #[serde(default)]
    pub latency_us: u64,
    #[serde(default)]
    pub path: TailnetPingPath,
    #[serde(default)]
    pub via: String,
}

/// Tailnet 允许对端访问本机回环的入站端口表（对应上游 `tailscaleInbound`）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TailnetInboundPorts {
    #[serde(default)]
    pub tcp: Vec<u16>,
    #[serde(default)]
    pub udp: Vec<u16>,
}

/// 对外暴露的 Tailscale 安全配置视图（严禁包含原始 `auth_key` 明文）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TailnetConfig {
    #[serde(default)]
    pub enable: bool,
    #[serde(default)]
    pub hostname: String,
    #[serde(default)]
    pub ephemeral: bool,
    #[serde(default)]
    pub accept_routes: bool,
    #[serde(default)]
    pub exit_node: String,
    #[serde(default)]
    pub exit_node_allow_lan_access: bool,
    #[serde(default)]
    pub control_url: String,
    #[serde(default)]
    pub has_auth_key: bool,
    #[serde(default)]
    pub dialer_proxy: String,
    #[serde(default)]
    pub interface_name: String,
    #[serde(default)]
    pub routing_mark: u32,
    #[serde(default)]
    pub inbound: TailnetInboundPorts,
    /// 是否已由 `cordd` 持久化管理（为 `false` 时保留订阅 YAML 原有 `mesh.tailscale`）。
    #[serde(default)]
    pub configured: bool,
}

/// Tailscale 授权密钥增量更新操作；自定义 `Debug` 始终脱敏防止日志泄露。
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", content = "value", rename_all = "snake_case")]
pub enum AuthKeyUpdate {
    #[default]
    Keep,
    Set(String),
    Clear,
}

impl fmt::Debug for AuthKeyUpdate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Keep => f.write_str("Keep"),
            Self::Set(_) => f.write_str("Set(\"<redacted>\")"),
            Self::Clear => f.write_str("Clear"),
        }
    }
}

/// Tailscale 配置增量补丁（仅提交用户本次修改的字段，`auth_key` 默认 `Keep`）。
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TailnetConfigUpdate {
    #[serde(default)]
    pub enable: Option<bool>,
    #[serde(default)]
    pub hostname: Option<String>,
    #[serde(default)]
    pub ephemeral: Option<bool>,
    #[serde(default)]
    pub accept_routes: Option<bool>,
    #[serde(default)]
    pub exit_node: Option<String>,
    #[serde(default)]
    pub exit_node_allow_lan_access: Option<bool>,
    #[serde(default)]
    pub control_url: Option<String>,
    #[serde(default)]
    pub auth_key: AuthKeyUpdate,
    #[serde(default)]
    pub dialer_proxy: Option<String>,
    #[serde(default)]
    pub interface_name: Option<String>,
    #[serde(default)]
    pub routing_mark: Option<u32>,
    #[serde(default)]
    pub inbound: Option<TailnetInboundPorts>,
}

impl fmt::Debug for TailnetConfigUpdate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TailnetConfigUpdate")
            .field("enable", &self.enable)
            .field("hostname", &self.hostname)
            .field("ephemeral", &self.ephemeral)
            .field("accept_routes", &self.accept_routes)
            .field("exit_node", &self.exit_node)
            .field(
                "exit_node_allow_lan_access",
                &self.exit_node_allow_lan_access,
            )
            .field("control_url", &self.control_url)
            .field("auth_key", &self.auth_key)
            .field("dialer_proxy", &self.dialer_proxy)
            .field("interface_name", &self.interface_name)
            .field("routing_mark", &self.routing_mark)
            .field("inbound", &self.inbound)
            .finish()
    }
}

/// Tailscale 保留的节点 PeerAPI TCP 端口（上游 `concord` 禁止将其加入 `inbound.tcp`）。
pub const TAILNET_PEERAPI_TCP_PORT: u16 = 1;

/// 校验 Tailscale `control-url`（留空合法；非空必须为仅含主机与可选端口的 http/https URL）。
pub fn validate_tailnet_control_url(raw: &str) -> Result<(), &'static str> {
    let url = raw.trim();
    if url.is_empty() {
        return Ok(());
    }
    let Some((scheme, rest)) = url.split_once("://") else {
        return Err("missing http:// or https:// prefix");
    };
    if !matches!(scheme, "http" | "https") {
        return Err("control URL scheme must be http or https");
    }
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    if authority.is_empty() || authority.contains('@') || authority.chars().any(char::is_whitespace)
    {
        return Err("invalid control server address");
    }
    let (host, port_part) = if let Some(after_open) = authority.strip_prefix('[') {
        let Some((ipv6, tail)) = after_open.split_once(']') else {
            return Err("invalid IPv6 control server address");
        };
        if ipv6.parse::<std::net::Ipv6Addr>().is_err() {
            return Err("invalid IPv6 control server address");
        }
        if tail.is_empty() {
            (ipv6, None)
        } else if let Some(port) = tail.strip_prefix(':') {
            (ipv6, Some(port))
        } else {
            return Err("invalid control server address");
        }
    } else if let Some((h, p)) = authority.rsplit_once(':') {
        if h.contains(':') {
            return Err("IPv6 control server address must be bracketed");
        }
        (h, Some(p))
    } else {
        (authority, None)
    };
    if host.is_empty() || host.contains(['[', ']']) {
        return Err("invalid control server host");
    }
    if let Some(port_str) = port_part {
        if port_str.is_empty()
            || !port_str.bytes().all(|b| b.is_ascii_digit())
            || port_str.parse::<u16>().ok().is_none_or(|p| p == 0)
        {
            return Err("invalid control server port");
        }
    }
    Ok(())
}

/// 校验 Tailscale `dialer-proxy`：禁止填写 `TAILSCALE` 避免回环自拨号。
pub fn validate_tailnet_dialer_proxy(raw: &str) -> Result<(), &'static str> {
    if raw.trim().eq_ignore_ascii_case("TAILSCALE") {
        return Err("dialer-proxy cannot be TAILSCALE");
    }
    Ok(())
}

/// 校验 Tailscale 入站端口表（范围 1..=65535、无重复、TCP 禁止保留端口 1）。
pub fn validate_tailnet_inbound(inbound: &TailnetInboundPorts) -> Result<(), String> {
    let mut seen_tcp = std::collections::BTreeSet::new();
    for &port in &inbound.tcp {
        if port == 0 {
            return Err("TCP port must be in 1..=65535".to_owned());
        }
        if port == TAILNET_PEERAPI_TCP_PORT {
            return Err("TCP port 1 is reserved for Tailscale PeerAPI".to_owned());
        }
        if !seen_tcp.insert(port) {
            return Err(format!("duplicate TCP port {port}"));
        }
    }
    let mut seen_udp = std::collections::BTreeSet::new();
    for &port in &inbound.udp {
        if port == 0 {
            return Err("UDP port must be in 1..=65535".to_owned());
        }
        if !seen_udp.insert(port) {
            return Err(format!("duplicate UDP port {port}"));
        }
    }
    Ok(())
}

/// 解析逗号/空白分隔的端口列表（支持全角逗号/顿号，自动去重排序前保持输入顺序）。
pub fn parse_tailnet_port_list(raw: &str) -> Result<Vec<u16>, String> {
    let mut out = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    for token in raw.split(|c: char| c.is_whitespace() || matches!(c, ',' | '，' | '、')) {
        if token.is_empty() {
            continue;
        }
        if !token.bytes().all(|b| b.is_ascii_digit()) {
            return Err(format!("invalid port: {token}"));
        }
        let port = token
            .parse::<u16>()
            .ok()
            .filter(|&p| p > 0)
            .ok_or_else(|| format!("port out of range (1..=65535): {token}"))?;
        if seen.insert(port) {
            out.push(port);
        }
    }
    Ok(out)
}

/// MITM CA 证书元信息。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MitmCaInfo {
    #[serde(default)]
    pub installed: bool,
    #[serde(default)]
    pub subject: Option<String>,
    #[serde(default)]
    pub fingerprint: Option<String>,
    #[serde(default)]
    pub not_before: Option<String>,
    #[serde(default)]
    pub not_after: Option<String>,
    #[serde(default)]
    pub pem: Option<String>,
}

fn default_true() -> bool {
    true
}

/// MITM 可持久化配置项（对应上游 `mitm` YAML 配置段与 FlClash `Mitm` 选项）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MitmConfig {
    #[serde(default)]
    pub enable: bool,
    #[serde(default)]
    pub hostname: Vec<String>,
    #[serde(default)]
    pub skip_server_cert_verify: bool,
    #[serde(default = "default_true")]
    pub auto_quic_block: bool,
    #[serde(default)]
    pub h2: bool,
    #[serde(default)]
    pub decrypt_untrusted: bool,
}

impl Default for MitmConfig {
    fn default() -> Self {
        Self {
            enable: false,
            hostname: Vec::new(),
            skip_server_cert_verify: false,
            auto_quic_block: true,
            h2: false,
            decrypt_untrusted: false,
        }
    }
}

/// 本机系统信任库对当前 MITM CA 的信任检查状态。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MitmTrustState {
    NotGenerated,
    NotInstalled,
    Untrusted,
    Trusted,
    #[default]
    Unknown,
}

/// Linux 系统信任库只读检查结果与手动安装/移除引导。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MitmTrustCheck {
    #[serde(default)]
    pub state: MitmTrustState,
    #[serde(default)]
    pub checked_bundles: Vec<String>,
    #[serde(default)]
    pub matched_bundle: Option<String>,
    #[serde(default)]
    pub install_hint: String,
    #[serde(default)]
    pub remove_hint: String,
    #[serde(default)]
    pub detail: Option<String>,
}

/// `mitm.validate` 单条校验问题。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MitmValidationIssue {
    #[serde(default)]
    pub list: String,
    #[serde(default)]
    pub index: u32,
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub message: String,
}

/// MITM 模块关联远程资源状态。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MitmModuleResourceStatus {
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub state: String,
    #[serde(default)]
    pub file: Option<String>,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub lines: Vec<u32>,
}

/// MITM 模块运行态状态（来自 `mitm.moduleStatus`）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MitmModuleStatus {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub in_force: bool,
    #[serde(default)]
    pub problem: Option<String>,
    #[serde(default)]
    pub off_reason: Option<String>,
    #[serde(default)]
    pub resources: Vec<MitmModuleResourceStatus>,
    #[serde(default)]
    pub refused_rules: Vec<String>,
}

/// `mitm.runScript` 脚本运行输出。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MitmScriptRunResult {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub logs: Vec<String>,
    #[serde(default)]
    pub result: Option<String>,
    #[serde(default)]
    pub error: Option<String>,
}

/// 单条 MITM HTTPS 抓包请求/响应摘要。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MitmExchangeSummary {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub method: String,
    #[serde(default)]
    pub host: String,
    #[serde(default)]
    pub path: String,
    #[serde(default)]
    pub status: Option<u16>,
    #[serde(default)]
    pub duration_ms: Option<u32>,
    #[serde(default)]
    pub timestamp: Option<String>,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub connection_id: Option<u64>,
    #[serde(default)]
    pub rewritten: bool,
    #[serde(default)]
    pub content_type: Option<String>,
    #[serde(default)]
    pub request_size: u64,
    #[serde(default)]
    pub response_size: u64,
}

/// 单条 MITM 交换命中动作记录。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MitmExchangeAction {
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub phase: Option<String>,
    #[serde(default)]
    pub detail: Option<String>,
    #[serde(default)]
    pub module: Option<String>,
}

/// 单条 MITM 交换路由命中信息。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MitmExchangeRoute {
    #[serde(default)]
    pub rule: Option<String>,
    #[serde(default)]
    pub rule_payload: Option<String>,
    #[serde(default)]
    pub chains: Vec<String>,
}

/// 单条 MITM HTTP 交换详情（对应 `mitm.exchange`）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MitmExchangeDetail {
    #[serde(default)]
    pub id: i64,
    #[serde(default)]
    pub method: String,
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub original_url: Option<String>,
    #[serde(default)]
    pub host: String,
    #[serde(default)]
    pub path: String,
    #[serde(default)]
    pub proto: String,
    #[serde(default)]
    pub status: Option<u16>,
    #[serde(default)]
    pub reason: Option<String>,
    #[serde(default)]
    pub duration_ms: Option<u32>,
    #[serde(default)]
    pub ttfb_ms: Option<u32>,
    #[serde(default)]
    pub request_size: u64,
    #[serde(default)]
    pub response_size: u64,
    #[serde(default)]
    pub content_type: Option<String>,
    #[serde(default)]
    pub rewritten: bool,
    #[serde(default)]
    pub connection_id: Option<u64>,
    #[serde(default)]
    pub process: Option<String>,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub start: Option<String>,
    #[serde(default)]
    pub request_headers: Vec<(String, String)>,
    #[serde(default)]
    pub response_headers: Vec<(String, String)>,
    #[serde(default)]
    pub actions: Vec<MitmExchangeAction>,
    #[serde(default)]
    pub route: Option<MitmExchangeRoute>,
}

/// MITM 请求/响应体解码预览（对应 `mitm.body`）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MitmBodyPreview {
    #[serde(default)]
    pub text_preview: String,
    #[serde(default)]
    pub size_bytes: usize,
    #[serde(default)]
    pub truncated: bool,
    #[serde(default)]
    pub encoding: Option<String>,
    #[serde(default)]
    pub is_binary: bool,
}

/// MITM 抓包总体状态、CA 信息与近期请求摘要。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MitmStatus {
    #[serde(default)]
    pub capture_enabled: bool,
    #[serde(default)]
    pub total_exchanges: u64,
    #[serde(default)]
    pub failed_exchanges: u64,
    #[serde(default)]
    pub ca: Option<MitmCaInfo>,
    #[serde(default)]
    pub recent_exchanges: Vec<MitmExchangeSummary>,
}
