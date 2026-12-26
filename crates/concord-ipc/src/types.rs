use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::Issue;

/// 空参数或空返回占位对象（序列化为 `{}`）。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Empty {}

/// 所有流订阅方法共用的背压与批处理参数（可展平至具体 `*WatchParams`）。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct WatchOptions {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub credit: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_batch_ms: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_batch_bytes: Option<u32>,
}

// ============================================================================
// core.* 生命周期与运行状态
// ============================================================================

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProtocolRange {
    pub min: u32,
    pub max: u32,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ClientInfo {
    pub name: String,
    pub version: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct HelloParams {
    pub protocol: ProtocolRange,
    pub client: ClientInfo,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub capabilities: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ServerInfo {
    pub implementation: String,
    pub version: String,
    pub build: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PlatformInfo {
    pub os: String,
    pub privileged: bool,
    pub capabilities: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Limits {
    pub max_message: u64,
    pub max_batch_bytes: u32,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Features {
    pub mitm: bool,
    pub ech: bool,
    pub system_stack: bool,
    /// 上游 `main`（`7305c410`）新增，`v0.1.1+3` 无此字段；通过 `#[serde(default)]` 兼容双版本。
    pub checks_profile_sha256: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum EngineState {
    #[default]
    Created,
    Initialized,
    Configured,
    Running,
    Failed,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FaultService {
    Mixed,
    Http,
    Socks,
    Redir,
    Tproxy,
    Tun,
    Dns,
    Mesh,
    #[default]
    Listener,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FaultReason {
    AddressInUse,
    AddressNotAvailable,
    PermissionDenied,
    #[default]
    Other,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ServiceFault {
    pub service: FaultService,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub name: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub address: String,
    pub reason: FaultReason,
    pub message: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct EngineStatus {
    pub state: EngineState,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    pub faults: Vec<ServiceFault>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct HelloResult {
    pub protocol: u32,
    pub server: ServerInfo,
    pub platform: PlatformInfo,
    pub limits: Limits,
    pub methods: Vec<String>,
    pub features: Features,
    pub engine: EngineStatus,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct CoreInitParams {
    pub home: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sdk_int: Option<i32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum StatsView {
    Summary,
    Detail,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CoreStatsParams {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub view: Option<StatsView>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Budget {
    pub used: u64,
    pub limit: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ProcessStats {
    pub rss_anon_bytes: Option<u64>,
    pub rss_file_bytes: Option<u64>,
    pub rss_shmem_bytes: Option<u64>,
    pub physical_footprint_bytes: Option<u64>,
    pub private_commit_bytes: Option<u64>,
    pub native_heap_in_use_bytes: Option<u64>,
    pub native_heap_reserved_bytes: Option<u64>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ConnectionStats {
    pub open: u64,
    pub udp_flows: u64,
    pub nat_slots: u64,
    pub record_estimated_bytes: Option<u64>,
    pub udp_state_estimated_bytes: Option<u64>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct DnsStats {
    pub main_cache: Budget,
    pub cache_entries: Option<u64>,
    pub cache_storage_estimated_bytes: Option<u64>,
    pub fake_ip_v4: Option<Budget>,
    pub fake_ip_v6: Option<Budget>,
    pub fake_ip_storage_estimated_bytes: Option<u64>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct RuleStats {
    pub main_table_bytes: u64,
    pub main_count: Option<u64>,
    pub program_estimated_bytes: Option<u64>,
    pub provider_estimated_bytes: Option<u64>,
    pub provider_count: Option<u64>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct TailscaleStats {
    pub go_bytes: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct TunStats {
    pub rx_packets: u64,
    pub rx_dropped: u64,
    pub tx_errors: u64,
    pub tcp_accepted: u64,
    pub tcp_refused: u64,
    pub tcp_active: u64,
    pub udp_packets: u64,
    pub udp_replies: u64,
    pub udp_oversize: u64,
    pub udp_sessions: u64,
    pub dns_hijacked: u64,
    pub icmp_echo: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct RuntimeStats {
    pub workers: u64,
    pub alive_tasks: u64,
    pub global_queue_depth: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct MitmStats {
    pub capture_bytes: Option<Budget>,
    pub body_bytes: Option<Budget>,
    pub cached_leaf_count: Option<u64>,
    pub cached_leaf_der_bytes: Option<u64>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct CoreStats {
    pub rss: u64,
    pub process: Option<ProcessStats>,
    pub geo: Option<Value>,
    pub mitm: Option<MitmStats>,
    pub scripts: Option<Value>,
    pub connections: Option<ConnectionStats>,
    pub dns: Option<DnsStats>,
    pub rules: Option<RuleStats>,
    pub shared_idle_bytes: Option<u64>,
    pub tailscale: Option<TailscaleStats>,
    pub tun: Option<TunStats>,
    pub runtime: Option<RuntimeStats>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Capabilities {
    pub implementation: String,
    pub version: String,
    pub proxy_types: Vec<String>,
    pub transports: Vec<String>,
    pub rule_types: Vec<String>,
    pub ss_plugins: Vec<String>,
    pub congestion_controllers: Vec<String>,
    pub features: Features,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct WarningSubject {
    pub kind: String,
    pub name: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Warning {
    pub level: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
    pub path: String,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub subject: Option<WarningSubject>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct WarningList {
    pub warnings: Vec<Warning>,
}

// ============================================================================
// config.* 配置应用、热补丁与校验
// ============================================================================

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TunnelMode {
    #[default]
    Rule,
    Global,
    Direct,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LogLevel {
    Debug,
    #[default]
    Info,
    Warning,
    Error,
    Silent,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FindProcessMode {
    Always,
    #[default]
    Strict,
    Off,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ControllerCorsPatch {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub allow_origins: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub allow_private_network: Option<bool>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct HostSettings {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub external_controller: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub secret: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub external_controller_cors: Option<ControllerCorsPatch>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub host_credential: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TailscaleInbound {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub tcp: Vec<i64>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub udp: Vec<i64>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Options {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub test_url: String,
    pub skip_cert_verify: bool,
    pub delay_test_timeout: u32,
    pub mitm_capture: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mitm_trusted_ca: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub memory_watchdog: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub memory_limit: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub memory_safety_margin: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub memory_report_only: Option<bool>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ApplyWholeSource {
    pub path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub selection: BTreeMap<String, String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub options: Option<Options>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub host: Option<HostSettings>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tailscale_inbound: Option<TailscaleInbound>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ApplyFallbackSource {
    pub reason: String,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub selection: BTreeMap<String, String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub options: Option<Options>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub host: Option<HostSettings>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tailscale_inbound: Option<TailscaleInbound>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct PlatformInput {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub secret: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub host_credential: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mitm_trusted_ca: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub external_controller: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub external_controller_cors: Option<ControllerCorsPatch>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct LegacySetup {
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub selection: BTreeMap<String, String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub options: Option<Options>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tailscale_inbound: Option<TailscaleInbound>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ReplaySource {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub platform: Option<PlatformInput>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub legacy: Option<LegacySetup>,
}

/// `config.apply` 配置来源：`whole` / `fallback` / `replay`。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ApplySource {
    Whole(ApplyWholeSource),
    Fallback(ApplyFallbackSource),
    Replay(ReplaySource),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConfigApplyParams {
    pub source: ApplySource,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ConfigApplyResult {
    pub warnings: Vec<Warning>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub digest: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct TunPatch {
    pub enable: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub device: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub auto_route: Option<bool>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ConfigPatchParams {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tun: Option<TunPatch>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub allow_lan: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bind_address: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lan_allowed_ips: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lan_disallowed_ips: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mixed_port: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub find_process_mode: Option<FindProcessMode>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mode: Option<TunnelMode>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub log_level: Option<LogLevel>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ipv6: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tcp_concurrent: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub external_controller: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub secret: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub external_controller_cors: Option<ControllerCorsPatch>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unified_delay: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub authentication: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub host_credential: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub geo_auto_update: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub geo_update_interval: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub geox_url: Option<BTreeMap<String, String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub options: Option<Options>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ChangeSeq {
    pub seq: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct TunState {
    pub enable: bool,
    pub device: String,
    pub auto_route: bool,
    pub auto_detect_interface: bool,
    pub dns_hijack: Vec<String>,
    pub mtu: u32,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct GeneralState {
    pub seq: u64,
    pub port: u16,
    pub socks_port: u16,
    pub redir_port: u16,
    pub tproxy_port: u16,
    pub mixed_port: u16,
    pub allow_lan: bool,
    pub bind_address: String,
    pub lan_allowed_ips: Vec<String>,
    pub lan_disallowed_ips: Vec<String>,
    pub authentication: Vec<String>,
    pub skip_auth_prefixes: Vec<String>,
    pub mode: TunnelMode,
    pub log_level: LogLevel,
    pub ipv6: bool,
    pub tcp_concurrent: bool,
    pub unified_delay: bool,
    pub find_process_mode: FindProcessMode,
    pub interface_name: String,
    pub routing_mark: u32,
    pub sniffing: bool,
    pub global_ua: String,
    pub keep_alive_idle: u64,
    pub keep_alive_interval: u64,
    pub disable_keep_alive: bool,
    pub geo_auto_update: bool,
    pub geo_update_interval: u64,
    pub geox_url: BTreeMap<String, String>,
    pub tun: TunState,
    pub selections: BTreeMap<String, String>,
    pub fell_back: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProfileRef {
    pub path: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ConfigValidateParams {
    pub profile: ProfileRef,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ConfigValidateResult {
    pub issues: Vec<Issue>,
}

// ============================================================================
// engine.* 与 tun.*
// ============================================================================

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct EngineStartParams {
    /// 省略时序列化为 `{}`，同时兼容 `v0.1.1+3`（`Empty`）与 `main`（`EngineStartParams`）。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub system_proxy: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct EngineStateParams {
    #[serde(flatten)]
    pub watch: WatchOptions,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum TunSource {
    Device {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
    },
    Inherited {
        handle: u64,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TunStartParams {
    pub source: TunSource,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mtu: Option<u32>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub address: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub dns: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub congestion_controller: Option<String>,
}

// ============================================================================
// proxy.* 与 delay.*
// ============================================================================

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct GroupInfo {
    pub name: String,
    #[serde(rename = "type")]
    pub group_type: String,
    pub now: Option<String>,
    pub all: Option<Vec<String>>,
    pub test_url: String,
    pub expected_status: Option<String>,
    pub fixed: Option<String>,
    pub hidden: bool,
    pub icon: String,
    pub empty_fallback: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct NodeInfo {
    pub name: String,
    #[serde(rename = "type")]
    pub node_type: String,
    pub provider: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProxyGroups {
    pub order: Vec<String>,
    pub groups: Vec<GroupInfo>,
    pub nodes: Vec<NodeInfo>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ProxyWatchParams {
    #[serde(flatten)]
    pub watch: WatchOptions,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProxyDelta {
    pub order: Option<Vec<String>>,
    pub groups: Vec<GroupInfo>,
    pub nodes: Vec<NodeInfo>,
    pub removed: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProxySelectParams {
    pub group: String,
    pub proxy: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProxySelectResult {
    pub changed: bool,
    pub seq: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DelayRecord {
    pub time: i64,
    pub delay: u16,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct UrlHealth {
    pub url: String,
    pub alive: bool,
    pub history: Vec<DelayRecord>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProxyState {
    pub name: String,
    pub udp: bool,
    pub alive: bool,
    pub history: Vec<DelayRecord>,
    pub extra: Vec<UrlHealth>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProxyStatesParams {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub names: Option<Vec<String>>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProxyStates {
    pub proxies: Vec<ProxyState>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DelayTestParams {
    pub proxy: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub timeout: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expected: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DelayResult {
    pub name: String,
    pub url: String,
    pub value: i32,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct DelayRunParams {
    pub proxies: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub timeout: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub concurrency: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expected: Option<String>,
    #[serde(flatten)]
    pub watch: WatchOptions,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum DelayRunEvent {
    Result {
        #[serde(default)]
        name: String,
        #[serde(default)]
        url: String,
        #[serde(default)]
        value: i32,
    },
    Done,
    #[serde(other)]
    Unknown,
}

// ============================================================================
// provider.* / rule.* / geo.*
// ============================================================================

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ProviderKind {
    #[default]
    Proxy,
    Rule,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SubscriptionInfo {
    pub upload: i64,
    pub download: i64,
    pub total: i64,
    pub expire: i64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ProviderInfo {
    pub name: String,
    #[serde(rename = "type")]
    pub kind: ProviderKind,
    pub vehicle_type: String,
    pub count: u64,
    pub path: String,
    pub updated_at: Option<i64>,
    pub subscription_info: Option<SubscriptionInfo>,
    pub test_url: Option<String>,
    pub expected_status: Option<String>,
    pub behavior: Option<String>,
    pub format: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProviderList {
    pub providers: Vec<ProviderInfo>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProviderNameParams {
    pub name: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RuleEntry {
    #[serde(rename = "type")]
    pub rule_type: String,
    pub payload: String,
    pub target: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RuleList {
    pub rules: Vec<RuleEntry>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct GeoUpdateParams {
    #[serde(rename = "type")]
    pub geo_type: String,
}

/// `ruleSet.dump` 输出目标（严格对齐上游 `Output` schema：内联返回文本或写入 home 内文件）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum RuleSetOutput {
    Inline { inline: bool },
    File { file: String },
}

impl Default for RuleSetOutput {
    fn default() -> Self {
        Self::Inline { inline: true }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RuleSetDumpParams {
    pub profile: ProfileRef,
    pub output: RuleSetOutput,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TextResult {
    pub text: Option<String>,
    pub file: Option<String>,
    pub size: Option<u64>,
}

// ============================================================================
// traffic.* / connection.* / dns.* / log.* / events.*
// ============================================================================

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct TrafficWatchParams {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub interval_ms: Option<u32>,
    #[serde(skip_serializing_if = "is_false")]
    pub only_proxy: bool,
    #[serde(skip_serializing_if = "is_false")]
    pub changes_only: bool,
    #[serde(flatten)]
    pub watch: WatchOptions,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Traffic {
    pub up: u64,
    pub down: u64,
    pub total_up: u64,
    pub total_down: u64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Network {
    #[default]
    Tcp,
    Udp,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ConnectionFailureKind {
    Timeout,
    Refused,
    Unreachable,
    Dns,
    Handshake,
    #[default]
    Other,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ConnectionFailure {
    pub kind: ConnectionFailureKind,
    pub message: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ConnectionTiming {
    pub accepted: i64,
    pub dns_start: Option<u32>,
    pub dns_end: Option<u32>,
    pub routed: Option<u32>,
    pub dial_start: Option<u32>,
    pub connected: Option<u32>,
    pub tls: Option<u32>,
    pub dial_end: Option<u32>,
    pub target_tls: Option<u32>,
    pub decrypted: Option<u32>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ConnectionInfo {
    pub id: u64,
    pub start: i64,
    pub network: Network,
    pub source_ip: String,
    pub source_port: u16,
    pub destination_ip: Option<String>,
    pub destination_port: u16,
    pub host: Option<String>,
    pub sniff_host: Option<String>,
    pub inbound_type: String,
    pub inbound_ip: Option<String>,
    pub inbound_port: Option<u16>,
    pub inbound_name: Option<String>,
    pub inbound_user: Option<String>,
    pub dns_mode: Option<String>,
    pub uid: Option<u32>,
    pub process: Option<String>,
    pub process_path: Option<String>,
    pub remote_destination: Option<String>,
    pub source_geo_ip: Option<Vec<String>>,
    pub destination_geo_ip: Option<Vec<String>>,
    pub source_asn: Option<String>,
    pub destination_asn: Option<String>,
    pub rematch_name: Option<String>,
    pub special_rules: Option<String>,
    pub special_proxy: Option<String>,
    pub mitm: bool,
    pub mitm_refused: bool,
    pub chains: Vec<String>,
    pub provider_chains: Vec<String>,
    pub rule: String,
    pub rule_payload: String,
    pub rule_index: Option<u32>,
    pub upload: u64,
    pub download: u64,
    pub failure: Option<ConnectionFailure>,
    pub timing: Option<ConnectionTiming>,
    pub dns_queries: Vec<u64>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ConnectionWatchParams {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub counters: Option<bool>,
    #[serde(flatten)]
    pub watch: WatchOptions,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ConnectionSnapshot {
    pub connections: Vec<ConnectionInfo>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ConnectionCounter {
    pub id: u64,
    pub upload: u64,
    pub download: u64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ConnectionEndReason {
    Local,
    Remote,
    #[default]
    Finished,
    Timeout,
    Reset,
    Core,
    Error,
    Failed,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ConnectionEnd {
    pub id: u64,
    pub reason: ConnectionEndReason,
    pub ended_at: i64,
    pub message: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ConnectionDelta {
    pub opened: Vec<ConnectionInfo>,
    pub closed: Vec<u64>,
    pub counters: Vec<ConnectionCounter>,
    pub ended: Vec<ConnectionEnd>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ConnectionCloseParams {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ids: Option<Vec<u64>>,
    #[serde(skip_serializing_if = "is_false")]
    pub all: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DnsQueryParams {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub qtype: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DnsQuestion {
    pub name: String,
    pub qtype: u16,
    pub qclass: u16,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DnsRecord {
    pub name: String,
    pub rtype: u16,
    pub ttl: u32,
    pub data: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct DnsQueryResult {
    pub rcode: i32,
    pub questions: Vec<DnsQuestion>,
    pub truncated: bool,
    pub recursion_desired: bool,
    pub recursion_available: bool,
    pub authentic_data: bool,
    pub checking_disabled: bool,
    pub answers: Vec<DnsRecord>,
    pub authorities: Vec<DnsRecord>,
    pub additionals: Vec<DnsRecord>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct DnsWatchParams {
    #[serde(flatten)]
    pub watch: WatchOptions,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DnsEntry {
    pub id: u64,
    pub domain: String,
    #[serde(rename = "type")]
    pub qtype: String,
    pub initiator: String,
    pub upstream: String,
    pub cached: bool,
    pub answers: Vec<String>,
    pub rcode: String,
    pub error: String,
    pub delay: i64,
    pub time: i64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct LogWatchParams {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub level: Option<LogLevel>,
    #[serde(skip_serializing_if = "is_false")]
    pub ignore_log_level: bool,
    #[serde(flatten)]
    pub watch: WatchOptions,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LogEntry {
    pub level: LogLevel,
    pub time: i64,
    pub text: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct EventsWatchParams {
    #[serde(skip_serializing_if = "is_false")]
    pub delays: bool,
    #[serde(skip_serializing_if = "is_false")]
    pub state: bool,
    #[serde(flatten)]
    pub watch: WatchOptions,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ResourceKind {
    #[default]
    ProxyProvider,
    RuleProvider,
    Geo,
    MitmModule,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ResourcePhase {
    #[default]
    Updating,
    Updated,
    Failed,
    Unchanged,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ChangeOrigin {
    #[default]
    Host,
    Controller,
    Core,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum StateChangeKind {
    Selected {
        #[serde(default)]
        group: String,
        #[serde(default)]
        proxy: String,
    },
    General(Box<GeneralState>),
    Applied,
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum CoreEvent {
    ResourceUpdate {
        #[serde(default)]
        kind: ResourceKind,
        #[serde(default)]
        name: String,
        #[serde(default)]
        phase: ResourcePhase,
        #[serde(default)]
        error: String,
    },
    DialerLoop {
        #[serde(default)]
        name: String,
    },
    Delay {
        #[serde(default)]
        name: String,
        #[serde(default)]
        url: String,
        #[serde(default)]
        value: i32,
    },
    ScriptNotification {
        #[serde(default)]
        script: String,
        #[serde(default)]
        title: String,
        #[serde(default)]
        subtitle: String,
        #[serde(default)]
        body: String,
        #[serde(default)]
        url: String,
        #[serde(default)]
        at: Option<i64>,
        #[serde(default)]
        connection: Option<u64>,
        #[serde(default)]
        exchange: Option<i64>,
    },
    StateChanged {
        #[serde(default)]
        seq: u64,
        #[serde(default)]
        origin: ChangeOrigin,
        change: StateChangeKind,
    },
    #[serde(other)]
    Unknown,
}

// ============================================================================
// mesh.* / probe.* / mitm.*
// ============================================================================

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MeshNetwork {
    #[default]
    Tailscale,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum MeshState {
    Running,
    #[default]
    Stopped,
    Starting,
    NeedsLogin,
    NeedsApproval,
    Failed,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "lowercase")]
pub enum MeshLogin {
    #[default]
    Idle,
    Fetching,
    Ready {
        #[serde(default)]
        url: String,
    },
    Failed {
        #[serde(default)]
        error: String,
    },
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct MeshPeer {
    pub id: String,
    pub name: String,
    pub dns_name: String,
    pub addrs: Vec<String>,
    pub os: String,
    pub online: bool,
    pub exit_option: bool,
    pub last_seen: i64,
    pub key_expiry: i64,
    pub routes: Vec<String>,
    pub rx: u64,
    pub tx: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct MeshStatus {
    pub network: MeshNetwork,
    pub state: MeshState,
    pub login: MeshLogin,
    pub error: String,
    pub name: String,
    pub own: Option<MeshPeer>,
    pub exit_node: String,
    pub peers: Vec<MeshPeer>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct MeshParams {
    pub network: MeshNetwork,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct MeshWatchParams {
    pub network: MeshNetwork,
    #[serde(flatten)]
    pub watch: WatchOptions,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct MeshExitNodeParams {
    pub network: MeshNetwork,
    pub exit_node: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MeshPath {
    #[default]
    Direct,
    Relay,
    Peer,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct MeshPingParams {
    pub network: MeshNetwork,
    pub addr: String,
    pub timeout_ms: u32,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct MeshPingResult {
    pub latency_us: u64,
    pub path: MeshPath,
    pub via: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct OutboundIpParams {
    pub proxy: String,
    pub urls: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub timeout: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reuse: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct OutboundIp {
    pub url: String,
    pub body: String,
    pub delay: i64,
    pub chains: Vec<String>,
    pub error: Option<String>,
    pub epoch: u64,
    pub version: u64,
    pub route: Option<String>,
    pub reused: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ServicesParams {
    pub proxy: String,
    pub names: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub timeout: Option<u32>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ServiceItem {
    pub name: String,
    pub status: String,
    pub region: String,
    pub ip: String,
    pub delay: i64,
    pub chains: Vec<String>,
    pub checked_at: i64,
    pub epoch: u64,
    pub version: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ServiceList {
    pub items: Vec<ServiceItem>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub struct MitmCertificateInfo {
    pub pem: String,
    pub fingerprint: String,
    pub subject: String,
    pub not_before: String,
    pub not_after: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct MitmCertificate {
    pub certificate: Option<MitmCertificateInfo>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum MitmStatus {
    #[serde(rename = "1xx")]
    Info,
    #[serde(rename = "2xx")]
    Success,
    #[serde(rename = "3xx")]
    Redirect,
    #[serde(rename = "4xx")]
    ClientError,
    #[serde(rename = "5xx")]
    ServerError,
    #[serde(rename = "failed")]
    Failed,
    #[default]
    #[serde(rename = "pending")]
    Pending,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MitmKind {
    Json,
    Html,
    Script,
    Css,
    Image,
    Font,
    Media,
    Text,
    #[default]
    Other,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum MitmAnswer {
    MapLocal,
    Reject,
    Redirect,
    Script,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub struct MitmApp {
    pub process: String,
    pub process_path: String,
    pub uid: Option<u32>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub struct MitmExchangeSummary {
    pub id: i64,
    pub start: String,
    pub pending: bool,
    pub duration: i64,
    pub method: String,
    pub url: String,
    pub status: i32,
    pub request_size: i64,
    pub response_size: i64,
    pub error: String,
    pub host: String,
    pub path: String,
    pub content_type: String,
    pub status_class: MitmStatus,
    pub kind: MitmKind,
    pub rewritten: bool,
    pub action_kinds: Vec<String>,
    pub answer: Option<MitmAnswer>,
    pub connection_id: Option<u64>,
    pub app: Option<MitmApp>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct MitmExchangeList {
    pub capturing: bool,
    pub since: Option<String>,
    pub exchanges: Vec<MitmExchangeSummary>,
    pub closed: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct MitmExchangesParams {
    pub connection: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct MitmExchangesResult {
    pub result: MitmExchangeList,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct MitmFilter {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub statuses: Vec<MitmStatus>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub methods: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub kinds: Vec<MitmKind>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub hosts: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub apps: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rewritten: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub slow_ms: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub from: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub to: Option<i64>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct MitmQueryParams {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub filter: Option<MitmFilter>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub before: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub limit: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub since: Option<i64>,
    #[serde(skip_serializing_if = "is_false")]
    pub facets: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rate_from: Option<i64>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct MitmFacets {
    pub status: BTreeMap<String, u64>,
    pub method: BTreeMap<String, u64>,
    pub kind: BTreeMap<String, u64>,
    pub app: BTreeMap<String, u64>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct MitmRateBucket {
    pub t: i64,
    pub requests: u64,
    pub errors: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct MitmQueryAnswer {
    pub capturing: bool,
    pub since: Option<String>,
    pub version: u64,
    pub oldest: i64,
    pub held: u64,
    pub matched: u64,
    pub exchanges: Vec<MitmExchangeSummary>,
    pub next: Option<i64>,
    pub unmatched: Vec<i64>,
    pub facets: Option<MitmFacets>,
    pub rate: Option<Vec<MitmRateBucket>>,
    #[serde(rename = "median-duration")]
    pub median_duration: Option<i64>,
}

/// `mitm.validate` 参数（对应上游 `MitmValidateParams`）。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MitmValidateParams {
    pub config: serde_json::Value,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MitmIssueKind {
    #[default]
    Syntax,
    Missing,
    Unknown,
    Unsupported,
    Invalid,
    Pattern,
    Jq,
    Resource,
    Script,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct MitmIssue {
    pub index: u32,
    pub kind: MitmIssueKind,
    pub message: String,
}

/// `mitm.validate` 返回值（对应上游 `MitmValidateResult`）。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct MitmValidateResult {
    pub issues: BTreeMap<String, Vec<MitmIssue>>,
    pub views: BTreeMap<String, Vec<serde_json::Value>>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum MitmResourceKind {
    #[default]
    Script,
    MapLocal,
    Jq,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MitmResourceState {
    Ok,
    Fetching,
    Failed,
    #[default]
    Missing,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MitmFetchFailureReason {
    Dns,
    Tls,
    Timeout,
    Connection,
    Http,
    #[default]
    Other,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct MitmFetchFailure {
    pub reason: MitmFetchFailureReason,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<u16>,
    pub detail: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct MitmModuleResourceStatus {
    pub url: String,
    pub kind: MitmResourceKind,
    pub lines: Vec<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    pub state: MitmResourceState,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<MitmFetchFailure>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "reason", rename_all = "camelCase")]
pub enum MitmModuleProblem {
    Unreadable { detail: String },
    Duplicate,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "reason", rename_all = "camelCase")]
pub enum MitmModuleOff {
    Requirement,
    RequirementUnreadable,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct MitmRefusedRule {
    pub line: u32,
    pub detail: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct MitmModuleStatus {
    pub name: String,
    pub enabled: bool,
    pub in_force: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub problem: Option<MitmModuleProblem>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub off: Option<MitmModuleOff>,
    pub resources: Vec<MitmModuleResourceStatus>,
    pub refused_rules: Vec<MitmRefusedRule>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub host_network: Option<serde_json::Value>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct MitmModuleStatusList {
    pub modules: Vec<MitmModuleStatus>,
}

/// `mitm.fetchModule` 参数（`name` 为空时拉取全部模块远程文件）。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MitmFetchModuleParams {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

/// `mitm.runScript` 参数。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MitmScriptParams {
    pub name: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct MitmScriptOutput {
    pub logs: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct MitmScriptResult {
    pub result: MitmScriptOutput,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct MitmAction {
    pub kind: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub phase: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub detail: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub module: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub struct MitmRouteNote {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub rule: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub rule_payload: String,
    pub chains: Vec<String>,
}

/// `mitm.exchange` 参数（对应上游 `MitmExchangeParams`）。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MitmExchangeParams {
    pub id: i64,
}

/// 单条完整 MITM HTTP 交换详情（对应上游 `MitmExchange`）。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub struct MitmExchange {
    pub id: i64,
    pub start: String,
    pub pending: bool,
    pub duration: i64,
    pub method: String,
    pub url: String,
    pub status: i32,
    pub request_size: i64,
    pub response_size: i64,
    pub error: String,
    pub host: String,
    pub path: String,
    pub content_type: String,
    pub status_class: MitmStatus,
    pub kind: MitmKind,
    pub rewritten: bool,
    pub action_kinds: Vec<String>,
    pub answer: Option<MitmAnswer>,
    pub connection_id: Option<u64>,
    pub app: Option<MitmApp>,
    pub connection: String,
    pub original_url: String,
    pub proto: String,
    pub reason: String,
    pub ttfb: i64,
    pub request_header: BTreeMap<String, Vec<String>>,
    pub response_header: Option<BTreeMap<String, Vec<String>>>,
    pub actions: Vec<MitmAction>,
    pub route: Option<MitmRouteNote>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct MitmExchangeResult {
    pub result: Option<MitmExchange>,
}

/// `mitm.body` 参数（对应上游 `MitmBodyParams`）。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MitmBodyParams {
    pub id: i64,
    #[serde(default)]
    pub response: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct MitmBody {
    pub data: String,
    pub truncated: bool,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub encoding: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct MitmBodyResult {
    pub result: Option<MitmBody>,
}

fn is_false(value: &bool) -> bool {
    !*value
}

#[derive(Serialize)]
pub struct EncodeLinksParams {
    pub proxies: Vec<Value>,
}
#[derive(Deserialize)]
pub struct LinkList {
    pub links: Vec<String>,
}
#[derive(Serialize)]
pub struct DecodeLinksParams {
    pub lines: Vec<String>,
}
#[derive(Deserialize)]
pub struct DecodedLinks {
    pub results: Vec<Vec<Value>>,
}
