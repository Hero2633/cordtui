//! `overrides.yaml` 统一核心覆写配置（General / Network / TUN / DNS / Sniffer / NTP）的无损读写与校验。
//!
//! 设计约束：
//! - 保留 `mitm:` 节以及用户在 `overrides.yaml` 中自行编写的任意其他顶级键与未托管子键；
//! - 仅对 `Option::Some` 写入对应键，`Option::None` 移除该托管键，确保未修改的订阅原值不被覆盖；
//! - 始终剥离外部控制器键（`external-controller*`、`secret`），防止意外暴露未鉴权控制端口；
//! - 拒绝符号链接并采用原子落盘。

use crate::StorePaths;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use cordtui_domain::{
    BackendError, ConfigOverrides, DnsOverrides, GeneralOverrides, GeneralPatch, NetworkOverrides,
    NtpOverrides, SnifferOverrides, TunOverrides, validate_port_conflicts,
};
use serde_yaml_ng::{Mapping, Value};

use crate::error::ProfileStoreError;
use crate::fs_ops::{atomic_write_no_symlink, read_optional_string_no_symlink};

/// 始终从 `overrides.yaml` 中剥离的外部控制器键。
const STRIPPED_CONTROLLER_KEYS: &[&str] = &[
    "external-controller",
    "external-controller-tls",
    "external-controller-unix",
    "external-controller-pipe",
    "secret",
];

/// 从 `overrides.yaml` 文本解析统一覆写配置；缺失或空文件返回全 `None` 默认值。
pub fn parse_config_overrides_yaml(
    raw_override: Option<&str>,
) -> Result<ConfigOverrides, ProfileStoreError> {
    let Some(raw) = raw_override else {
        return Ok(ConfigOverrides::default());
    };
    let cleaned = raw.strip_prefix('\u{feff}').unwrap_or(raw);
    if cleaned.trim().is_empty() {
        return Ok(ConfigOverrides {
            raw_yaml: cleaned.to_owned(),
            ..ConfigOverrides::default()
        });
    }

    let parsed: Value = serde_yaml_ng::from_str(cleaned).map_err(ProfileStoreError::yaml_syntax)?;
    let root_map = match parsed {
        Value::Null => {
            return Ok(ConfigOverrides {
                raw_yaml: cleaned.to_owned(),
                ..ConfigOverrides::default()
            });
        }
        Value::Mapping(map) => map,
        _ => {
            return Err(ProfileStoreError::InvalidYaml {
                message: "overrides.yaml root must be a YAML mapping".into(),
            });
        }
    };

    let general = parse_general(&root_map);
    let network = parse_network(&root_map);
    let tun = get_map(&root_map, "tun").map(parse_tun).unwrap_or_default();
    let dns = get_map(&root_map, "dns").map(parse_dns).unwrap_or_default();
    let sniffer = get_map(&root_map, "sniffer")
        .map(parse_sniffer)
        .unwrap_or_default();
    let ntp = get_map(&root_map, "ntp").map(parse_ntp).unwrap_or_default();

    Ok(ConfigOverrides {
        general,
        network,
        tun,
        dns,
        sniffer,
        ntp,
        raw_yaml: cleaned.to_owned(),
    })
}

/// 将 `ConfigOverrides` 无损合并到现有 `overrides.yaml` 文本中：
/// - 保留 `mitm:` 与任何非托管顶级/子级键；
/// - 校验多端口冲突；
/// - 剥离外部控制器键。
pub fn apply_config_overrides_yaml(
    existing_raw: Option<&str>,
    overrides: &ConfigOverrides,
) -> Result<String, ProfileStoreError> {
    let conflicts = validate_port_conflicts(&overrides.general);
    if !conflicts.is_empty() {
        return Err(ProfileStoreError::InvalidYaml {
            message: format!("port conflict: {}", conflicts.join("; ")),
        });
    }

    let mut root_map = parse_root_mapping(existing_raw)?;

    apply_general(&mut root_map, &overrides.general);
    apply_network(&mut root_map, &overrides.network);
    apply_section(&mut root_map, "tun", |m| apply_tun(m, &overrides.tun));
    apply_section(&mut root_map, "dns", |m| apply_dns(m, &overrides.dns));
    apply_section(&mut root_map, "sniffer", |m| {
        apply_sniffer(m, &overrides.sniffer)
    });
    apply_section(&mut root_map, "ntp", |m| apply_ntp(m, &overrides.ntp));

    strip_controller_keys(&mut root_map);

    if root_map.is_empty() {
        return Ok(String::new());
    }

    serde_yaml_ng::to_string(&Value::Mapping(root_map)).map_err(|err| {
        ProfileStoreError::InvalidYaml {
            message: format!("failed to serialize overrides.yaml: {err}"),
        }
    })
}

/// 校验并净化用户直接编辑的原始 `overrides.yaml` 文本：
/// - 校验 YAML 合法性与顶层必须为 Mapping（允许空文档清空全部覆写）；
/// - 自动剥离外部控制器键；
/// - 解析并校验多端口冲突，返回规范化 YAML 文本与解析后的 `ConfigOverrides`。
pub fn sanitize_raw_overrides_yaml(
    raw_yaml: &str,
) -> Result<(String, ConfigOverrides), ProfileStoreError> {
    let mut root_map = parse_root_mapping(Some(raw_yaml))?;
    strip_controller_keys(&mut root_map);

    let sanitized = if root_map.is_empty() {
        String::new()
    } else {
        serde_yaml_ng::to_string(&Value::Mapping(root_map)).map_err(|err| {
            ProfileStoreError::InvalidYaml {
                message: format!("failed to serialize overrides.yaml: {err}"),
            }
        })?
    };

    let parsed = parse_config_overrides_yaml(Some(&sanitized))?;
    let conflicts = validate_port_conflicts(&parsed.general);
    if !conflicts.is_empty() {
        return Err(ProfileStoreError::InvalidYaml {
            message: format!("port conflict: {}", conflicts.join("; ")),
        });
    }

    Ok((sanitized, parsed))
}

/// 拒绝符号链接地读取 `<config_dir>/overrides.yaml` 并解析统一覆写配置。
pub fn read_config_overrides_file(config_dir: &Path) -> Result<ConfigOverrides, ProfileStoreError> {
    let path = config_dir.join("overrides.yaml");
    let raw = read_optional_string_no_symlink(config_dir, &path)?;
    parse_config_overrides_yaml(raw.as_deref())
}

/// 原子更新 `<config_dir>/overrides.yaml`，返回落盘后重新解析的 `ConfigOverrides`（含最新 `raw_yaml`）。
pub fn write_config_overrides_file(
    config_dir: &Path,
    overrides: &ConfigOverrides,
) -> Result<ConfigOverrides, ProfileStoreError> {
    let path = config_dir.join("overrides.yaml");
    let existing = read_optional_string_no_symlink(config_dir, &path)?;
    let updated = apply_config_overrides_yaml(existing.as_deref(), overrides)?;
    atomic_write_no_symlink(config_dir, &path, updated.as_bytes())?;
    parse_config_overrides_yaml(Some(&updated))
}

/// 校验并原子覆盖 `<config_dir>/overrides.yaml` 原始 YAML，返回解析后的 `ConfigOverrides`。
pub fn write_raw_overrides_yaml_file(
    config_dir: &Path,
    raw_yaml: &str,
) -> Result<ConfigOverrides, ProfileStoreError> {
    let (sanitized, parsed) = sanitize_raw_overrides_yaml(raw_yaml)?;
    let path = config_dir.join("overrides.yaml");
    atomic_write_no_symlink(config_dir, &path, sanitized.as_bytes())?;
    Ok(parsed)
}

fn is_relative_provider_path(path: &str) -> bool {
    use std::path::Component;
    let path = Path::new(path);
    path.file_name().is_some()
        && path
            .components()
            .all(|c| matches!(c, Component::Normal(_) | Component::CurDir))
}

/// 仅合并新增集合，不允许一次导入替换已有覆写或修改其他配置。
pub fn import_provider_yaml(
    config_dir: &Path,
    raw: &str,
) -> Result<ConfigOverrides, ProfileStoreError> {
    let invalid = |message: &str| ProfileStoreError::InvalidInput {
        message: message.into(),
    };
    if raw.len() > 65536 {
        return Err(invalid("provider YAML exceeds 64 KiB"));
    }
    let incoming = parse_root_mapping(Some(raw))?;
    if incoming.is_empty() {
        return Err(invalid("empty provider YAML"));
    }
    let existing = read_optional_string_no_symlink(config_dir, &config_dir.join("overrides.yaml"))?;
    let mut root = parse_root_mapping(existing.as_deref())?;
    for (key, entries) in incoming {
        let rules = match key.as_str() {
            Some("rule-providers") => true,
            Some("proxy-providers") => false,
            _ => return Err(invalid("expected proxy-providers or rule-providers")),
        };
        let entries = entries
            .as_mapping()
            .filter(|m| !m.is_empty())
            .ok_or_else(|| invalid("expected named providers"))?;
        let dst = root
            .entry(key)
            .or_insert_with(|| Value::Mapping(Mapping::new()))
            .as_mapping_mut()
            .ok_or_else(|| invalid("existing provider section is not a mapping"))?;
        for (name, def) in entries {
            if name.as_str().is_none_or(|s| s.trim().is_empty()) || dst.contains_key(name) {
                return Err(invalid("missing or duplicate provider name"));
            }
            if rules
                && !matches!(
                    def["behavior"].as_str(),
                    Some("domain" | "ipcidr" | "classical")
                )
            {
                return Err(invalid("invalid rule provider behavior"));
            }
            if let Some(path) = def["path"].as_str()
                && !is_relative_provider_path(path)
            {
                return Err(invalid("expected relative provider path"));
            }
            match def["type"].as_str() {
                Some("http") => {
                    crate::geo_override::validate_geo_url(def["url"].as_str().unwrap_or_default())?;
                }
                Some("file") if def["path"].is_string() => {}
                Some("inline") if def["payload"].as_sequence().is_some_and(|v| !v.is_empty()) => {}
                _ => {
                    return Err(invalid(
                        "expected http + url, file + path or inline + payload",
                    ));
                }
            }
            dst.insert(name.clone(), def.clone());
        }
    }
    let yaml =
        serde_yaml_ng::to_string(&root).map_err(|_| invalid("cannot serialize providers"))?;
    write_raw_overrides_yaml_file(config_dir, &yaml)
}

/// 对快捷操作只写本次变更的键，避免把继承值或其它未识别的 YAML 节转成永久覆写。
fn patch_yaml(raw: Option<&str>, patch: &GeneralPatch) -> Result<String, ProfileStoreError> {
    let mut root = parse_root_mapping(raw)?;
    let mut delta = Mapping::new();
    set_opt_str(&mut delta, "mode", patch.mode.map(|v| v.as_str()));
    set_opt_str(&mut delta, "log-level", patch.log_level.map(|v| v.as_str()));
    set_opt_u16(&mut delta, "mixed-port", patch.mixed_port);
    set_opt_bool(&mut delta, "allow-lan", patch.allow_lan);
    set_opt_bool(&mut delta, "tcp-concurrent", patch.tcp_concurrent);
    set_opt_bool(&mut delta, "ipv6", patch.ipv6);
    set_opt_str(
        &mut delta,
        "find-process-mode",
        patch.find_process_mode.as_deref(),
    );
    set_opt_str(&mut delta, "bind-address", patch.bind_address.as_deref());
    set_opt_str_list(
        &mut delta,
        "lan-allowed-ips",
        patch.lan_allowed_ips.as_deref(),
    );
    set_opt_str_list(
        &mut delta,
        "lan-disallowed-ips",
        patch.lan_disallowed_ips.as_deref(),
    );
    if let Some(tun) = &patch.tun {
        apply_section(&mut delta, "tun", |m| {
            set_opt_bool(m, "enable", tun.enable);
            set_opt_bool(m, "auto-route", tun.auto_route);
            set_opt_str(m, "device", tun.device.as_deref());
        });
    }
    strip_controller_keys(&mut root);
    let mut merged = Value::Mapping(root);
    crate::merge::deep_merge_yaml(&mut merged, Value::Mapping(delta));
    let yaml = serde_yaml_ng::to_string(&merged).map_err(|e| ProfileStoreError::InvalidYaml {
        message: e.to_string(),
    })?;
    let conflicts = validate_port_conflicts(&parse_config_overrides_yaml(Some(&yaml))?.general);
    if !conflicts.is_empty() {
        return Err(ProfileStoreError::InvalidInput {
            message: conflicts.join(", "),
        });
    }
    Ok(yaml)
}

/// 调用方持有配置事务。只修改上次生效文件的相应字段，不能顺带激活尚未应用的扩展。
pub async fn persist_general_patch(
    paths: StorePaths,
    validator: PathBuf,
    patch: GeneralPatch,
) -> Result<ConfigOverrides, BackendError> {
    let (saved, active) = tokio::task::spawn_blocking(move || -> Result<_, ProfileStoreError> {
        let dir = &paths.config_dir;
        let raw = read_optional_string_no_symlink(dir, &paths.overrides_path())?;
        let updated = patch_yaml(raw.as_deref(), &patch)?;
        let active = read_optional_string_no_symlink(dir, &paths.active_config_path)?;
        if let Some(raw) = &active {
            let applied = patch_yaml(Some(raw), &patch)?;
            atomic_write_no_symlink(dir, &paths.active_config_path, applied.as_bytes())?;
        }
        atomic_write_no_symlink(dir, &paths.overrides_path(), updated.as_bytes())?;
        Ok((
            parse_config_overrides_yaml(Some(&updated))?,
            active.map(|_| paths.active_config_path),
        ))
    })
    .await
    .map_err(|_| BackendError::Internal {
        message: "configuration write task failed".into(),
    })??;
    if let Some(active) = active {
        crate::validator::run_concord_validate(&validator, &active).await?;
    }
    Ok(saved)
}

fn parse_root_mapping(raw_override: Option<&str>) -> Result<Mapping, ProfileStoreError> {
    let Some(raw) = raw_override else {
        return Ok(Mapping::new());
    };
    let cleaned = raw.strip_prefix('\u{feff}').unwrap_or(raw);
    if cleaned.trim().is_empty() {
        return Ok(Mapping::new());
    }
    let parsed: Value = serde_yaml_ng::from_str(cleaned).map_err(ProfileStoreError::yaml_syntax)?;
    match parsed {
        Value::Null => Ok(Mapping::new()),
        Value::Mapping(map) => Ok(map),
        _ => Err(ProfileStoreError::InvalidYaml {
            message: "overrides.yaml root must be a YAML mapping".into(),
        }),
    }
}

fn strip_controller_keys(root_map: &mut Mapping) {
    for key in STRIPPED_CONTROLLER_KEYS {
        root_map.remove(Value::String((*key).into()));
    }
}

fn apply_section(root_map: &mut Mapping, key: &str, f: impl FnOnce(&mut Mapping)) {
    let k = Value::String(key.into());
    let mut sub_map = root_map
        .remove(&k)
        .and_then(|v| match v {
            Value::Mapping(m) => Some(m),
            _ => None,
        })
        .unwrap_or_default();
    f(&mut sub_map);
    if !sub_map.is_empty() {
        root_map.insert(k, Value::Mapping(sub_map));
    }
}

fn parse_general(map: &Mapping) -> GeneralOverrides {
    GeneralOverrides {
        mixed_port: get_u16(map, "mixed-port"),
        port: get_u16(map, "port"),
        socks_port: get_u16(map, "socks-port"),
        redir_port: get_u16(map, "redir-port"),
        tproxy_port: get_u16(map, "tproxy-port"),
        allow_lan: get_bool(map, "allow-lan"),
        bind_address: get_str(map, "bind-address"),
        ipv6: get_bool(map, "ipv6"),
        tcp_concurrent: get_bool(map, "tcp-concurrent"),
        unified_delay: get_bool(map, "unified-delay"),
        find_process_mode: get_str(map, "find-process-mode"),
        global_ua: get_str(map, "global-ua"),
        append_system_dns: get_bool(map, "append-system-dns"),
        hosts: get_str_map(map, "hosts"),
        authentication: get_str_list(map, "authentication"),
        skip_auth_prefixes: get_str_list(map, "skip-auth-prefixes"),
        test_url: get_str(map, "test-url"),
        delay_test_timeout: get_u32(map, "delay-test-timeout"),
        close_connections: get_bool(map, "close-connections"),
        traffic_statistics: get_bool(map, "traffic-statistics"),
        only_statistics_proxy: get_bool(map, "only-statistics-proxy"),
        open_logs: get_bool(map, "open-logs"),
        check_certificate: get_bool(map, "check-certificate"),
        log_level: get_str(map, "log-level"),
    }
}

fn apply_general(map: &mut Mapping, g: &GeneralOverrides) {
    set_opt_u16(map, "mixed-port", g.mixed_port);
    set_opt_u16(map, "port", g.port);
    set_opt_u16(map, "socks-port", g.socks_port);
    set_opt_u16(map, "redir-port", g.redir_port);
    set_opt_u16(map, "tproxy-port", g.tproxy_port);
    set_opt_bool(map, "allow-lan", g.allow_lan);
    set_opt_str(map, "bind-address", g.bind_address.as_deref());
    set_opt_bool(map, "ipv6", g.ipv6);
    set_opt_bool(map, "tcp-concurrent", g.tcp_concurrent);
    set_opt_bool(map, "unified-delay", g.unified_delay);
    set_opt_str(map, "find-process-mode", g.find_process_mode.as_deref());
    set_opt_str(map, "global-ua", g.global_ua.as_deref());
    set_opt_bool(map, "append-system-dns", g.append_system_dns);
    set_opt_str_map(map, "hosts", g.hosts.as_ref());
    set_opt_str_list(map, "authentication", g.authentication.as_deref());
    set_opt_str_list(map, "skip-auth-prefixes", g.skip_auth_prefixes.as_deref());
    set_opt_str(map, "test-url", g.test_url.as_deref());
    set_opt_u32(map, "delay-test-timeout", g.delay_test_timeout);
    set_opt_bool(map, "close-connections", g.close_connections);
    set_opt_bool(map, "traffic-statistics", g.traffic_statistics);
    set_opt_bool(map, "only-statistics-proxy", g.only_statistics_proxy);
    set_opt_bool(map, "open-logs", g.open_logs);
    set_opt_bool(map, "check-certificate", g.check_certificate);
    set_opt_str(map, "log-level", g.log_level.as_deref());
}

fn parse_network(map: &Mapping) -> NetworkOverrides {
    NetworkOverrides {
        routing_mark: get_u32(map, "routing-mark"),
        interface_name: get_str(map, "interface-name"),
        disable_keep_alive: get_bool(map, "disable-keep-alive"),
        keep_alive_idle: get_u32(map, "keep-alive-idle"),
        keep_alive_interval: get_u32(map, "keep-alive-interval"),
        bypass_domain: get_str_list(map, "bypass-domain"),
    }
}

fn apply_network(map: &mut Mapping, n: &NetworkOverrides) {
    set_opt_u32(map, "routing-mark", n.routing_mark);
    set_opt_str(map, "interface-name", n.interface_name.as_deref());
    set_opt_bool(map, "disable-keep-alive", n.disable_keep_alive);
    set_opt_u32(map, "keep-alive-idle", n.keep_alive_idle);
    set_opt_u32(map, "keep-alive-interval", n.keep_alive_interval);
    set_opt_str_list(map, "bypass-domain", n.bypass_domain.as_deref());
}

fn parse_tun(map: &Mapping) -> TunOverrides {
    TunOverrides {
        enable: get_bool(map, "enable"),
        device: get_str(map, "device"),
        stack: get_str(map, "stack"),
        auto_route: get_bool(map, "auto-route"),
        auto_detect_interface: get_bool(map, "auto-detect-interface"),
        mtu: get_u32(map, "mtu"),
        congestion_controller: get_str(map, "congestion-controller"),
        strict_route: get_bool(map, "strict-route"),
        route_address: get_str_list(map, "route-address"),
        route_exclude_address: get_str_list(map, "route-exclude-address"),
        dns_hijack: get_str_list(map, "dns-hijack"),
        udp_timeout: get_u32(map, "udp-timeout"),
        disable_icmp_forwarding: get_bool(map, "disable-icmp-forwarding"),
        include_interface: get_str_list(map, "include-interface"),
        exclude_interface: get_str_list(map, "exclude-interface"),
        include_uid: get_u32_list(map, "include-uid"),
        exclude_uid: get_u32_list(map, "exclude-uid"),
        exclude_src_port: get_port_or_str_list(map, "exclude-src-port"),
        exclude_dst_port: get_port_or_str_list(map, "exclude-dst-port"),
    }
}

fn apply_tun(map: &mut Mapping, t: &TunOverrides) {
    set_opt_bool(map, "enable", t.enable);
    set_opt_str(map, "device", t.device.as_deref());
    set_opt_str(map, "stack", t.stack.as_deref());
    set_opt_bool(map, "auto-route", t.auto_route);
    set_opt_bool(map, "auto-detect-interface", t.auto_detect_interface);
    set_opt_u32(map, "mtu", t.mtu);
    set_opt_str(
        map,
        "congestion-controller",
        t.congestion_controller.as_deref(),
    );
    set_opt_bool(map, "strict-route", t.strict_route);
    set_opt_str_list(map, "route-address", t.route_address.as_deref());
    set_opt_str_list(
        map,
        "route-exclude-address",
        t.route_exclude_address.as_deref(),
    );
    set_opt_str_list(map, "dns-hijack", t.dns_hijack.as_deref());
    set_opt_u32(map, "udp-timeout", t.udp_timeout);
    set_opt_bool(map, "disable-icmp-forwarding", t.disable_icmp_forwarding);
    set_opt_str_list(map, "include-interface", t.include_interface.as_deref());
    set_opt_str_list(map, "exclude-interface", t.exclude_interface.as_deref());
    set_opt_u32_list(map, "include-uid", t.include_uid.as_deref());
    set_opt_u32_list(map, "exclude-uid", t.exclude_uid.as_deref());
    set_opt_str_list(map, "exclude-src-port", t.exclude_src_port.as_deref());
    set_opt_str_list(map, "exclude-dst-port", t.exclude_dst_port.as_deref());
}

fn parse_dns(map: &Mapping) -> DnsOverrides {
    let ff = get_map(map, "fallback-filter");
    DnsOverrides {
        enable: get_bool(map, "enable"),
        listen: get_str(map, "listen"),
        listen_routing_mark: get_u32(map, "listen-routing-mark"),
        use_hosts: get_bool(map, "use-hosts"),
        use_system_hosts: get_bool(map, "use-system-hosts"),
        ipv6: get_bool(map, "ipv6"),
        ipv6_timeout: get_u32(map, "ipv6-timeout"),
        respect_rules: get_bool(map, "respect-rules"),
        prefer_h3: get_bool(map, "prefer-h3"),
        cache_algorithm: get_str(map, "cache-algorithm"),
        cache_max_size: get_u32(map, "cache-max-size"),
        enhanced_mode: get_str(map, "enhanced-mode"),
        fake_ip_range: get_str(map, "fake-ip-range"),
        fake_ip_range6: get_str(map, "fake-ip-range6"),
        fake_ip_filter: get_str_list(map, "fake-ip-filter"),
        fake_ip_filter_mode: get_str(map, "fake-ip-filter-mode"),
        fake_ip_ttl: get_u32(map, "fake-ip-ttl"),
        default_nameserver: get_str_list(map, "default-nameserver"),
        nameserver_policy: get_str_map(map, "nameserver-policy"),
        nameserver: get_str_list(map, "nameserver"),
        fallback: get_str_list(map, "fallback"),
        fallback_lazy_query: get_bool(map, "fallback-lazy-query"),
        proxy_server_nameserver: get_str_list(map, "proxy-server-nameserver"),
        proxy_server_nameserver_policy: get_str_map(map, "proxy-server-nameserver-policy"),
        direct_nameserver: get_str_list(map, "direct-nameserver"),
        direct_nameserver_follow_policy: get_bool(map, "direct-nameserver-follow-policy"),
        fallback_filter_geoip: ff.and_then(|m| get_bool(m, "geoip")),
        fallback_filter_geoip_code: ff.and_then(|m| get_str(m, "geoip-code")),
        fallback_filter_geosite: ff.and_then(|m| get_str_list(m, "geosite")),
        fallback_filter_ipcidr: ff.and_then(|m| get_str_list(m, "ipcidr")),
        fallback_filter_domain: ff.and_then(|m| get_str_list(m, "domain")),
    }
}

fn apply_dns(map: &mut Mapping, d: &DnsOverrides) {
    set_opt_bool(map, "enable", d.enable);
    set_opt_str(map, "listen", d.listen.as_deref());
    set_opt_u32(map, "listen-routing-mark", d.listen_routing_mark);
    set_opt_bool(map, "use-hosts", d.use_hosts);
    set_opt_bool(map, "use-system-hosts", d.use_system_hosts);
    set_opt_bool(map, "ipv6", d.ipv6);
    set_opt_u32(map, "ipv6-timeout", d.ipv6_timeout);
    set_opt_bool(map, "respect-rules", d.respect_rules);
    set_opt_bool(map, "prefer-h3", d.prefer_h3);
    set_opt_str(map, "cache-algorithm", d.cache_algorithm.as_deref());
    set_opt_u32(map, "cache-max-size", d.cache_max_size);
    set_opt_str(map, "enhanced-mode", d.enhanced_mode.as_deref());
    set_opt_str(map, "fake-ip-range", d.fake_ip_range.as_deref());
    set_opt_str(map, "fake-ip-range6", d.fake_ip_range6.as_deref());
    set_opt_str_list(map, "fake-ip-filter", d.fake_ip_filter.as_deref());
    set_opt_str(map, "fake-ip-filter-mode", d.fake_ip_filter_mode.as_deref());
    set_opt_u32(map, "fake-ip-ttl", d.fake_ip_ttl);
    set_opt_str_list(map, "default-nameserver", d.default_nameserver.as_deref());
    set_opt_str_map(map, "nameserver-policy", d.nameserver_policy.as_ref());
    set_opt_str_list(map, "nameserver", d.nameserver.as_deref());
    set_opt_str_list(map, "fallback", d.fallback.as_deref());
    set_opt_bool(map, "fallback-lazy-query", d.fallback_lazy_query);
    set_opt_str_list(
        map,
        "proxy-server-nameserver",
        d.proxy_server_nameserver.as_deref(),
    );
    set_opt_str_map(
        map,
        "proxy-server-nameserver-policy",
        d.proxy_server_nameserver_policy.as_ref(),
    );
    set_opt_str_list(map, "direct-nameserver", d.direct_nameserver.as_deref());
    set_opt_bool(
        map,
        "direct-nameserver-follow-policy",
        d.direct_nameserver_follow_policy,
    );

    apply_section(map, "fallback-filter", |ff| {
        set_opt_bool(ff, "geoip", d.fallback_filter_geoip);
        set_opt_str(ff, "geoip-code", d.fallback_filter_geoip_code.as_deref());
        set_opt_str_list(ff, "geosite", d.fallback_filter_geosite.as_deref());
        set_opt_str_list(ff, "ipcidr", d.fallback_filter_ipcidr.as_deref());
        set_opt_str_list(ff, "domain", d.fallback_filter_domain.as_deref());
    });
}

fn parse_sniffer(map: &Mapping) -> SnifferOverrides {
    let sniff = get_map(map, "sniff");
    let proto_ports = |proto: &str| {
        sniff
            .and_then(|s| get_map(s, proto))
            .and_then(|p| get_port_or_str_list(p, "ports"))
    };
    SnifferOverrides {
        enable: get_bool(map, "enable"),
        override_destination: get_bool(map, "override-destination"),
        force_dns_mapping: get_bool(map, "force-dns-mapping"),
        parse_pure_ip: get_bool(map, "parse-pure-ip"),
        force_domain: get_str_list(map, "force-domain"),
        skip_domain: get_str_list(map, "skip-domain"),
        skip_src_address: get_str_list(map, "skip-src-address"),
        skip_dst_address: get_str_list(map, "skip-dst-address"),
        sniff_http_ports: proto_ports("HTTP"),
        sniff_tls_ports: proto_ports("TLS"),
        sniff_quic_ports: proto_ports("QUIC"),
    }
}

fn apply_sniffer(map: &mut Mapping, s: &SnifferOverrides) {
    set_opt_bool(map, "enable", s.enable);
    set_opt_bool(map, "override-destination", s.override_destination);
    set_opt_bool(map, "force-dns-mapping", s.force_dns_mapping);
    set_opt_bool(map, "parse-pure-ip", s.parse_pure_ip);
    set_opt_str_list(map, "force-domain", s.force_domain.as_deref());
    set_opt_str_list(map, "skip-domain", s.skip_domain.as_deref());
    set_opt_str_list(map, "skip-src-address", s.skip_src_address.as_deref());
    set_opt_str_list(map, "skip-dst-address", s.skip_dst_address.as_deref());

    apply_section(map, "sniff", |sniff_map| {
        apply_section(sniff_map, "HTTP", |p| {
            set_opt_str_list(p, "ports", s.sniff_http_ports.as_deref());
        });
        apply_section(sniff_map, "TLS", |p| {
            set_opt_str_list(p, "ports", s.sniff_tls_ports.as_deref());
        });
        apply_section(sniff_map, "QUIC", |p| {
            set_opt_str_list(p, "ports", s.sniff_quic_ports.as_deref());
        });
    });
}

fn parse_ntp(map: &Mapping) -> NtpOverrides {
    NtpOverrides {
        enable: get_bool(map, "enable"),
        server: get_str(map, "server"),
        port: get_u16(map, "port"),
        interval: get_u32(map, "interval"),
        dialer_proxy: get_str(map, "dialer-proxy"),
        write_to_system: get_bool(map, "write-to-system"),
    }
}

fn apply_ntp(map: &mut Mapping, n: &NtpOverrides) {
    set_opt_bool(map, "enable", n.enable);
    set_opt_str(map, "server", n.server.as_deref());
    set_opt_u16(map, "port", n.port);
    set_opt_u32(map, "interval", n.interval);
    set_opt_str(map, "dialer-proxy", n.dialer_proxy.as_deref());
    set_opt_bool(map, "write-to-system", n.write_to_system);
}

// ── YAML 字段无损读写辅助函数 ──────────────────────────────────────────

fn get_map<'a>(map: &'a Mapping, key: &str) -> Option<&'a Mapping> {
    map.get(Value::String(key.into()))
        .and_then(Value::as_mapping)
}

fn get_bool(map: &Mapping, key: &str) -> Option<bool> {
    map.get(Value::String(key.into())).and_then(Value::as_bool)
}

fn get_u16(map: &Mapping, key: &str) -> Option<u16> {
    map.get(Value::String(key.into()))
        .and_then(Value::as_u64)
        .and_then(|v| u16::try_from(v).ok())
}

fn get_u32(map: &Mapping, key: &str) -> Option<u32> {
    map.get(Value::String(key.into()))
        .and_then(Value::as_u64)
        .and_then(|v| u32::try_from(v).ok())
}

fn get_str(map: &Mapping, key: &str) -> Option<String> {
    map.get(Value::String(key.into()))
        .and_then(Value::as_str)
        .map(ToOwned::to_owned)
}

fn get_str_list(map: &Mapping, key: &str) -> Option<Vec<String>> {
    map.get(Value::String(key.into()))
        .and_then(Value::as_sequence)
        .map(|seq| {
            seq.iter()
                .filter_map(|v| match v {
                    Value::String(s) => Some(s.clone()),
                    Value::Number(n) => Some(n.to_string()),
                    Value::Bool(b) => Some(b.to_string()),
                    _ => None,
                })
                .collect()
        })
}

fn get_port_or_str_list(map: &Mapping, key: &str) -> Option<Vec<String>> {
    get_str_list(map, key)
}

fn get_u32_list(map: &Mapping, key: &str) -> Option<Vec<u32>> {
    map.get(Value::String(key.into()))
        .and_then(Value::as_sequence)
        .map(|seq| {
            seq.iter()
                .filter_map(|v| {
                    v.as_u64()
                        .and_then(|n| u32::try_from(n).ok())
                        .or_else(|| v.as_str().and_then(|s| s.trim().parse::<u32>().ok()))
                })
                .collect()
        })
}

fn get_str_map(map: &Mapping, key: &str) -> Option<BTreeMap<String, String>> {
    map.get(Value::String(key.into()))
        .and_then(Value::as_mapping)
        .map(|sub| {
            let mut out = BTreeMap::new();
            for (k, v) in sub {
                if let Some(ks) = k.as_str() {
                    let vs = match v {
                        Value::String(s) => s.clone(),
                        Value::Number(n) => n.to_string(),
                        Value::Bool(b) => b.to_string(),
                        Value::Sequence(seq) => seq
                            .iter()
                            .filter_map(Value::as_str)
                            .collect::<Vec<_>>()
                            .join(", "),
                        _ => continue,
                    };
                    out.insert(ks.to_owned(), vs);
                }
            }
            out
        })
}

fn set_opt_bool(map: &mut Mapping, key: &str, value: Option<bool>) {
    let k = Value::String(key.into());
    match value {
        Some(v) => {
            map.insert(k, Value::Bool(v));
        }
        None => {
            map.remove(&k);
        }
    }
}

fn set_opt_u16(map: &mut Mapping, key: &str, value: Option<u16>) {
    let k = Value::String(key.into());
    match value {
        Some(v) => {
            map.insert(k, Value::Number(u64::from(v).into()));
        }
        None => {
            map.remove(&k);
        }
    }
}

fn set_opt_u32(map: &mut Mapping, key: &str, value: Option<u32>) {
    let k = Value::String(key.into());
    match value {
        Some(v) => {
            map.insert(k, Value::Number(u64::from(v).into()));
        }
        None => {
            map.remove(&k);
        }
    }
}

fn set_opt_str(map: &mut Mapping, key: &str, value: Option<&str>) {
    let k = Value::String(key.into());
    match value {
        Some(v) => {
            map.insert(k, Value::String(v.to_owned()));
        }
        None => {
            map.remove(&k);
        }
    }
}

fn set_opt_str_list(map: &mut Mapping, key: &str, value: Option<&[String]>) {
    let k = Value::String(key.into());
    match value {
        Some(items) => {
            let seq = items
                .iter()
                .map(|s| s.trim())
                .filter(|s| !s.is_empty())
                .map(|s| Value::String(s.to_owned()))
                .collect();
            map.insert(k, Value::Sequence(seq));
        }
        None => {
            map.remove(&k);
        }
    }
}

fn set_opt_u32_list(map: &mut Mapping, key: &str, value: Option<&[u32]>) {
    let k = Value::String(key.into());
    match value {
        Some(items) => {
            let seq = items
                .iter()
                .map(|n| Value::Number(u64::from(*n).into()))
                .collect();
            map.insert(k, Value::Sequence(seq));
        }
        None => {
            map.remove(&k);
        }
    }
}

fn set_opt_str_map(map: &mut Mapping, key: &str, value: Option<&BTreeMap<String, String>>) {
    let k = Value::String(key.into());
    match value {
        Some(entries) => {
            let mut sub = Mapping::new();
            for (ek, ev) in entries {
                let tk = ek.trim();
                let tv = ev.trim();
                if !tk.is_empty() && !tv.is_empty() {
                    sub.insert(Value::String(tk.to_owned()), Value::String(tv.to_owned()));
                }
            }
            map.insert(k, Value::Mapping(sub));
        }
        None => {
            map.remove(&k);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lossless_merge_preserves_mitm_and_custom_keys_and_strips_controllers() {
        let existing = r#"
external-controller: 0.0.0.0:9090
secret: leaked-secret
custom-user-key: keep-me
mitm:
  enable: true
  hostname:
    - api.example.com
tun:
  custom-tun-extra: retain-me
  mtu: 1500
"#;

        let mut overrides = parse_config_overrides_yaml(Some(existing)).expect("parse");
        assert_eq!(overrides.tun.mtu, Some(1500));

        // 修改部分覆写并重置 mtu
        overrides.general.mixed_port = Some(7890);
        overrides.general.unified_delay = Some(true);
        overrides.network.routing_mark = Some(6666);
        overrides.tun.mtu = None;
        overrides.tun.strict_route = Some(true);
        overrides.dns.enable = Some(true);
        overrides.dns.fallback_filter_geoip = Some(true);
        overrides.sniffer.enable = Some(true);
        overrides.sniffer.sniff_http_ports = Some(vec!["80".into(), "8080-8880".into()]);
        overrides.ntp.enable = Some(true);
        overrides.ntp.server = Some("time.example.com".into());

        let rendered = apply_config_overrides_yaml(Some(existing), &overrides).expect("apply");
        assert!(!rendered.contains("external-controller"));
        assert!(!rendered.contains("leaked-secret"));
        assert!(rendered.contains("custom-user-key: keep-me"));
        assert!(rendered.contains("api.example.com"));
        assert!(rendered.contains("custom-tun-extra: retain-me"));
        assert!(!rendered.contains("mtu:"));

        let reparsed = parse_config_overrides_yaml(Some(&rendered)).expect("reparse");
        assert_eq!(reparsed.general.mixed_port, Some(7890));
        assert_eq!(reparsed.general.unified_delay, Some(true));
        assert_eq!(reparsed.network.routing_mark, Some(6666));
        assert_eq!(reparsed.tun.mtu, None);
        assert_eq!(reparsed.tun.strict_route, Some(true));
        assert_eq!(reparsed.dns.enable, Some(true));
        assert_eq!(reparsed.dns.fallback_filter_geoip, Some(true));
        assert_eq!(reparsed.sniffer.enable, Some(true));
        assert_eq!(
            reparsed.sniffer.sniff_http_ports,
            Some(vec!["80".into(), "8080-8880".into()])
        );
        assert_eq!(reparsed.ntp.enable, Some(true));
        assert_eq!(reparsed.ntp.server.as_deref(), Some("time.example.com"));
    }

    #[test]
    fn rejects_conflicting_non_zero_ports() {
        let mut overrides = ConfigOverrides::default();
        overrides.general.mixed_port = Some(7890);
        overrides.general.redir_port = Some(7890);

        let err = apply_config_overrides_yaml(None, &overrides).expect_err("must reject conflict");
        assert!(err.to_string().contains("7890"));
    }

    #[test]
    fn relative_provider_files_allow_a_dot_prefix_without_traversal() {
        for path in ["rules/sample.yaml", "./rules/sample.yaml", "sample.yaml"] {
            assert!(is_relative_provider_path(path));
        }
        for path in [
            "",
            ".",
            "./",
            "../escape.yaml",
            "rules/../escape.yaml",
            "/etc/sample.yaml",
        ] {
            assert!(!is_relative_provider_path(path));
        }
    }

    #[test]
    fn syntax_errors_identify_the_location_without_echoing_configuration_text() {
        for input in ["example_marker: [", "example_marker: a\nexample_marker: b"] {
            let err = sanitize_raw_overrides_yaml(input).unwrap_err().to_string();
            assert!(err.contains("at line") && err.contains("column"), "{err}");
            assert!(!err.contains("example_marker"));
        }
    }

    #[test]
    fn sanitize_raw_yaml_strips_controllers_and_validates_conflicts() {
        let raw = "mixed-port: 7890\nsocks-port: 7891\nexternal-controller: 127.0.0.1:9090\nsecret: abc\n";
        let (clean, parsed) = sanitize_raw_overrides_yaml(raw).expect("valid raw");
        assert!(!clean.contains("external-controller"));
        assert!(!clean.contains("secret"));
        assert_eq!(parsed.general.mixed_port, Some(7890));
        assert_eq!(parsed.general.socks_port, Some(7891));

        let bad_conflict = "mixed-port: 7890\nport: 7890\n";
        assert!(sanitize_raw_overrides_yaml(bad_conflict).is_err());

        let bad_root = "- just\n- a\n- list\n";
        assert!(sanitize_raw_overrides_yaml(bad_root).is_err());
    }

    #[test]
    fn file_roundtrip_writes_and_reads_overrides() {
        let dir =
            std::env::temp_dir().join(format!("cordtui-override-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("mkdir");

        let mut cfg = ConfigOverrides::default();
        cfg.general.allow_lan = Some(true);
        cfg.general.hosts = Some(BTreeMap::from([(
            "app.example.com".into(),
            "192.0.2.10".into(),
        )]));
        cfg.tun.include_uid = Some(vec![1000, 1001]);
        cfg.ntp.port = Some(123);

        let saved = write_config_overrides_file(&dir, &cfg).expect("write");
        assert_eq!(saved.general.allow_lan, Some(true));
        assert_eq!(saved.tun.include_uid, Some(vec![1000, 1001]));
        assert_eq!(saved.ntp.port, Some(123));

        let loaded = read_config_overrides_file(&dir).expect("read");
        assert_eq!(loaded.general.hosts, cfg.general.hosts);
        assert!(loaded.raw_yaml.contains("app.example.com"));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
