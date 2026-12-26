//! 统一核心配置覆写领域模型（`overrides.yaml`）。
//!
//! 所有托管字段均使用 `Option<T>` 选择性覆写语义：
//! - `None` 表示不覆写该键，运行时沿用当前订阅 YAML 原值；
//! - `Some(v)` 表示写入 `overrides.yaml` 并在构建 `active.yaml` 时覆盖订阅同名键。
//!
//! 本模块不引入任何 YAML/文件系统/网络依赖，纯数据结构与校验/脱敏逻辑。

use std::collections::{BTreeMap, HashMap};

use serde::{Deserialize, Serialize};

/// 通用设置覆写（顶层键：`Tools -> General`）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GeneralOverrides {
    #[serde(default)]
    pub mixed_port: Option<u16>,
    #[serde(default)]
    pub port: Option<u16>,
    #[serde(default)]
    pub socks_port: Option<u16>,
    #[serde(default)]
    pub redir_port: Option<u16>,
    #[serde(default)]
    pub tproxy_port: Option<u16>,
    #[serde(default)]
    pub allow_lan: Option<bool>,
    #[serde(default)]
    pub bind_address: Option<String>,
    #[serde(default)]
    pub ipv6: Option<bool>,
    #[serde(default)]
    pub tcp_concurrent: Option<bool>,
    #[serde(default)]
    pub unified_delay: Option<bool>,
    #[serde(default)]
    pub find_process_mode: Option<String>,
    #[serde(default)]
    pub global_ua: Option<String>,
    #[serde(default)]
    pub append_system_dns: Option<bool>,
    #[serde(default)]
    pub hosts: Option<BTreeMap<String, String>>,
    /// 入站代理鉴权条目（`user:password`）；UI 展示与日志输出必须经 `mask_auth_entry` 脱敏。
    #[serde(default)]
    pub authentication: Option<Vec<String>>,
    #[serde(default)]
    pub skip_auth_prefixes: Option<Vec<String>>,
    #[serde(default)]
    pub test_url: Option<String>,
    #[serde(default)]
    pub delay_test_timeout: Option<u32>,
    #[serde(default)]
    pub close_connections: Option<bool>,
    #[serde(default)]
    pub traffic_statistics: Option<bool>,
    #[serde(default)]
    pub only_statistics_proxy: Option<bool>,
    #[serde(default)]
    pub open_logs: Option<bool>,
    #[serde(default)]
    pub check_certificate: Option<bool>,
    #[serde(default)]
    pub log_level: Option<String>,
}

/// 网络增强覆写（顶层键：`Tools -> Network`）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct NetworkOverrides {
    #[serde(default)]
    pub routing_mark: Option<u32>,
    #[serde(default)]
    pub interface_name: Option<String>,
    #[serde(default)]
    pub disable_keep_alive: Option<bool>,
    #[serde(default)]
    pub keep_alive_idle: Option<u32>,
    #[serde(default)]
    pub keep_alive_interval: Option<u32>,
    #[serde(default)]
    pub bypass_domain: Option<Vec<String>>,
}

/// 虚拟网卡 TUN 覆写（`tun:` 节，含基础选项与 14 项关键覆写）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TunOverrides {
    #[serde(default)]
    pub enable: Option<bool>,
    #[serde(default)]
    pub device: Option<String>,
    #[serde(default)]
    pub stack: Option<String>,
    #[serde(default)]
    pub auto_route: Option<bool>,
    #[serde(default)]
    pub auto_detect_interface: Option<bool>,
    // 以下 14 项对应 FlClash `config/tun.dart` 全部关键覆写字段
    #[serde(default)]
    pub mtu: Option<u32>,
    #[serde(default)]
    pub congestion_controller: Option<String>,
    #[serde(default)]
    pub strict_route: Option<bool>,
    #[serde(default)]
    pub route_address: Option<Vec<String>>,
    #[serde(default)]
    pub route_exclude_address: Option<Vec<String>>,
    #[serde(default)]
    pub dns_hijack: Option<Vec<String>>,
    #[serde(default)]
    pub udp_timeout: Option<u32>,
    #[serde(default)]
    pub disable_icmp_forwarding: Option<bool>,
    #[serde(default)]
    pub include_interface: Option<Vec<String>>,
    #[serde(default)]
    pub exclude_interface: Option<Vec<String>>,
    #[serde(default)]
    pub include_uid: Option<Vec<u32>>,
    #[serde(default)]
    pub exclude_uid: Option<Vec<u32>>,
    #[serde(default)]
    pub exclude_src_port: Option<Vec<String>>,
    #[serde(default)]
    pub exclude_dst_port: Option<Vec<String>>,
}

/// DNS 覆写（`dns:` 节，完整覆盖核心选项 12 项 + Fake-IP 5 项 + Nameserver 9 项 + Fallback Filter 5 项）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DnsOverrides {
    // 核心选项（12 项）
    #[serde(default)]
    pub enable: Option<bool>,
    #[serde(default)]
    pub listen: Option<String>,
    #[serde(default)]
    pub listen_routing_mark: Option<u32>,
    #[serde(default)]
    pub use_hosts: Option<bool>,
    #[serde(default)]
    pub use_system_hosts: Option<bool>,
    #[serde(default)]
    pub ipv6: Option<bool>,
    #[serde(default)]
    pub ipv6_timeout: Option<u32>,
    #[serde(default)]
    pub respect_rules: Option<bool>,
    #[serde(default)]
    pub prefer_h3: Option<bool>,
    #[serde(default)]
    pub cache_algorithm: Option<String>,
    #[serde(default)]
    pub cache_max_size: Option<u32>,
    #[serde(default)]
    pub enhanced_mode: Option<String>,

    // Fake-IP（5 项）
    #[serde(default)]
    pub fake_ip_range: Option<String>,
    #[serde(default)]
    pub fake_ip_range6: Option<String>,
    #[serde(default)]
    pub fake_ip_filter: Option<Vec<String>>,
    #[serde(default)]
    pub fake_ip_filter_mode: Option<String>,
    #[serde(default)]
    pub fake_ip_ttl: Option<u32>,

    // Nameserver（9 项）
    #[serde(default)]
    pub default_nameserver: Option<Vec<String>>,
    #[serde(default)]
    pub nameserver_policy: Option<BTreeMap<String, String>>,
    #[serde(default)]
    pub nameserver: Option<Vec<String>>,
    #[serde(default)]
    pub fallback: Option<Vec<String>>,
    #[serde(default)]
    pub fallback_lazy_query: Option<bool>,
    #[serde(default)]
    pub proxy_server_nameserver: Option<Vec<String>>,
    #[serde(default)]
    pub proxy_server_nameserver_policy: Option<BTreeMap<String, String>>,
    #[serde(default)]
    pub direct_nameserver: Option<Vec<String>>,
    #[serde(default)]
    pub direct_nameserver_follow_policy: Option<bool>,

    // Fallback Filter（5 项，`dns.fallback-filter:`）
    #[serde(default)]
    pub fallback_filter_geoip: Option<bool>,
    #[serde(default)]
    pub fallback_filter_geoip_code: Option<String>,
    #[serde(default)]
    pub fallback_filter_geosite: Option<Vec<String>>,
    #[serde(default)]
    pub fallback_filter_ipcidr: Option<Vec<String>>,
    #[serde(default)]
    pub fallback_filter_domain: Option<Vec<String>>,
}

/// 域名嗅探 Sniffer 覆写（`sniffer:` 节，全部 11 项）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SnifferOverrides {
    #[serde(default)]
    pub enable: Option<bool>,
    #[serde(default)]
    pub override_destination: Option<bool>,
    #[serde(default)]
    pub force_dns_mapping: Option<bool>,
    #[serde(default)]
    pub parse_pure_ip: Option<bool>,
    #[serde(default)]
    pub force_domain: Option<Vec<String>>,
    #[serde(default)]
    pub skip_domain: Option<Vec<String>>,
    #[serde(default)]
    pub skip_src_address: Option<Vec<String>>,
    #[serde(default)]
    pub skip_dst_address: Option<Vec<String>>,
    #[serde(default)]
    pub sniff_http_ports: Option<Vec<String>>,
    #[serde(default)]
    pub sniff_tls_ports: Option<Vec<String>>,
    #[serde(default)]
    pub sniff_quic_ports: Option<Vec<String>>,
}

/// NTP 时间同步覆写（`ntp:` 节，全部 6 项）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct NtpOverrides {
    #[serde(default)]
    pub enable: Option<bool>,
    #[serde(default)]
    pub server: Option<String>,
    #[serde(default)]
    pub port: Option<u16>,
    #[serde(default)]
    pub interval: Option<u32>,
    #[serde(default)]
    pub dialer_proxy: Option<String>,
    #[serde(default)]
    pub write_to_system: Option<bool>,
}

/// 统一配置覆写聚合快照（附带只读/快速编辑所需的 `overrides.yaml` 文本）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConfigOverrides {
    #[serde(default)]
    pub general: GeneralOverrides,
    #[serde(default)]
    pub network: NetworkOverrides,
    #[serde(default)]
    pub tun: TunOverrides,
    #[serde(default)]
    pub dns: DnsOverrides,
    #[serde(default)]
    pub sniffer: SnifferOverrides,
    #[serde(default)]
    pub ntp: NtpOverrides,
    /// 当前磁盘上完整的 `overrides.yaml` 原文，用于 YAML 快速编辑与无损回显。
    #[serde(default)]
    pub raw_yaml: String,
}

/// 保存覆写配置并尝试热重载后的结构化结果。
///
/// 当 `overrides.yaml` 原子落盘成功但引擎未启动或热重载失败时，
/// 仍返回 `Ok(ConfigOverrideSaveResult)` 并在 `reload_warning` 中给出明确原因，不丢弃持久化。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConfigOverrideSaveResult {
    pub overrides: ConfigOverrides,
    pub reload_applied: bool,
    #[serde(default)]
    pub reload_warning: Option<String>,
}

/// 校验多端口覆写是否存在非零重复端口冲突，返回人类可读的冲突说明列表。
pub fn validate_port_conflicts(general: &GeneralOverrides) -> Vec<String> {
    let entries: [(&str, Option<u16>); 5] = [
        ("mixed-port", general.mixed_port),
        ("port", general.port),
        ("socks-port", general.socks_port),
        ("redir-port", general.redir_port),
        ("tproxy-port", general.tproxy_port),
    ];

    let mut by_port: HashMap<u16, Vec<&'static str>> = HashMap::new();
    for (name, val) in entries {
        if let Some(port) = val
            && port > 0
        {
            by_port.entry(port).or_default().push(name);
        }
    }

    let mut conflicts: Vec<(u16, Vec<&'static str>)> = by_port
        .into_iter()
        .filter(|(_, names)| names.len() > 1)
        .collect();
    conflicts.sort_by_key(|(port, _)| *port);

    conflicts
        .into_iter()
        .map(|(port, names)| format!("port {port} conflicts between {}", names.join(" & ")))
        .collect()
}

/// 脱敏单条 `user:password` 入站鉴权条目，仅保留用户名与固定星号占位。
pub fn mask_auth_entry(entry: &str) -> String {
    let trimmed = entry.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    match trimmed.split_once(':') {
        Some((user, _pass)) => format!("{user}:****"),
        None => "****".to_owned(),
    }
}

/// 将鉴权条目列表脱敏为紧凑展示文本（永不输出明文密码）。
pub fn format_masked_auth_list(entries: &[String]) -> String {
    entries
        .iter()
        .map(|e| mask_auth_entry(e))
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(", ")
}

/// 在返回给前端或写入日志的错误文本中脱敏 `authentication` 里的密码片段。
pub fn redact_auth_secrets(message: &str, auth_entries: Option<&[String]>) -> String {
    let Some(entries) = auth_entries else {
        return message.to_owned();
    };
    let mut out = message.to_owned();
    for entry in entries {
        let trimmed = entry.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some((_, pass)) = trimmed.split_once(':')
            && !pass.is_empty()
        {
            out = out.replace(pass, "***");
        }
        out = out.replace(trimmed, &mask_auth_entry(trimmed));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_non_zero_port_conflicts_and_allows_zero_disabled_ports() {
        let mut general = GeneralOverrides {
            mixed_port: Some(7890),
            port: Some(0),
            socks_port: Some(0),
            redir_port: Some(7892),
            tproxy_port: None,
            ..GeneralOverrides::default()
        };
        assert!(validate_port_conflicts(&general).is_empty());

        general.socks_port = Some(7890);
        let conflicts = validate_port_conflicts(&general);
        assert_eq!(conflicts.len(), 1);
        assert!(conflicts[0].contains("7890"));
        assert!(conflicts[0].contains("mixed-port"));
        assert!(conflicts[0].contains("socks-port"));
    }

    #[test]
    fn masks_and_redacts_auth_passwords() {
        assert_eq!(mask_auth_entry("alice:s3cr3t"), "alice:****");
        assert_eq!(mask_auth_entry("tokenonly"), "****");
        let entries = vec!["alice:s3cr3t".to_owned(), "bob:p@ss".to_owned()];
        assert_eq!(format_masked_auth_list(&entries), "alice:****, bob:****");
        let redacted = redact_auth_secrets("failed auth for alice:s3cr3t (s3cr3t)", Some(&entries));
        assert!(!redacted.contains("s3cr3t"));
        assert!(redacted.contains("alice:"));
    }
}
