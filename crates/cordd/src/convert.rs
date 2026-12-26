//! Concord 原生 IPC DTO 与 `cordtui-domain` 领域模型之间的纯转换层。

use std::collections::{HashMap, HashSet};
use std::time::{SystemTime, UNIX_EPOCH};

use cordtui_concord_ipc::types as ipc;
use cordtui_concord_ipc::{IpcError, RpcErrorData};
use cordtui_domain::{
    BackendCapabilities, BackendError, ConnectionItem, CoreMemoryDetail, DnsAnswer, DnsQueryRecord,
    DnsQueryResult, GeneralConfig, GeneralPatch, LogEntry, LogLevel, MemoryBudget, MitmCaInfo,
    MitmExchangeSummary, ProviderCatalog, ProviderItem, ProxyCatalog, ProxyGroup, ProxyGroupType,
    ProxyNode, RuleItem, SubscriptionUserInfo, TailnetLoginState, TailnetPeer, TailnetPingPath,
    TailnetPingResult, TailnetState, TailnetStatus, TunConfig, TunnelMode,
};

/// 获取当前 Unix 秒级时间戳。
pub fn unix_now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// 将 Unix 毫秒时间戳格式化为标准 RFC 3339 UTC 字符串（无第三方时间库依赖）。
pub fn unix_millis_to_rfc3339(ms: i64) -> String {
    let clamped = ms.max(0) as u64;
    let secs = clamped / 1000;
    let millis = clamped % 1000;
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let hour = rem / 3600;
    let minute = (rem % 3600) / 60;
    let second = rem % 60;
    let (year, month, day) = civil_from_days(days);
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}.{millis:03}Z")
}

/// Howard Hinnant 公历逆转换算法（与 `crates/domain/src/stats.rs` 保持一致）。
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

/// 由 `core.hello` 握手结果动态推导守护进程真实能力位。
pub fn derive_capabilities(hello: &ipc::HelloResult) -> BackendCapabilities {
    let methods: HashSet<&str> = hello.methods.iter().map(String::as_str).collect();
    let has_method = |name: &str| methods.is_empty() || methods.contains(name);

    let mut caps = BackendCapabilities::daemon_native();
    caps.supports_dns_watch = has_method("dns.watch");
    caps.supports_mitm = hello.features.mitm && has_method("mitm.certificate");
    caps.supports_tailnet = has_method("mesh.status");
    caps.supports_engine_control = has_method("engine.start") && has_method("engine.stop");
    caps
}

/// 将 `IpcError` 精确映射为领域层 `BackendError`。
pub fn ipc_error_to_backend(err: IpcError) -> BackendError {
    match err {
        IpcError::HandshakeTimeout => BackendError::Timeout { timeout_ms: 5_000 },
        IpcError::WriteTimeout => BackendError::Timeout { timeout_ms: 10_000 },
        IpcError::InvalidToken | IpcError::HandshakeFailed(_) => BackendError::Unauthorized {
            message: err.to_string(),
        },
        IpcError::Closed => BackendError::StreamClosed {
            message: "concord IPC session closed".to_string(),
        },
        IpcError::Io(io_err) => BackendError::Unreachable {
            message: io_err.to_string(),
        },
        IpcError::Serialization(json_err) => BackendError::Protocol {
            message: json_err.to_string(),
        },
        IpcError::Protocol(message) => BackendError::Protocol { message },
        IpcError::FrameTooLarge { len, limit } => BackendError::Protocol {
            message: format!("IPC frame {len} bytes exceeds limit {limit}"),
        },
        IpcError::InflightLimitReached => BackendError::Unreachable {
            message: "concord IPC in-flight request limit reached".to_string(),
        },
        IpcError::ProcessSpawn(message) => BackendError::Unreachable { message },
        IpcError::ProcessExited { status, stderr } => BackendError::Unreachable {
            message: format!("concord process exited ({status:?}): {stderr}"),
        },
        IpcError::Rpc(rpc) => match &rpc.data {
            Some(RpcErrorData::Timeout { after }) => BackendError::Timeout {
                timeout_ms: after.unwrap_or(5_000),
            },
            Some(RpcErrorData::Unsupported { capability, .. }) => {
                let label = match capability.as_deref() {
                    Some("mitm") => "mitm",
                    _ => "daemon capability",
                };
                BackendError::Unsupported(label)
            }
            Some(RpcErrorData::Unavailable { .. }) => BackendError::Unreachable {
                message: rpc.message,
            },
            Some(
                RpcErrorData::InvalidParams { .. }
                | RpcErrorData::NotFound { .. }
                | RpcErrorData::Rejected { .. }
                | RpcErrorData::Conflict { .. }
                | RpcErrorData::Cancelled
                | RpcErrorData::PayloadTooLarge { .. },
            ) => BackendError::Rejected {
                status: None,
                code: Some(rpc.kind().to_string()),
                message: rpc.message,
            },
            Some(RpcErrorData::Internal | RpcErrorData::Unknown) | None => BackendError::Internal {
                message: rpc.message,
            },
        },
    }
}

pub fn tunnel_mode_from_ipc(mode: ipc::TunnelMode) -> TunnelMode {
    match mode {
        ipc::TunnelMode::Rule => TunnelMode::Rule,
        ipc::TunnelMode::Global => TunnelMode::Global,
        ipc::TunnelMode::Direct => TunnelMode::Direct,
    }
}

pub fn tunnel_mode_to_ipc(mode: TunnelMode) -> ipc::TunnelMode {
    match mode {
        TunnelMode::Rule => ipc::TunnelMode::Rule,
        TunnelMode::Global => ipc::TunnelMode::Global,
        TunnelMode::Direct => ipc::TunnelMode::Direct,
    }
}

pub fn log_level_from_ipc(level: ipc::LogLevel) -> LogLevel {
    match level {
        ipc::LogLevel::Debug => LogLevel::Debug,
        ipc::LogLevel::Info => LogLevel::Info,
        ipc::LogLevel::Warning => LogLevel::Warning,
        ipc::LogLevel::Error => LogLevel::Error,
        ipc::LogLevel::Silent => LogLevel::Silent,
    }
}

pub fn log_level_to_ipc(level: LogLevel) -> ipc::LogLevel {
    match level {
        LogLevel::Debug => ipc::LogLevel::Debug,
        LogLevel::Info => ipc::LogLevel::Info,
        LogLevel::Warning => ipc::LogLevel::Warning,
        LogLevel::Error => ipc::LogLevel::Error,
        LogLevel::Silent => ipc::LogLevel::Silent,
    }
}

pub fn find_process_mode_from_ipc(mode: ipc::FindProcessMode) -> String {
    match mode {
        ipc::FindProcessMode::Always => "always".to_string(),
        ipc::FindProcessMode::Strict => "strict".to_string(),
        ipc::FindProcessMode::Off => "off".to_string(),
    }
}

pub fn find_process_mode_to_ipc(raw: &str) -> Option<ipc::FindProcessMode> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "always" => Some(ipc::FindProcessMode::Always),
        "strict" => Some(ipc::FindProcessMode::Strict),
        "off" => Some(ipc::FindProcessMode::Off),
        _ => None,
    }
}

pub fn engine_state_label(state: ipc::EngineState) -> &'static str {
    match state {
        ipc::EngineState::Created => "created",
        ipc::EngineState::Initialized => "initialized",
        ipc::EngineState::Configured => "configured",
        ipc::EngineState::Running => "running",
        ipc::EngineState::Failed => "failed",
    }
}

pub fn format_fault(fault: &ipc::ServiceFault) -> String {
    if fault.address.is_empty() {
        format!("{:?}: {}", fault.service, fault.message)
    } else {
        format!("{:?} ({}): {}", fault.service, fault.address, fault.message)
    }
}

pub fn general_from_ipc(state: &ipc::GeneralState) -> GeneralConfig {
    GeneralConfig {
        mode: tunnel_mode_from_ipc(state.mode),
        log_level: log_level_from_ipc(state.log_level),
        mixed_port: state.mixed_port,
        allow_lan: state.allow_lan,
        ipv6: state.ipv6,
        tcp_concurrent: state.tcp_concurrent,
        find_process_mode: find_process_mode_from_ipc(state.find_process_mode),
        bind_address: (!state.bind_address.is_empty()).then(|| state.bind_address.clone()),
        lan_allowed_ips: state.lan_allowed_ips.clone(),
        lan_disallowed_ips: state.lan_disallowed_ips.clone(),
        tun: TunConfig {
            enable: state.tun.enable,
            device: (!state.tun.device.is_empty()).then(|| state.tun.device.clone()),
            auto_route: Some(state.tun.auto_route),
        },
    }
}

/// 将领域 `GeneralPatch` 映射为上游 `config.patch` 参数。
///
/// 上游 `TunPatch.enable` 为必填 `bool`，当补丁仅修改 `device`/`auto_route` 时继承当前 `current_tun_enable`。
pub fn patch_to_ipc(patch: &GeneralPatch, current_tun_enable: bool) -> ipc::ConfigPatchParams {
    ipc::ConfigPatchParams {
        mode: patch.mode.map(tunnel_mode_to_ipc),
        log_level: patch.log_level.map(log_level_to_ipc),
        mixed_port: patch.mixed_port,
        allow_lan: patch.allow_lan,
        ipv6: patch.ipv6,
        tcp_concurrent: patch.tcp_concurrent,
        find_process_mode: patch
            .find_process_mode
            .as_deref()
            .and_then(find_process_mode_to_ipc),
        bind_address: patch.bind_address.clone(),
        lan_allowed_ips: patch.lan_allowed_ips.clone(),
        lan_disallowed_ips: patch.lan_disallowed_ips.clone(),
        tun: patch.tun.as_ref().map(|t| ipc::TunPatch {
            enable: t.enable.unwrap_or(current_tun_enable),
            device: t.device.clone(),
            auto_route: t.auto_route,
        }),
        ..ipc::ConfigPatchParams::default()
    }
}

pub fn catalog_from_ipc(
    groups_resp: &ipc::ProxyGroups,
    states: Option<&ipc::ProxyStates>,
) -> ProxyCatalog {
    let state_map: HashMap<&str, &ipc::ProxyState> = states
        .map(|s| s.proxies.iter().map(|p| (p.name.as_str(), p)).collect())
        .unwrap_or_default();

    let mut group_by_name: HashMap<&str, &ipc::GroupInfo> = groups_resp
        .groups
        .iter()
        .map(|g| (g.name.as_str(), g))
        .collect();

    let mut groups = Vec::with_capacity(groups_resp.groups.len());
    // 优先按内核声明的 `order` 排列策略组，再追加未出现在 order 中的分组。
    for name in &groups_resp.order {
        if let Some(g) = group_by_name.remove(name.as_str()) {
            groups.push(group_from_ipc(g));
        }
    }
    for g in &groups_resp.groups {
        if group_by_name.remove(g.name.as_str()).is_some() {
            groups.push(group_from_ipc(g));
        }
    }

    let nodes = groups_resp
        .nodes
        .iter()
        .map(|n| node_from_ipc(n, state_map.get(n.name.as_str()).copied()))
        .collect();

    ProxyCatalog {
        groups,
        nodes,
        missing_nodes: Default::default(),
    }
}

fn group_from_ipc(g: &ipc::GroupInfo) -> ProxyGroup {
    ProxyGroup {
        name: g.name.clone(),
        group_type: ProxyGroupType::from_raw(&g.group_type),
        now: g.now.clone().filter(|s| !s.is_empty()),
        fixed: g.fixed.clone().filter(|s| !s.is_empty()),
        members: g.all.clone().unwrap_or_default(),
    }
}

fn node_from_ipc(n: &ipc::NodeInfo, state: Option<&ipc::ProxyState>) -> ProxyNode {
    let delay_ms = state
        .and_then(|s| s.history.last())
        .map(|rec| u32::from(rec.delay))
        .filter(|&ms| ms > 0);
    ProxyNode {
        name: n.name.clone(),
        node_type: n.node_type.clone(),
        udp: state.is_some_and(|s| s.udp),
        alive: state.is_none_or(|s| s.alive),
        delay_ms,
    }
}

/// 将 `proxy.watch` 推送的增量 `ProxyDelta` 合并至当前 `ProxyCatalog`。
pub fn apply_proxy_delta(catalog: &mut ProxyCatalog, delta: &ipc::ProxyDelta) {
    if !delta.removed.is_empty() {
        let removed: HashSet<&str> = delta.removed.iter().map(String::as_str).collect();
        catalog
            .groups
            .retain(|g| !removed.contains(g.name.as_str()));
        catalog.nodes.retain(|n| !removed.contains(n.name.as_str()));
    }

    for g in &delta.groups {
        let updated = group_from_ipc(g);
        if let Some(existing) = catalog.groups.iter_mut().find(|x| x.name == updated.name) {
            *existing = updated;
        } else {
            catalog.groups.push(updated);
        }
    }

    for n in &delta.nodes {
        if let Some(existing) = catalog.nodes.iter_mut().find(|x| x.name == n.name) {
            existing.node_type.clone_from(&n.node_type);
        } else {
            catalog.nodes.push(node_from_ipc(n, None));
        }
    }

    if let Some(order) = &delta.order {
        let pos_map: HashMap<&str, usize> = order
            .iter()
            .enumerate()
            .map(|(idx, name)| (name.as_str(), idx))
            .collect();
        catalog
            .groups
            .sort_by_key(|g| pos_map.get(g.name.as_str()).copied().unwrap_or(usize::MAX));
    }
}

pub fn connection_from_ipc(info: &ipc::ConnectionInfo) -> ConnectionItem {
    let host = info
        .host
        .as_deref()
        .filter(|s| !s.is_empty())
        .or_else(|| info.sniff_host.as_deref().filter(|s| !s.is_empty()))
        .unwrap_or_default()
        .to_string();

    ConnectionItem {
        id: info.id.to_string(),
        source_ip: info.source_ip.clone(),
        source_port: info.source_port.to_string(),
        destination_ip: info.destination_ip.clone().unwrap_or_default(),
        destination_port: info.destination_port.to_string(),
        host,
        network: match info.network {
            ipc::Network::Tcp => "tcp".to_string(),
            ipc::Network::Udp => "udp".to_string(),
        },
        connection_type: info.inbound_type.clone(),
        rule: info.rule.clone(),
        rule_payload: info.rule_payload.clone(),
        chains: info.chains.clone(),
        upload_bytes: info.upload,
        download_bytes: info.download,
        start_rfc3339: unix_millis_to_rfc3339(info.start),
        process: info.process.clone().filter(|s| !s.is_empty()),
    }
}

pub fn dns_entry_to_record(entry: &ipc::DnsEntry) -> DnsQueryRecord {
    let route_tag = if entry.cached {
        "CACHE".to_string()
    } else if !entry.upstream.is_empty() {
        entry.upstream.clone()
    } else {
        "DNS".to_string()
    };

    DnsQueryRecord {
        id: entry.id,
        domain: entry.domain.clone(),
        record_type: entry.qtype.clone(),
        answers: entry.answers.clone(),
        delay_ms: u32::try_from(entry.delay.max(0)).unwrap_or(u32::MAX),
        cached: entry.cached,
        route_tag,
        timestamp_rfc3339: unix_millis_to_rfc3339(entry.time),
    }
}

pub fn dns_query_result_from_ipc(res: &ipc::DnsQueryResult) -> DnsQueryResult {
    DnsQueryResult {
        status: u32::try_from(res.rcode.max(0)).unwrap_or(0),
        answers: res
            .answers
            .iter()
            .map(|a| DnsAnswer {
                name: a.name.clone(),
                record_type: a.rtype,
                ttl: a.ttl,
                data: a.data.clone(),
            })
            .collect(),
    }
}

pub fn log_entry_from_ipc(entry: &ipc::LogEntry) -> LogEntry {
    LogEntry {
        timestamp_rfc3339: (entry.time > 0).then(|| unix_millis_to_rfc3339(entry.time)),
        level: log_level_from_ipc(entry.level),
        message: entry.text.clone(),
    }
}

pub fn rules_from_ipc(list: &ipc::RuleList) -> Vec<RuleItem> {
    list.rules
        .iter()
        .enumerate()
        .map(|(index, r)| RuleItem {
            index,
            rule_type: r.rule_type.clone(),
            payload: r.payload.clone(),
            proxy: r.target.clone(),
            disabled: false,
        })
        .collect()
}

pub fn providers_from_ipc(list: &ipc::ProviderList) -> ProviderCatalog {
    let mut proxies = Vec::new();
    let mut rules = Vec::new();

    for p in &list.providers {
        let item = ProviderItem {
            name: p.name.clone(),
            vehicle_type: p.vehicle_type.clone(),
            count: usize::try_from(p.count).unwrap_or(usize::MAX),
            updated_at_rfc3339: p.updated_at.map(unix_millis_to_rfc3339),
            behavior: p.behavior.clone(),
            format: p.format.clone(),
            path: (!p.path.is_empty()).then(|| p.path.clone()),
            subscription_info: p
                .subscription_info
                .as_ref()
                .map(|sub| SubscriptionUserInfo {
                    upload_bytes: u64::try_from(sub.upload.max(0)).unwrap_or(0),
                    download_bytes: u64::try_from(sub.download.max(0)).unwrap_or(0),
                    total_bytes: u64::try_from(sub.total.max(0)).unwrap_or(0),
                    expire_unix: (sub.expire > 0).then_some(sub.expire as u64),
                }),
        };
        match p.kind {
            ipc::ProviderKind::Proxy => proxies.push(item),
            ipc::ProviderKind::Rule => rules.push(item),
        }
    }

    ProviderCatalog { proxies, rules }
}

pub fn mesh_status_to_tailnet(mesh: &ipc::MeshStatus) -> TailnetStatus {
    let state = match mesh.state {
        ipc::MeshState::Running => TailnetState::Running,
        ipc::MeshState::Stopped => TailnetState::Stopped,
        ipc::MeshState::Starting => TailnetState::Starting,
        ipc::MeshState::NeedsLogin => TailnetState::NeedsLogin,
        ipc::MeshState::NeedsApproval => TailnetState::NeedsApproval,
        ipc::MeshState::Failed => TailnetState::Failed,
    };

    let (login_state, login_url, login_error) = match &mesh.login {
        ipc::MeshLogin::Idle => (TailnetLoginState::Idle, None, None),
        ipc::MeshLogin::Fetching => (TailnetLoginState::Fetching, None, None),
        ipc::MeshLogin::Ready { url } => (
            TailnetLoginState::Ready,
            (!url.is_empty()).then(|| url.clone()),
            None,
        ),
        ipc::MeshLogin::Failed { error } => (
            TailnetLoginState::Failed,
            None,
            (!error.is_empty()).then(|| error.clone()),
        ),
        ipc::MeshLogin::Unknown => (TailnetLoginState::Unknown, None, None),
    };

    let error = (!mesh.error.is_empty())
        .then(|| mesh.error.clone())
        .or_else(|| login_error.clone());

    let own_ips = mesh
        .own
        .as_ref()
        .map(|p| p.addrs.clone())
        .unwrap_or_default();
    let active_exit = (!mesh.exit_node.is_empty()).then(|| mesh.exit_node.clone());

    let peers = mesh
        .peers
        .iter()
        .map(|p| {
            let is_selected_exit = active_exit
                .as_deref()
                .is_some_and(|e| e == p.id || e == p.name || e == p.dns_name);
            TailnetPeer {
                id: p.id.clone(),
                name: p.name.clone(),
                dns_name: p.dns_name.clone(),
                ips: p.addrs.clone(),
                os: p.os.clone(),
                online: p.online,
                active: p.online && (p.rx > 0 || p.tx > 0),
                direct: p.online,
                relay: None,
                exit_node: is_selected_exit,
                exit_node_option: p.exit_option,
                last_seen: p.last_seen,
                key_expiry: p.key_expiry,
                routes: p.routes.clone(),
                rx_bytes: p.rx,
                tx_bytes: p.tx,
            }
        })
        .collect();

    TailnetStatus {
        network: match mesh.network {
            ipc::MeshNetwork::Tailscale => "tailscale".to_string(),
        },
        state,
        login_state,
        login_url,
        login_error,
        error,
        name: (!mesh.name.is_empty()).then(|| mesh.name.clone()),
        own_ips,
        exit_node: active_exit,
        peers,
    }
}

pub fn mesh_ping_from_ipc(addr: String, res: &ipc::MeshPingResult) -> TailnetPingResult {
    let path = match res.path {
        ipc::MeshPath::Direct => TailnetPingPath::Direct,
        ipc::MeshPath::Relay => TailnetPingPath::Relay,
        ipc::MeshPath::Peer => TailnetPingPath::Peer,
    };
    TailnetPingResult {
        addr,
        latency_us: res.latency_us,
        path,
        via: res.via.clone(),
    }
}

pub fn mitm_cert_to_ca_info(cert: &ipc::MitmCertificate) -> Option<MitmCaInfo> {
    cert.certificate.as_ref().map(|info| MitmCaInfo {
        installed: !info.pem.is_empty(),
        subject: (!info.subject.is_empty()).then(|| info.subject.clone()),
        fingerprint: (!info.fingerprint.is_empty()).then(|| info.fingerprint.clone()),
        not_before: (!info.not_before.is_empty()).then(|| info.not_before.clone()),
        not_after: (!info.not_after.is_empty()).then(|| info.not_after.clone()),
        pem: (!info.pem.is_empty()).then(|| info.pem.clone()),
    })
}

pub fn mitm_summary_from_ipc(summary: &ipc::MitmExchangeSummary) -> MitmExchangeSummary {
    MitmExchangeSummary {
        id: summary.id.to_string(),
        method: summary.method.clone(),
        host: summary.host.clone(),
        path: summary.path.clone(),
        status: (summary.status > 0)
            .then(|| u16::try_from(summary.status).ok())
            .flatten(),
        duration_ms: (summary.duration >= 0)
            .then(|| u32::try_from(summary.duration).ok())
            .flatten(),
        timestamp: (!summary.start.is_empty()).then(|| summary.start.clone()),
        error: (!summary.error.is_empty()).then(|| summary.error.clone()),
        connection_id: summary.connection_id,
        rewritten: summary.rewritten,
        content_type: (!summary.content_type.is_empty()).then(|| summary.content_type.clone()),
        request_size: u64::try_from(summary.request_size).unwrap_or(0),
        response_size: u64::try_from(summary.response_size).unwrap_or(0),
    }
}

/// 将上游 `core.stats(view: "detail")` 转换为纯领域 `CoreMemoryDetail`，仅映射实际存在的字段。
pub fn core_stats_to_memory_detail(stats: &ipc::CoreStats) -> CoreMemoryDetail {
    let map_budget = |b: &ipc::Budget| MemoryBudget {
        used: b.used,
        limit: b.limit,
    };
    let process = stats.process.as_ref();
    let mitm = stats.mitm.as_ref();
    let conns = stats.connections.as_ref();
    let dns = stats.dns.as_ref();
    let rules = stats.rules.as_ref();
    let runtime = stats.runtime.as_ref();
    CoreMemoryDetail {
        rss_bytes: stats.rss,
        rss_anon_bytes: process.and_then(|p| p.rss_anon_bytes),
        rss_file_bytes: process.and_then(|p| p.rss_file_bytes),
        rss_shmem_bytes: process.and_then(|p| p.rss_shmem_bytes),
        physical_footprint_bytes: process.and_then(|p| p.physical_footprint_bytes),
        private_commit_bytes: process.and_then(|p| p.private_commit_bytes),
        native_heap_in_use_bytes: process.and_then(|p| p.native_heap_in_use_bytes),
        native_heap_reserved_bytes: process.and_then(|p| p.native_heap_reserved_bytes),
        shared_idle_bytes: stats.shared_idle_bytes,
        mitm_capture: mitm.and_then(|m| m.capture_bytes.as_ref()).map(map_budget),
        mitm_body: mitm.and_then(|m| m.body_bytes.as_ref()).map(map_budget),
        mitm_cached_leaf_count: mitm.and_then(|m| m.cached_leaf_count),
        mitm_cached_leaf_der_bytes: mitm.and_then(|m| m.cached_leaf_der_bytes),
        connections_open: conns.map(|c| c.open),
        udp_flows: conns.map(|c| c.udp_flows),
        nat_slots: conns.map(|c| c.nat_slots),
        connection_record_estimated_bytes: conns.and_then(|c| c.record_estimated_bytes),
        udp_state_estimated_bytes: conns.and_then(|c| c.udp_state_estimated_bytes),
        dns_main_cache: dns.map(|d| map_budget(&d.main_cache)),
        dns_cache_entries: dns.and_then(|d| d.cache_entries),
        dns_cache_storage_estimated_bytes: dns.and_then(|d| d.cache_storage_estimated_bytes),
        dns_fake_ip_v4: dns.and_then(|d| d.fake_ip_v4.as_ref()).map(map_budget),
        dns_fake_ip_v6: dns.and_then(|d| d.fake_ip_v6.as_ref()).map(map_budget),
        dns_fake_ip_storage_estimated_bytes: dns.and_then(|d| d.fake_ip_storage_estimated_bytes),
        rules_main_table_bytes: rules.map(|r| r.main_table_bytes),
        rules_main_count: rules.and_then(|r| r.main_count),
        rules_program_estimated_bytes: rules.and_then(|r| r.program_estimated_bytes),
        rules_provider_estimated_bytes: rules.and_then(|r| r.provider_estimated_bytes),
        rules_provider_count: rules.and_then(|r| r.provider_count),
        tailscale_go_bytes: stats.tailscale.as_ref().map(|t| t.go_bytes),
        runtime_workers: runtime.map(|r| r.workers),
        runtime_alive_tasks: runtime.map(|r| r.alive_tasks),
        runtime_global_queue_depth: runtime.map(|r| r.global_queue_depth),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mesh_status_and_ping_convert_all_fields() {
        let raw = ipc::MeshStatus {
            network: ipc::MeshNetwork::Tailscale,
            state: ipc::MeshState::NeedsLogin,
            login: ipc::MeshLogin::Ready {
                url: "https://login.example.com/123".into(),
            },
            error: String::new(),
            name: "my-tailnet".into(),
            own: Some(ipc::MeshPeer {
                id: "self".into(),
                addrs: vec!["100.64.0.1".into()],
                ..ipc::MeshPeer::default()
            }),
            exit_node: "peer-1".into(),
            peers: vec![ipc::MeshPeer {
                id: "peer-1".into(),
                name: "router".into(),
                dns_name: "router.example.ts.net.".into(),
                addrs: vec!["100.64.0.2".into()],
                os: "linux".into(),
                online: true,
                exit_option: true,
                last_seen: 1_700_000_000_000,
                key_expiry: 1_800_000_000_000,
                routes: vec!["10.0.0.0/24".into()],
                rx: 512,
                tx: 1024,
            }],
        };

        let converted = mesh_status_to_tailnet(&raw);
        assert_eq!(converted.state, TailnetState::NeedsLogin);
        assert_eq!(converted.login_state, TailnetLoginState::Ready);
        assert_eq!(
            converted.login_url.as_deref(),
            Some("https://login.example.com/123")
        );
        assert_eq!(converted.own_ips, vec!["100.64.0.1"]);
        assert_eq!(converted.peers.len(), 1);
        let peer = &converted.peers[0];
        assert_eq!(peer.os, "linux");
        assert_eq!(peer.last_seen, 1_700_000_000_000);
        assert_eq!(peer.key_expiry, 1_800_000_000_000);
        assert_eq!(peer.routes, vec!["10.0.0.0/24"]);
        assert!(peer.exit_node);

        let failed_login = ipc::MeshStatus {
            login: ipc::MeshLogin::Failed {
                error: "rate limited".into(),
            },
            ..ipc::MeshStatus::default()
        };
        let failed = mesh_status_to_tailnet(&failed_login);
        assert_eq!(failed.login_state, TailnetLoginState::Failed);
        assert_eq!(failed.login_error.as_deref(), Some("rate limited"));

        let ping = mesh_ping_from_ipc(
            "100.64.0.2".into(),
            &ipc::MeshPingResult {
                latency_us: 2_350,
                path: ipc::MeshPath::Relay,
                via: "tok".into(),
            },
        );
        assert_eq!(ping.addr, "100.64.0.2");
        assert_eq!(ping.latency_us, 2_350);
        assert_eq!(ping.path, TailnetPingPath::Relay);
        assert_eq!(ping.via, "tok");
    }

    #[test]
    fn core_stats_detail_converts_only_present_fields() {
        let stats = ipc::CoreStats {
            rss: 4096,
            process: Some(ipc::ProcessStats {
                rss_anon_bytes: Some(2048),
                physical_footprint_bytes: Some(5120),
                ..ipc::ProcessStats::default()
            }),
            mitm: Some(ipc::MitmStats {
                capture_bytes: Some(ipc::Budget {
                    used: 100,
                    limit: 1024,
                }),
                body_bytes: None,
                cached_leaf_count: Some(3),
                cached_leaf_der_bytes: Some(900),
            }),
            dns: Some(ipc::DnsStats {
                main_cache: ipc::Budget {
                    used: 10,
                    limit: 500,
                },
                cache_entries: Some(10),
                ..ipc::DnsStats::default()
            }),
            tailscale: Some(ipc::TailscaleStats { go_bytes: 256 }),
            runtime: Some(ipc::RuntimeStats {
                workers: 2,
                alive_tasks: 7,
                global_queue_depth: 1,
            }),
            ..ipc::CoreStats::default()
        };
        let detail = core_stats_to_memory_detail(&stats);
        assert_eq!(detail.rss_bytes, 4096);
        assert_eq!(detail.rss_anon_bytes, Some(2048));
        assert_eq!(detail.rss_file_bytes, None);
        assert_eq!(
            detail.mitm_capture,
            Some(MemoryBudget {
                used: 100,
                limit: 1024
            })
        );
        assert_eq!(detail.mitm_body, None);
        assert_eq!(
            detail.dns_main_cache,
            Some(MemoryBudget {
                used: 10,
                limit: 500
            })
        );
        assert_eq!(detail.tailscale_go_bytes, Some(256));
        assert_eq!(detail.connections_open, None);
        assert_eq!(detail.runtime_alive_tasks, Some(7));
    }
}
