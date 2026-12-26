//! 请求分析与流量统计纯领域模型（零网络/UI/文件系统依赖）。

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt;

use serde::{Deserialize, Serialize};

use crate::model::{ConnectionItem, ConnectionSnapshot, TrafficSample, rfc3339_nanos};

/// 活跃连接追踪容量上限，防止长期运行内存无限增长。
const MAX_TRACKED_CONNECTIONS: usize = 4096;

/// 小时桶最大保留时长（31 天），覆盖日 / 周 / 当月完整统计窗口。
const RETENTION_HOURS: u64 = 31 * 24;

/// 单小时内各维度排行映射的软上限，防止高基数域名/进程持续堆积。
const MAX_DIMENSION_ENTRIES_PER_HOUR: usize = 2048;

/// 单小时内交叉维度三元组（app/domain/node）软上限，支撑 `UsageDetailSheet` 交叉下钻。
const MAX_FLOW_ENTRIES_PER_HOUR: usize = 1024;

/// `/connections` 快照采集后抑制 `/traffic` 补录的时间窗口（秒），避免双重计数。
const SNAPSHOT_SUPPRESS_SECS: u64 = 3;

/// 排行榜默认返回的 Top 条目数量。
pub const DEFAULT_TOP_LIMIT: usize = 10;

/// TUI 发起或观测到的 DNS 查询历史记录（供「请求 → DNS」与「工具 → DNS」复用）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DnsQueryRecord {
    pub id: u64,
    pub domain: String,
    pub record_type: String,
    pub answers: Vec<String>,
    pub delay_ms: u32,
    pub cached: bool,
    pub route_tag: String,
    pub timestamp_rfc3339: String,
}

/// 连接分流三色统计汇总（供「请求 → 分流与质量」比例条展示）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrafficSplitSummary {
    pub proxy_count: usize,
    pub direct_count: usize,
    pub reject_count: usize,
    pub total_count: usize,
}

/// 热点主机聚合统计项（支持按连接数或按流量排序）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct HotHostStat {
    pub host: String,
    pub exit: String,
    pub connection_count: usize,
    pub total_bytes: u64,
    pub latest_start_rfc3339: String,
}

/// 流量统计时间粒度。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TrafficRange {
    #[default]
    Day,
    Week,
    Month,
}

impl TrafficRange {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Day => "day",
            Self::Week => "week",
            Self::Month => "month",
        }
    }

    pub fn next(self) -> Self {
        match self {
            Self::Day => Self::Week,
            Self::Week => Self::Month,
            Self::Month => Self::Day,
        }
    }
}

impl fmt::Display for TrafficRange {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// 堆叠柱状图单个时间桶（区分代理与直连流量）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrafficBucket {
    pub label: String,
    pub proxy_bytes: u64,
    pub direct_bytes: u64,
}

impl TrafficBucket {
    pub fn total_bytes(&self) -> u64 {
        self.proxy_bytes.saturating_add(self.direct_bytes)
    }
}

/// 流量统计排行榜条目（适用于应用 / 域名 / 节点三列排行）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrafficRankItem {
    pub name: String,
    pub total_bytes: u64,
}

/// 流量统计维度标识（应用 / 域名 / 节点）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TrafficDimension {
    Apps,
    Domains,
    Nodes,
}

/// 面向「流量统计」页面的完整聚合报表。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrafficStatsReport {
    pub range: TrafficRange,
    pub period_label: String,
    #[serde(default)]
    pub selected_bucket: Option<usize>,
    pub total_bytes: u64,
    pub download_bytes: u64,
    pub upload_bytes: u64,
    pub proxy_bytes: u64,
    pub direct_bytes: u64,
    pub proxy_ratio_percent: u8,
    pub buckets: Vec<TrafficBucket>,
    pub top_apps: Vec<TrafficRankItem>,
    pub top_domains: Vec<TrafficRankItem>,
    pub top_nodes: Vec<TrafficRankItem>,
    #[serde(default)]
    pub all_apps: Vec<TrafficRankItem>,
    #[serde(default)]
    pub all_domains: Vec<TrafficRankItem>,
    #[serde(default)]
    pub all_nodes: Vec<TrafficRankItem>,
    pub total_app_count: usize,
    pub total_domain_count: usize,
    pub total_node_count: usize,
}

/// 单个应用/域名/节点的交叉维度下钻报表（`UsageDetailSheet`）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrafficDetailReport {
    pub dimension: Option<TrafficDimension>,
    pub name: String,
    pub range: TrafficRange,
    pub period_label: String,
    #[serde(default)]
    pub selected_bucket: Option<usize>,
    pub total_bytes: u64,
    pub proxy_bytes: u64,
    pub direct_bytes: u64,
    pub proxy_ratio_percent: u8,
    pub buckets: Vec<TrafficBucket>,
    #[serde(default)]
    pub unclassified_bytes: u64,
    pub related_primary: Vec<TrafficRankItem>,
    pub related_secondary: Vec<TrafficRankItem>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RouteKind {
    Proxy,
    Direct,
    Reject,
}

fn contains_ascii_case_insensitive(haystack: &str, needle: &str) -> bool {
    let h = haystack.as_bytes();
    let n = needle.as_bytes();
    if n.is_empty() || h.len() < n.len() {
        return false;
    }
    h.windows(n.len()).any(|w| w.eq_ignore_ascii_case(n))
}

fn matches_reject_token(text: &str) -> bool {
    contains_ascii_case_insensitive(text, "REJECT")
        || contains_ascii_case_insensitive(text, "DROP")
        || contains_ascii_case_insensitive(text, "PASS")
}

fn matches_direct_token(text: &str) -> bool {
    contains_ascii_case_insensitive(text, "DIRECT")
}

/// 按规则与出口链识别连接归属：拒绝类优先于直连类，其余均归为代理。
fn classify_connection(item: &ConnectionItem) -> RouteKind {
    if matches_reject_token(&item.rule) || item.chains.iter().any(|c| matches_reject_token(c)) {
        return RouteKind::Reject;
    }
    if matches_direct_token(&item.rule) || item.chains.iter().any(|c| matches_direct_token(c)) {
        return RouteKind::Direct;
    }
    RouteKind::Proxy
}

/// 提取连接的实际出口节点名（取 `chains` 首个非空成员，缺省为 `"DIRECT"`）。
fn connection_exit_node(item: &ConnectionItem) -> &str {
    item.chains
        .iter()
        .map(|s| s.trim())
        .find(|s| !s.is_empty())
        .unwrap_or("DIRECT")
}

fn normalized_host(item: &ConnectionItem) -> String {
    let host = item.host.trim();
    if !host.is_empty() {
        return host.to_lowercase();
    }
    let ip = item.destination_ip.trim();
    if !ip.is_empty() {
        return ip.to_lowercase();
    }
    "unknown".to_owned()
}

fn normalized_domain_rank(item: &ConnectionItem) -> String {
    let host = item.host.trim();
    if !host.is_empty() {
        return host.to_lowercase();
    }
    let ip = item.destination_ip.trim();
    if !ip.is_empty() {
        return ip.to_owned();
    }
    "Unknown".to_owned()
}

fn normalized_process(item: &ConnectionItem) -> String {
    item.process
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("Unknown")
        .to_owned()
}

/// 判断候选启动时间是否严格晚于当前记录时间（有效 RFC3339 优先于非法串）。
fn is_newer_start(candidate: &str, current: &str) -> bool {
    match (rfc3339_nanos(candidate), rfc3339_nanos(current)) {
        (Some(new_ns), Some(cur_ns)) => new_ns > cur_ns,
        (Some(_), None) => true,
        (None, Some(_)) => false,
        (None, None) => candidate > current,
    }
}

impl ConnectionSnapshot {
    /// 汇总当前快照中代理 / 直连 / 拒绝三类连接数。
    pub fn split_summary(&self) -> TrafficSplitSummary {
        let mut summary = TrafficSplitSummary {
            total_count: self.connections.len(),
            ..TrafficSplitSummary::default()
        };
        for item in &self.connections {
            match classify_connection(item) {
                RouteKind::Proxy => summary.proxy_count += 1,
                RouteKind::Direct => summary.direct_count += 1,
                RouteKind::Reject => summary.reject_count += 1,
            }
        }
        summary
    }

    /// 按归一化小写 `host` 聚合连接数、总流量与最新出口，并按连接数或流量降序 + host 升序排序。
    pub fn hot_hosts(&self, sort_by_traffic: bool) -> Vec<HotHostStat> {
        let mut grouped: HashMap<String, HotHostStat> = HashMap::new();
        for item in &self.connections {
            let host = normalized_host(item);
            let exit = connection_exit_node(item);
            let bytes = item.total_bytes();
            match grouped.get_mut(&host) {
                Some(entry) => {
                    entry.connection_count += 1;
                    entry.total_bytes = entry.total_bytes.saturating_add(bytes);
                    if is_newer_start(&item.start_rfc3339, &entry.latest_start_rfc3339) {
                        entry.latest_start_rfc3339.clone_from(&item.start_rfc3339);
                        entry.exit = exit.to_owned();
                    }
                }
                None => {
                    grouped.insert(
                        host.clone(),
                        HotHostStat {
                            host,
                            exit: exit.to_owned(),
                            connection_count: 1,
                            total_bytes: bytes,
                            latest_start_rfc3339: item.start_rfc3339.clone(),
                        },
                    );
                }
            }
        }

        let mut rows: Vec<HotHostStat> = grouped.into_values().collect();
        rows.sort_by(|a, b| {
            let primary = if sort_by_traffic {
                b.total_bytes.cmp(&a.total_bytes)
            } else {
                b.connection_count.cmp(&a.connection_count)
            };
            primary.then_with(|| a.host.cmp(&b.host))
        });
        rows
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
struct TrackedConnection {
    upload_bytes: u64,
    download_bytes: u64,
    last_seen_unix_secs: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
struct FlowRecord {
    #[serde(default)]
    proxy_bytes: u64,
    #[serde(default)]
    direct_bytes: u64,
}

impl FlowRecord {
    fn total_bytes(&self) -> u64 {
        self.proxy_bytes.saturating_add(self.direct_bytes)
    }
}

fn encode_flow_key(app: &str, domain: &str, node: &str) -> String {
    format!("{app}\u{1f}{domain}\u{1f}{node}")
}

fn decode_flow_key(key: &str) -> Option<(&str, &str, &str)> {
    let mut parts = key.split('\u{1f}');
    let app = parts.next()?;
    let domain = parts.next()?;
    let node = parts.next()?;
    Some((app, domain, node))
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
struct HourlyRecord {
    upload_bytes: u64,
    download_bytes: u64,
    proxy_bytes: u64,
    direct_bytes: u64,
    #[serde(default)]
    apps: BTreeMap<String, u64>,
    #[serde(default)]
    domains: BTreeMap<String, u64>,
    #[serde(default)]
    nodes: BTreeMap<String, u64>,
    #[serde(default)]
    flows: BTreeMap<String, FlowRecord>,
}

impl HourlyRecord {
    fn add_rank(map: &mut BTreeMap<String, u64>, key: String, delta: u64) {
        if let Some(val) = map.get_mut(&key) {
            *val = val.saturating_add(delta);
            return;
        }
        // 高基数保护：达到上限后淘汰流量最小的条目，保证单小时桶内存有界。
        if map.len() >= MAX_DIMENSION_ENTRIES_PER_HOUR {
            if let Some(min_key) = map
                .iter()
                .min_by(|(ka, va), (kb, vb)| va.cmp(vb).then_with(|| kb.cmp(ka)))
                .filter(|&(_, &v)| v < delta)
                .map(|(k, _)| k.clone())
            {
                map.remove(&min_key);
            } else {
                return;
            }
        }
        map.insert(key, delta);
    }

    fn add_flow(&mut self, app: &str, domain: &str, node: &str, delta: u64, is_direct: bool) {
        let key = encode_flow_key(app, domain, node);
        if let Some(flow) = self.flows.get_mut(&key) {
            if is_direct {
                flow.direct_bytes = flow.direct_bytes.saturating_add(delta);
            } else {
                flow.proxy_bytes = flow.proxy_bytes.saturating_add(delta);
            }
            return;
        }
        if self.flows.len() >= MAX_FLOW_ENTRIES_PER_HOUR {
            if let Some(min_key) = self
                .flows
                .iter()
                .min_by(|(ka, va), (kb, vb)| {
                    va.total_bytes()
                        .cmp(&vb.total_bytes())
                        .then_with(|| kb.cmp(ka))
                })
                .filter(|(_, v)| v.total_bytes() < delta)
                .map(|(k, _)| k.clone())
            {
                self.flows.remove(&min_key);
            } else {
                return;
            }
        }
        let rec = if is_direct {
            FlowRecord {
                proxy_bytes: 0,
                direct_bytes: delta,
            }
        } else {
            FlowRecord {
                proxy_bytes: delta,
                direct_bytes: 0,
            }
        };
        self.flows.insert(key, rec);
    }
}

/// 纯内存流量统计账本（零 IO，支持序列化持久化与日 / 周 / 月聚合报表）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrafficLedger {
    #[serde(default)]
    tracked_connections: BTreeMap<String, TrackedConnection>,
    #[serde(default)]
    hourly: BTreeMap<u64, HourlyRecord>,
    #[serde(default)]
    total_seen_connections: u64,
    #[serde(default)]
    closed_connections: u64,
    #[serde(default)]
    last_snapshot_unix_secs: Option<u64>,
}

impl TrafficLedger {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn total_seen_connections(&self) -> u64 {
        self.total_seen_connections
    }

    pub fn closed_connections(&self) -> u64 {
        self.closed_connections
    }

    pub fn active_tracked_connections(&self) -> usize {
        self.tracked_connections.len()
    }

    /// 基于连接快照做增量差分记账：
    /// - 首次见到的连接直接计入其已有上下行字节，并累加 `total_seen_connections`；
    /// - 持续存在的连接仅累加本次增量，规避重复计数；
    /// - 从快照中消失的连接移出活跃追踪并累加 `closed_connections`。
    pub fn record_snapshot(&mut self, snapshot: &ConnectionSnapshot, now_unix_secs: u64) {
        self.record_filtered_snapshot(snapshot, now_unix_secs, true, false)
    }
    // 暂停期间仍维护计数器基线，恢复后只计新增流量。
    pub fn record_filtered_snapshot(
        &mut self,
        snapshot: &ConnectionSnapshot,
        now_unix_secs: u64,
        enabled: bool,
        proxy_only: bool,
    ) {
        let hour = now_unix_secs / 3600;
        let mut active_ids = HashSet::with_capacity(snapshot.connections.len());

        for conn in &snapshot.connections {
            active_ids.insert(conn.id.as_str());
            let (delta_up, delta_down) = match self.tracked_connections.get_mut(&conn.id) {
                Some(prev) => {
                    let up = conn.upload_bytes.saturating_sub(prev.upload_bytes);
                    let down = conn.download_bytes.saturating_sub(prev.download_bytes);
                    prev.upload_bytes = conn.upload_bytes;
                    prev.download_bytes = conn.download_bytes;
                    prev.last_seen_unix_secs = now_unix_secs;
                    (up, down)
                }
                None => {
                    self.total_seen_connections = self.total_seen_connections.saturating_add(1);
                    self.tracked_connections.insert(
                        conn.id.clone(),
                        TrackedConnection {
                            upload_bytes: conn.upload_bytes,
                            download_bytes: conn.download_bytes,
                            last_seen_unix_secs: now_unix_secs,
                        },
                    );
                    (conn.upload_bytes, conn.download_bytes)
                }
            };

            let delta_total = delta_up.saturating_add(delta_down);
            if delta_total == 0 {
                continue;
            }

            let is_direct = classify_connection(conn) == RouteKind::Direct;
            if !enabled || (proxy_only && is_direct) {
                continue;
            }
            let record = self.hourly.entry(hour).or_default();
            record.upload_bytes = record.upload_bytes.saturating_add(delta_up);
            record.download_bytes = record.download_bytes.saturating_add(delta_down);
            if is_direct {
                record.direct_bytes = record.direct_bytes.saturating_add(delta_total);
            } else {
                record.proxy_bytes = record.proxy_bytes.saturating_add(delta_total);
            }

            let app = normalized_process(conn);
            let domain = normalized_domain_rank(conn);
            let node = connection_exit_node(conn).to_owned();
            record.add_flow(&app, &domain, &node, delta_total, is_direct);
            HourlyRecord::add_rank(&mut record.apps, app, delta_total);
            HourlyRecord::add_rank(&mut record.domains, domain, delta_total);
            HourlyRecord::add_rank(&mut record.nodes, node, delta_total);
        }

        // 清理已消失的连接并计入关闭计数。
        let before_len = self.tracked_connections.len();
        self.tracked_connections
            .retain(|id, _| active_ids.contains(id.as_str()));
        let removed = before_len.saturating_sub(self.tracked_connections.len());
        self.closed_connections = self.closed_connections.saturating_add(removed as u64);

        // 极端大快照保护：超出容量上限时按最早观察时间淘汰旧追踪项。
        if self.tracked_connections.len() > MAX_TRACKED_CONNECTIONS {
            let overflow = self.tracked_connections.len() - MAX_TRACKED_CONNECTIONS;
            let mut order: Vec<(u64, String)> = self
                .tracked_connections
                .iter()
                .map(|(id, state)| (state.last_seen_unix_secs, id.clone()))
                .collect();
            order.sort_unstable();
            for (_, id) in order.into_iter().take(overflow) {
                self.tracked_connections.remove(&id);
            }
        }

        self.last_snapshot_unix_secs = Some(now_unix_secs);
        self.prune_old_hours(hour);
    }

    /// 在未订阅 `/connections` 时使用每秒 `/traffic` 样本平滑补充总上下行与小时桶。
    /// 若近期已收到过连接快照差分（抑制窗口内），自动跳过以避免双重计数。
    pub fn record_traffic_sample(&mut self, sample: TrafficSample, now_unix_secs: u64) {
        if let Some(last_snap) = self.last_snapshot_unix_secs {
            if now_unix_secs.abs_diff(last_snap) <= SNAPSHOT_SUPPRESS_SECS {
                return;
            }
        }

        let up = sample.up_bytes_per_sec;
        let down = sample.down_bytes_per_sec;
        let total = up.saturating_add(down);
        if total == 0 {
            return;
        }

        let hour = now_unix_secs / 3600;
        let record = self.hourly.entry(hour).or_default();
        record.upload_bytes = record.upload_bytes.saturating_add(up);
        record.download_bytes = record.download_bytes.saturating_add(down);
        // `/traffic` 原始样本不包含分流标签，默认计入代理流量以维持总量守恒。
        record.proxy_bytes = record.proxy_bytes.saturating_add(total);

        self.prune_old_hours(hour);
    }

    /// 按日 / 周 / 月与翻页偏移生成流量统计报表（`period_offset = 0` 为当前周期，`-1` 为上一周期）。
    pub fn report(
        &self,
        range: TrafficRange,
        period_offset: i32,
        now_unix_secs: u64,
    ) -> TrafficStatsReport {
        self.report_for_bucket(range, period_offset, None, now_unix_secs)
    }

    /// 生成流量统计报表，并可选将总览与三榜下钻到指定柱体 `bucket_index`。
    /// 柱状图 `buckets` 始终保留完整周期序列，以便用户继续切换或取消单柱下钻。
    pub fn report_for_bucket(
        &self,
        range: TrafficRange,
        period_offset: i32,
        bucket_index: Option<usize>,
        now_unix_secs: u64,
    ) -> TrafficStatsReport {
        let (base_label, bucket_specs) = build_period_buckets(range, period_offset, now_unix_secs);
        let selected_bucket = bucket_index.filter(|&idx| idx < bucket_specs.len());

        let mut buckets = Vec::with_capacity(bucket_specs.len());
        let mut upload_bytes = 0u64;
        let mut download_bytes = 0u64;
        let mut proxy_bytes = 0u64;
        let mut direct_bytes = 0u64;
        let mut apps: HashMap<String, u64> = HashMap::new();
        let mut domains: HashMap<String, u64> = HashMap::new();
        let mut nodes: HashMap<String, u64> = HashMap::new();

        for (idx, spec) in bucket_specs.iter().enumerate() {
            let include_in_summary = selected_bucket.is_none_or(|sel| sel == idx);
            let mut b_proxy = 0u64;
            let mut b_direct = 0u64;
            for hour_epoch in spec.start_hour..spec.end_hour {
                let Ok(hour_key) = u64::try_from(hour_epoch) else {
                    continue;
                };
                let Some(rec) = self.hourly.get(&hour_key) else {
                    continue;
                };
                b_proxy = b_proxy.saturating_add(rec.proxy_bytes);
                b_direct = b_direct.saturating_add(rec.direct_bytes);
                if include_in_summary {
                    upload_bytes = upload_bytes.saturating_add(rec.upload_bytes);
                    download_bytes = download_bytes.saturating_add(rec.download_bytes);
                    proxy_bytes = proxy_bytes.saturating_add(rec.proxy_bytes);
                    direct_bytes = direct_bytes.saturating_add(rec.direct_bytes);
                    merge_rank(&mut apps, &rec.apps);
                    merge_rank(&mut domains, &rec.domains);
                    merge_rank(&mut nodes, &rec.nodes);
                }
            }
            buckets.push(TrafficBucket {
                label: spec.label.clone(),
                proxy_bytes: b_proxy,
                direct_bytes: b_direct,
            });
        }

        let period_label = match selected_bucket {
            Some(idx) => {
                let b_label = &bucket_specs[idx].label;
                match range {
                    TrafficRange::Day => format!("{base_label} {b_label}:00"),
                    TrafficRange::Week => format!("{base_label} ({b_label})"),
                    TrafficRange::Month => format!("{base_label}-{b_label}"),
                }
            }
            None => base_label,
        };

        let total_bytes = upload_bytes.saturating_add(download_bytes);
        let split_total = u128::from(proxy_bytes) + u128::from(direct_bytes);
        let proxy_ratio_percent = (u128::from(proxy_bytes) * 100 + split_total / 2)
            .checked_div(split_total)
            .map_or(0, |ratio| ratio.min(100) as u8);

        let all_apps = into_sorted_rank(apps);
        let all_domains = into_sorted_rank(domains);
        let all_nodes = into_sorted_rank(nodes);
        let total_app_count = all_apps.len();
        let total_domain_count = all_domains.len();
        let total_node_count = all_nodes.len();

        TrafficStatsReport {
            range,
            period_label,
            selected_bucket,
            total_bytes,
            download_bytes,
            upload_bytes,
            proxy_bytes,
            direct_bytes,
            proxy_ratio_percent,
            buckets,
            top_apps: all_apps.iter().take(DEFAULT_TOP_LIMIT).cloned().collect(),
            top_domains: all_domains
                .iter()
                .take(DEFAULT_TOP_LIMIT)
                .cloned()
                .collect(),
            top_nodes: all_nodes.iter().take(DEFAULT_TOP_LIMIT).cloned().collect(),
            all_apps,
            all_domains,
            all_nodes,
            total_app_count,
            total_domain_count,
            total_node_count,
        }
    }

    /// 针对单个应用 / 域名 / 节点生成交叉维度下钻报表（`UsageDetailSheet`）。
    /// - `Apps` -> `related_primary` = 关联域名，`related_secondary` = 关联节点；
    /// - `Domains` -> `related_primary` = 关联应用，`related_secondary` = 关联节点；
    /// - `Nodes` -> `related_primary` = 关联应用，`related_secondary` = 关联域名。
    pub fn detail_report(
        &self,
        dimension: TrafficDimension,
        name: &str,
        range: TrafficRange,
        period_offset: i32,
        bucket_index: Option<usize>,
        now_unix_secs: u64,
    ) -> TrafficDetailReport {
        let (base_label, bucket_specs) = build_period_buckets(range, period_offset, now_unix_secs);
        let selected_bucket = bucket_index.filter(|&idx| idx < bucket_specs.len());

        let mut buckets = Vec::with_capacity(bucket_specs.len());
        let mut total_proxy = 0u64;
        let mut total_direct = 0u64;
        let mut unclassified_bytes = 0u64;
        let mut primary_map: HashMap<String, u64> = HashMap::new();
        let mut secondary_map: HashMap<String, u64> = HashMap::new();

        for (idx, spec) in bucket_specs.iter().enumerate() {
            let include_in_summary = selected_bucket.is_none_or(|sel| sel == idx);
            let mut b_proxy = 0u64;
            let mut b_direct = 0u64;
            for hour_epoch in spec.start_hour..spec.end_hour {
                let Ok(hour_key) = u64::try_from(hour_epoch) else {
                    continue;
                };
                let Some(rec) = self.hourly.get(&hour_key) else {
                    continue;
                };
                // 旧账本与高基数淘汰后可能仅剩单维总量，不能把缺失的交叉记录算作代理流量。
                let recorded = match dimension {
                    TrafficDimension::Apps => &rec.apps,
                    TrafficDimension::Domains => &rec.domains,
                    TrafficDimension::Nodes => &rec.nodes,
                }
                .get(name)
                .copied()
                .unwrap_or_default();
                let mut classified = 0u64;
                for (key, flow) in &rec.flows {
                    let Some((app, domain, node)) = decode_flow_key(key) else {
                        continue;
                    };
                    let (matched, rel_p, rel_s) = match dimension {
                        TrafficDimension::Apps => (app == name, domain, node),
                        TrafficDimension::Domains => (domain == name, app, node),
                        TrafficDimension::Nodes => (node == name, app, domain),
                    };
                    if !matched {
                        continue;
                    }
                    classified = classified.saturating_add(flow.total_bytes());
                    b_proxy = b_proxy.saturating_add(flow.proxy_bytes);
                    b_direct = b_direct.saturating_add(flow.direct_bytes);
                    if include_in_summary {
                        total_proxy = total_proxy.saturating_add(flow.proxy_bytes);
                        total_direct = total_direct.saturating_add(flow.direct_bytes);
                        let flow_tot = flow.total_bytes();
                        if flow_tot > 0 {
                            *primary_map.entry(rel_p.to_owned()).or_insert(0) += flow_tot;
                            *secondary_map.entry(rel_s.to_owned()).or_insert(0) += flow_tot;
                        }
                    }
                }
                if include_in_summary {
                    unclassified_bytes =
                        unclassified_bytes.saturating_add(recorded.saturating_sub(classified));
                }
            }
            buckets.push(TrafficBucket {
                label: spec.label.clone(),
                proxy_bytes: b_proxy,
                direct_bytes: b_direct,
            });
        }

        let period_label = match selected_bucket {
            Some(idx) => {
                let b_label = &bucket_specs[idx].label;
                match range {
                    TrafficRange::Day => format!("{base_label} {b_label}:00"),
                    TrafficRange::Week => format!("{base_label} ({b_label})"),
                    TrafficRange::Month => format!("{base_label}-{b_label}"),
                }
            }
            None => base_label,
        };

        let total_bytes = total_proxy
            .saturating_add(total_direct)
            .saturating_add(unclassified_bytes);
        let split_total = u128::from(total_proxy) + u128::from(total_direct);
        let proxy_ratio_percent = (u128::from(total_proxy) * 100 + split_total / 2)
            .checked_div(split_total)
            .map_or(0, |ratio| ratio.min(100) as u8);

        TrafficDetailReport {
            dimension: Some(dimension),
            name: name.to_owned(),
            range,
            period_label,
            selected_bucket,
            total_bytes,
            proxy_bytes: total_proxy,
            direct_bytes: total_direct,
            proxy_ratio_percent,
            buckets,
            unclassified_bytes,
            related_primary: into_sorted_rank(primary_map),
            related_secondary: into_sorted_rank(secondary_map),
        }
    }

    fn prune_old_hours(&mut self, current_hour: u64) {
        let cutoff = current_hour.saturating_sub(RETENTION_HOURS);
        self.hourly.retain(|&hour, _| hour >= cutoff);
    }
}

fn merge_rank(target: &mut HashMap<String, u64>, source: &BTreeMap<String, u64>) {
    for (name, &bytes) in source {
        let entry = target.entry(name.clone()).or_insert(0);
        *entry = entry.saturating_add(bytes);
    }
}

struct BucketSpan {
    label: String,
    start_hour: i64,
    end_hour: i64,
}

fn build_period_buckets(
    range: TrafficRange,
    period_offset: i32,
    now_unix_secs: u64,
) -> (String, Vec<BucketSpan>) {
    let now_days = (now_unix_secs / 86_400) as i64;
    match range {
        TrafficRange::Day => {
            let target_day = now_days.saturating_add(i64::from(period_offset));
            let (year, month, day) = civil_from_days(target_day);
            let mut spans = Vec::with_capacity(24);
            for h in 0..24i64 {
                let start = target_day.saturating_mul(24).saturating_add(h);
                spans.push(BucketSpan {
                    label: format!("{h:02}"),
                    start_hour: start,
                    end_hour: start.saturating_add(1),
                });
            }
            (format!("{year:04}-{month:02}-{day:02}"), spans)
        }
        TrafficRange::Week => {
            // 1970-01-01 为周四，weekday_from_monday: Mon=0 .. Sun=6。
            let weekday = (now_days + 3).rem_euclid(7);
            let current_monday = now_days - weekday;
            let start_day =
                current_monday.saturating_add(i64::from(period_offset).saturating_mul(7));
            let end_day = start_day.saturating_add(6);
            let (sy, sm, sd) = civil_from_days(start_day);
            let (ey, em, ed) = civil_from_days(end_day);
            let mut spans = Vec::with_capacity(7);
            for i in 0..7i64 {
                let day_idx = start_day.saturating_add(i);
                let (_, dm, dd) = civil_from_days(day_idx);
                let start = day_idx.saturating_mul(24);
                spans.push(BucketSpan {
                    label: format!("{dm:02}-{dd:02}"),
                    start_hour: start,
                    end_hour: start.saturating_add(24),
                });
            }
            (
                format!("{sy:04}-{sm:02}-{sd:02} ~ {ey:04}-{em:02}-{ed:02}"),
                spans,
            )
        }
        TrafficRange::Month => {
            let (cur_year, cur_month, _) = civil_from_days(now_days);
            let total_months = cur_year
                .saturating_mul(12)
                .saturating_add(i64::from(cur_month.saturating_sub(1)))
                .saturating_add(i64::from(period_offset));
            let target_year = total_months.div_euclid(12);
            let target_month = (total_months.rem_euclid(12) + 1) as u32;
            let days = days_in_month(target_year, target_month);
            let mut spans = Vec::with_capacity(days as usize);
            for day_num in 1..=days {
                let day_idx = days_from_civil(target_year, target_month, day_num);
                let start = day_idx.saturating_mul(24);
                spans.push(BucketSpan {
                    label: format!("{day_num:02}"),
                    start_hour: start,
                    end_hour: start.saturating_add(24),
                });
            }
            (format!("{target_year:04}-{target_month:02}"), spans)
        }
    }
}

fn into_sorted_rank(map: HashMap<String, u64>) -> Vec<TrafficRankItem> {
    let mut rows: Vec<TrafficRankItem> = map
        .into_iter()
        .map(|(name, total_bytes)| TrafficRankItem { name, total_bytes })
        .collect();
    rows.sort_by(|a, b| {
        b.total_bytes
            .cmp(&a.total_bytes)
            .then_with(|| a.name.cmp(&b.name))
    });
    rows
}

fn is_leap_year(year: i64) -> bool {
    year % 4 == 0 && (year % 100 != 0 || year % 400 == 0)
}

fn days_in_month(year: i64, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if is_leap_year(year) {
                29
            } else {
                28
            }
        }
        _ => 30,
    }
}

/// Howard Hinnant 公历转换算法：返回公历日期距离 1970-01-01 的天数。
fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    let y = year - i64::from(month <= 2);
    let era = y.div_euclid(400);
    let yoe = (y - era * 400) as u64;
    let m = u64::from(month);
    let d = u64::from(day);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe as i64 - 719_468
}

/// Howard Hinnant 公历逆转换算法：将自 1970-01-01 起的天数还原为 `(year, month, day)`。
fn civil_from_days(days_since_epoch: i64) -> (i64, u32, u32) {
    let z = days_since_epoch + 719_468;
    let era = z.div_euclid(146_097);
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + i64::from(m <= 2);
    (year, m as u32, d as u32)
}
