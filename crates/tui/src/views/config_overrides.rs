//! 核心配置覆写二级子页（`Tools -> General / Network(增强) / TUN / DNS(4组31项) / Sniffer / NTP`）
//! 及 `overrides.yaml` 单键编辑 / 原始 YAML 快速编辑弹窗。
//!
//! 设计原则：
//! - 严格采用 `Option<T>` 选择性覆写：未覆写显示 `[ 跟随订阅 ]`，避免误改订阅原值；
//! - `authentication` 密码在所有列表中强制脱敏（`user:****`），绝不裸露；
//! - 所有交互项注册 `HitMap`，全单宽图标，中英双语。

use std::collections::BTreeMap;

use cordtui_domain::{
    ConfigOverrides, UiLanguage, format_masked_auth_list, validate_port_conflicts,
};
use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Clear, Paragraph, Wrap};

use crate::action::{DnsTab, OverrideField, ToolsSubpage};
use crate::hit_map::{HitMap, MouseTarget, ScrollRegion};
use crate::i18n::t;
use crate::state::AppState;
use crate::theme::{self, icons};
use crate::views::compute_scroll_offset;

/// 常规设置覆写字段列表（24 项）。
pub const GENERAL_FIELDS: &[OverrideField] = &[
    OverrideField::GenMixedPort,
    OverrideField::GenPort,
    OverrideField::GenSocksPort,
    OverrideField::GenRedirPort,
    OverrideField::GenTproxyPort,
    OverrideField::GenAllowLan,
    OverrideField::GenBindAddress,
    OverrideField::GenIpv6,
    OverrideField::GenTcpConcurrent,
    OverrideField::GenUnifiedDelay,
    OverrideField::GenFindProcessMode,
    OverrideField::GenGlobalUa,
    OverrideField::GenAppendSystemDns,
    OverrideField::GenHosts,
    OverrideField::GenAuthentication,
    OverrideField::GenSkipAuthPrefixes,
    OverrideField::GenTestUrl,
    OverrideField::GenDelayTestTimeout,
    OverrideField::GenCloseConnections,
    OverrideField::GenTrafficStatistics,
    OverrideField::GenOnlyStatisticsProxy,
    OverrideField::GenOpenLogs,
    OverrideField::GenCheckCertificate,
    OverrideField::GenLogLevel,
];

/// 网络增强覆写字段列表（6 项，追加在 `Tools -> Network` 运行态快捷开关下方）。
pub const NETWORK_OVERRIDE_FIELDS: &[OverrideField] = &[
    OverrideField::NetRoutingMark,
    OverrideField::NetInterfaceName,
    OverrideField::NetDisableKeepAlive,
    OverrideField::NetKeepAliveIdle,
    OverrideField::NetKeepAliveInterval,
    OverrideField::NetBypassDomain,
];

/// TUN 覆写字段列表（5 项基础 + 14 项关键覆写 = 19 项）。
pub const TUN_FIELDS: &[OverrideField] = &[
    OverrideField::TunEnable,
    OverrideField::TunDevice,
    OverrideField::TunStack,
    OverrideField::TunAutoRoute,
    OverrideField::TunAutoDetectInterface,
    OverrideField::TunMtu,
    OverrideField::TunCongestionController,
    OverrideField::TunStrictRoute,
    OverrideField::TunRouteAddress,
    OverrideField::TunRouteExcludeAddress,
    OverrideField::TunDnsHijack,
    OverrideField::TunUdpTimeout,
    OverrideField::TunDisableIcmpForwarding,
    OverrideField::TunIncludeInterface,
    OverrideField::TunExcludeInterface,
    OverrideField::TunIncludeUid,
    OverrideField::TunExcludeUid,
    OverrideField::TunExcludeSrcPort,
    OverrideField::TunExcludeDstPort,
];

/// DNS 核心选项覆写（12 项）。
pub const DNS_CORE_FIELDS: &[OverrideField] = &[
    OverrideField::DnsEnable,
    OverrideField::DnsListen,
    OverrideField::DnsListenRoutingMark,
    OverrideField::DnsUseHosts,
    OverrideField::DnsUseSystemHosts,
    OverrideField::DnsIpv6,
    OverrideField::DnsIpv6Timeout,
    OverrideField::DnsRespectRules,
    OverrideField::DnsPreferH3,
    OverrideField::DnsCacheAlgorithm,
    OverrideField::DnsCacheMaxSize,
    OverrideField::DnsEnhancedMode,
];

/// DNS Fake-IP 覆写（5 项）。
pub const DNS_FAKEIP_FIELDS: &[OverrideField] = &[
    OverrideField::DnsFakeIpRange,
    OverrideField::DnsFakeIpRange6,
    OverrideField::DnsFakeIpFilter,
    OverrideField::DnsFakeIpFilterMode,
    OverrideField::DnsFakeIpTtl,
];

/// DNS Nameserver 覆写（9 项）。
pub const DNS_NAMESERVER_FIELDS: &[OverrideField] = &[
    OverrideField::DnsDefaultNameserver,
    OverrideField::DnsNameserverPolicy,
    OverrideField::DnsNameserver,
    OverrideField::DnsFallback,
    OverrideField::DnsFallbackLazyQuery,
    OverrideField::DnsProxyServerNameserver,
    OverrideField::DnsProxyServerNameserverPolicy,
    OverrideField::DnsDirectNameserver,
    OverrideField::DnsDirectNameserverFollowPolicy,
];

/// DNS Fallback Filter 覆写（5 项）。
pub const DNS_FALLBACK_FILTER_FIELDS: &[OverrideField] = &[
    OverrideField::DnsFallbackFilterGeoip,
    OverrideField::DnsFallbackFilterGeoipCode,
    OverrideField::DnsFallbackFilterGeosite,
    OverrideField::DnsFallbackFilterIpcidr,
    OverrideField::DnsFallbackFilterDomain,
];

/// Sniffer 嗅探覆写（11 项）。
pub const SNIFFER_FIELDS: &[OverrideField] = &[
    OverrideField::SnifferEnable,
    OverrideField::SnifferOverrideDestination,
    OverrideField::SnifferForceDnsMapping,
    OverrideField::SnifferParsePureIp,
    OverrideField::SnifferForceDomain,
    OverrideField::SnifferSkipDomain,
    OverrideField::SnifferSkipSrcAddress,
    OverrideField::SnifferSkipDstAddress,
    OverrideField::SnifferHttpPorts,
    OverrideField::SnifferTlsPorts,
    OverrideField::SnifferQuicPorts,
];

/// NTP 时间同步覆写（6 项）。
pub const NTP_FIELDS: &[OverrideField] = &[
    OverrideField::NtpEnable,
    OverrideField::NtpServer,
    OverrideField::NtpPort,
    OverrideField::NtpInterval,
    OverrideField::NtpDialerProxy,
    OverrideField::NtpWriteToSystem,
];

/// 返回当前覆写子页对应的字段切片。
pub fn fields_for_subpage(subpage: ToolsSubpage, dns_tab: DnsTab) -> &'static [OverrideField] {
    match subpage {
        ToolsSubpage::General => GENERAL_FIELDS,
        ToolsSubpage::Tun => TUN_FIELDS,
        ToolsSubpage::Sniffer => SNIFFER_FIELDS,
        ToolsSubpage::Ntp => NTP_FIELDS,
        ToolsSubpage::Dns => match dns_tab {
            DnsTab::Live => &[],
            DnsTab::Core => DNS_CORE_FIELDS,
            DnsTab::FakeIp => DNS_FAKEIP_FIELDS,
            DnsTab::Nameserver => DNS_NAMESERVER_FIELDS,
            DnsTab::FallbackFilter => DNS_FALLBACK_FILTER_FIELDS,
        },
        _ => &[],
    }
}

/// 字段元数据描述（中英名称、YAML 键名、简短编辑提示）。
pub struct FieldMeta {
    pub yaml_key: &'static str,
    pub zh_label: &'static str,
    pub en_label: &'static str,
    pub zh_hint: &'static str,
    pub en_hint: &'static str,
}

impl FieldMeta {
    pub fn label(&self, lang: UiLanguage) -> &'static str {
        t(lang, self.zh_label, self.en_label)
    }

    pub fn hint(&self, lang: UiLanguage) -> &'static str {
        t(lang, self.zh_hint, self.en_hint)
    }
}

/// 查询指定覆写字段的元数据。
pub fn field_meta(field: OverrideField) -> FieldMeta {
    use OverrideField::*;
    match field {
        GenMixedPort => FieldMeta {
            yaml_key: "mixed-port",
            zh_label: "混合端口",
            en_label: "Mixed Port",
            zh_hint: "0~65535（0 禁用，留空重置）",
            en_hint: "0..65535 (0 disables, empty resets)",
        },
        GenPort => FieldMeta {
            yaml_key: "port",
            zh_label: "HTTP 端口",
            en_label: "HTTP Port",
            zh_hint: "0~65535（留空重置）",
            en_hint: "0..65535 (empty resets)",
        },
        GenSocksPort => FieldMeta {
            yaml_key: "socks-port",
            zh_label: "SOCKS 端口",
            en_label: "SOCKS Port",
            zh_hint: "0~65535（留空重置）",
            en_hint: "0..65535 (empty resets)",
        },
        GenRedirPort => FieldMeta {
            yaml_key: "redir-port",
            zh_label: "Redir 端口",
            en_label: "Redir Port",
            zh_hint: "0~65535（透明代理端口）",
            en_hint: "0..65535 (transparent redir)",
        },
        GenTproxyPort => FieldMeta {
            yaml_key: "tproxy-port",
            zh_label: "TProxy 端口",
            en_label: "TProxy Port",
            zh_hint: "0~65535（Linux TProxy）",
            en_hint: "0..65535 (Linux TProxy)",
        },
        GenAllowLan => FieldMeta {
            yaml_key: "allow-lan",
            zh_label: "允许局域网",
            en_label: "Allow LAN",
            zh_hint: "三态：跟随订阅 / 开启 / 关闭",
            en_hint: "Tri-state: Follow / ON / OFF",
        },
        GenBindAddress => FieldMeta {
            yaml_key: "bind-address",
            zh_label: "监听地址",
            en_label: "Bind Address",
            zh_hint: "如 * 或 127.0.0.1（留空重置）",
            en_hint: "e.g. * or 127.0.0.1 (empty resets)",
        },
        GenIpv6 => FieldMeta {
            yaml_key: "ipv6",
            zh_label: "IPv6 开关",
            en_label: "IPv6",
            zh_hint: "三态：跟随订阅 / 开启 / 关闭",
            en_hint: "Tri-state: Follow / ON / OFF",
        },
        GenTcpConcurrent => FieldMeta {
            yaml_key: "tcp-concurrent",
            zh_label: "TCP 并发",
            en_label: "TCP Concurrent",
            zh_hint: "三态：跟随订阅 / 开启 / 关闭",
            en_hint: "Tri-state: Follow / ON / OFF",
        },
        GenUnifiedDelay => FieldMeta {
            yaml_key: "unified-delay",
            zh_label: "统一延迟",
            en_label: "Unified Delay",
            zh_hint: "消除握手差异的延迟计算",
            en_hint: "Normalize handshake latency",
        },
        GenFindProcessMode => FieldMeta {
            yaml_key: "find-process-mode",
            zh_label: "进程匹配模式",
            en_label: "Find Process Mode",
            zh_hint: "跟随 / strict / always / off",
            en_hint: "Follow / strict / always / off",
        },
        GenGlobalUa => FieldMeta {
            yaml_key: "global-ua",
            zh_label: "全局 User-Agent",
            en_label: "Global UA",
            zh_hint: "自定义请求头 UA（留空重置）",
            en_hint: "Custom HTTP User-Agent",
        },
        GenAppendSystemDns => FieldMeta {
            yaml_key: "append-system-dns",
            zh_label: "追加系统 DNS",
            en_label: "Append System DNS",
            zh_hint: "三态：跟随订阅 / 开启 / 关闭",
            en_hint: "Tri-state: Follow / ON / OFF",
        },
        GenHosts => FieldMeta {
            yaml_key: "hosts",
            zh_label: "静态 Hosts",
            en_label: "Static Hosts",
            zh_hint: "格式：host=ip, host2=ip2",
            en_hint: "Format: host=ip, host2=ip2",
        },
        GenAuthentication => FieldMeta {
            yaml_key: "authentication",
            zh_label: "入站鉴权",
            en_label: "Inbound Auth",
            zh_hint: "user:pass 逗号分隔（界面脱敏）",
            en_hint: "user:pass comma-separated (masked)",
        },
        GenSkipAuthPrefixes => FieldMeta {
            yaml_key: "skip-auth-prefixes",
            zh_label: "免鉴权网段",
            en_label: "Skip Auth Prefixes",
            zh_hint: "CIDR 逗号分隔，如 127.0.0.1/8",
            en_hint: "Comma-separated CIDRs",
        },
        GenTestUrl => FieldMeta {
            yaml_key: "test-url",
            zh_label: "测速地址",
            en_label: "Test URL",
            zh_hint: "如 https://www.gstatic.com/generate_204",
            en_hint: "e.g. https://www.gstatic.com/generate_204",
        },
        GenDelayTestTimeout => FieldMeta {
            yaml_key: "delay-test-timeout",
            zh_label: "测速超时 (ms)",
            en_label: "Delay Timeout (ms)",
            zh_hint: "正整数毫秒，如 5000",
            en_hint: "Positive ms, e.g. 5000",
        },
        GenCloseConnections => FieldMeta {
            yaml_key: "close-connections",
            zh_label: "切节点断连",
            en_label: "Close Connections",
            zh_hint: "切换策略组时自动关闭旧连接",
            en_hint: "Auto-close on proxy switch",
        },
        GenTrafficStatistics => FieldMeta {
            yaml_key: "traffic-statistics",
            zh_label: "流量统计",
            en_label: "Record traffic",
            zh_hint: "默认 / 开启 / 关闭，保存后生效",
            en_hint: "Default / ON / OFF, save to apply",
        },
        GenOnlyStatisticsProxy => FieldMeta {
            yaml_key: "only-statistics-proxy",
            zh_label: "仅统计代理流量",
            en_label: "Count proxy traffic only",
            zh_hint: "默认 / 开启 / 关闭，保存后生效",
            en_hint: "Default / ON / OFF, save to apply",
        },
        GenOpenLogs => FieldMeta {
            yaml_key: "open-logs",
            zh_label: "运行日志",
            en_label: "Enable logs",
            zh_hint: "默认 / 开启 / 关闭，保存后生效",
            en_hint: "Default / ON / OFF, save to apply",
        },
        GenCheckCertificate => FieldMeta {
            yaml_key: "check-certificate",
            zh_label: "校验服务端证书",
            en_label: "Check Certificate",
            zh_hint: "订阅下载默认开启，关闭有风险",
            en_hint: "Subscription downloads: ON by default. OFF is unsafe.",
        },
        GenLogLevel => FieldMeta {
            yaml_key: "log-level",
            zh_label: "日志级别覆写",
            en_label: "Log Level",
            zh_hint: "debug / info / warning / error / silent",
            en_hint: "debug / info / warning / error / silent",
        },

        NetRoutingMark => FieldMeta {
            yaml_key: "routing-mark",
            zh_label: "路由标记 fwmark",
            en_label: "Routing Mark",
            zh_hint: "Linux 防环 fwmark 整数（如 6666）",
            en_hint: "Linux fwmark uint32 (e.g. 6666)",
        },
        NetInterfaceName => FieldMeta {
            yaml_key: "interface-name",
            zh_label: "出站网卡名",
            en_label: "Interface Name",
            zh_hint: "绑定物理网卡（如 eth0，留空重置）",
            en_hint: "Bind outbound NIC (e.g. eth0)",
        },
        NetDisableKeepAlive => FieldMeta {
            yaml_key: "disable-keep-alive",
            zh_label: "禁用 Keep-Alive",
            en_label: "Disable Keep-Alive",
            zh_hint: "三态：跟随订阅 / 开启 / 关闭",
            en_hint: "Tri-state: Follow / ON / OFF",
        },
        NetKeepAliveIdle => FieldMeta {
            yaml_key: "keep-alive-idle",
            zh_label: "Keep-Alive 空闲(s)",
            en_label: "Keep-Alive Idle(s)",
            zh_hint: "TCP 保活空闲秒数",
            en_hint: "TCP keep-alive idle seconds",
        },
        NetKeepAliveInterval => FieldMeta {
            yaml_key: "keep-alive-interval",
            zh_label: "Keep-Alive 间隔(s)",
            en_label: "Keep-Alive Intv(s)",
            zh_hint: "TCP 保活探测间隔秒数",
            en_hint: "TCP keep-alive interval seconds",
        },
        NetBypassDomain => FieldMeta {
            yaml_key: "bypass-domain",
            zh_label: "绕过域名列表",
            en_label: "Bypass Domains",
            zh_hint: "逗号分隔域名/通配符",
            en_hint: "Comma-separated domains",
        },

        TunEnable => FieldMeta {
            yaml_key: "tun.enable",
            zh_label: "启用 TUN",
            en_label: "TUN Enable",
            zh_hint: "三态：跟随订阅 / 开启 / 关闭",
            en_hint: "Tri-state: Follow / ON / OFF",
        },
        TunDevice => FieldMeta {
            yaml_key: "tun.device",
            zh_label: "虚拟网卡设备名",
            en_label: "TUN Device",
            zh_hint: "如 utun / concord0",
            en_hint: "e.g. utun / concord0",
        },
        TunStack => FieldMeta {
            yaml_key: "tun.stack",
            zh_label: "协议栈 Stack",
            en_label: "TUN Stack",
            zh_hint: "system / gvisor / mixed",
            en_hint: "system / gvisor / mixed",
        },
        TunAutoRoute => FieldMeta {
            yaml_key: "tun.auto-route",
            zh_label: "自动路由",
            en_label: "Auto Route",
            zh_hint: "自动接管系统路由表",
            en_hint: "Auto-configure routing table",
        },
        TunAutoDetectInterface => FieldMeta {
            yaml_key: "tun.auto-detect-interface",
            zh_label: "自动探测网卡",
            en_label: "Auto Detect NIC",
            zh_hint: "自动识别默认出口物理网卡",
            en_hint: "Auto-detect default NIC",
        },
        TunMtu => FieldMeta {
            yaml_key: "tun.mtu",
            zh_label: "MTU 大小",
            en_label: "MTU",
            zh_hint: "如 1500 / 9000（留空重置）",
            en_hint: "e.g. 1500 / 9000",
        },
        TunCongestionController => FieldMeta {
            yaml_key: "tun.congestion-controller",
            zh_label: "拥塞控制算法",
            en_label: "Congestion Ctrl",
            zh_hint: "cubic / bbr（留空重置）",
            en_hint: "cubic / bbr",
        },
        TunStrictRoute => FieldMeta {
            yaml_key: "tun.strict-route",
            zh_label: "严格路由",
            en_label: "Strict Route",
            zh_hint: "防止非 TUN 流量泄漏",
            en_hint: "Prevent route leaks",
        },
        TunRouteAddress => FieldMeta {
            yaml_key: "tun.route-address",
            zh_label: "接管路由网段",
            en_label: "Route Address",
            zh_hint: "CIDR 逗号分隔",
            en_hint: "Comma-separated CIDRs",
        },
        TunRouteExcludeAddress => FieldMeta {
            yaml_key: "tun.route-exclude-address",
            zh_label: "排除路由网段",
            en_label: "Route Exclude Addr",
            zh_hint: "CIDR 逗号分隔",
            en_hint: "Comma-separated CIDRs",
        },
        TunDnsHijack => FieldMeta {
            yaml_key: "tun.dns-hijack",
            zh_label: "DNS 劫持目标",
            en_label: "DNS Hijack",
            zh_hint: "如 any:53, tcp://any:53",
            en_hint: "e.g. any:53, tcp://any:53",
        },
        TunUdpTimeout => FieldMeta {
            yaml_key: "tun.udp-timeout",
            zh_label: "UDP 会话超时(s)",
            en_label: "UDP Timeout (s)",
            zh_hint: "秒数整数，如 300",
            en_hint: "Seconds, e.g. 300",
        },
        TunDisableIcmpForwarding => FieldMeta {
            yaml_key: "tun.disable-icmp-forwarding",
            zh_label: "禁用 ICMP 转发",
            en_label: "Disable ICMP Fwd",
            zh_hint: "三态：跟随订阅 / 开启 / 关闭",
            en_hint: "Tri-state: Follow / ON / OFF",
        },
        TunIncludeInterface => FieldMeta {
            yaml_key: "tun.include-interface",
            zh_label: "仅包含网卡",
            en_label: "Include Interface",
            zh_hint: "网卡名逗号分隔",
            en_hint: "Comma-separated NICs",
        },
        TunExcludeInterface => FieldMeta {
            yaml_key: "tun.exclude-interface",
            zh_label: "排除网卡",
            en_label: "Exclude Interface",
            zh_hint: "网卡名逗号分隔，如 docker0",
            en_hint: "Comma-separated NICs",
        },
        TunIncludeUid => FieldMeta {
            yaml_key: "tun.include-uid",
            zh_label: "仅包含 UID",
            en_label: "Include UID",
            zh_hint: "Linux UID 整数逗号分隔",
            en_hint: "Comma-separated uint32 UIDs",
        },
        TunExcludeUid => FieldMeta {
            yaml_key: "tun.exclude-uid",
            zh_label: "排除 UID",
            en_label: "Exclude UID",
            zh_hint: "Linux UID 整数逗号分隔",
            en_hint: "Comma-separated uint32 UIDs",
        },
        TunExcludeSrcPort => FieldMeta {
            yaml_key: "tun.exclude-src-port",
            zh_label: "排除源端口",
            en_label: "Exclude Src Port",
            zh_hint: "端口/范围逗号分隔，如 53, 5000-5100",
            en_hint: "Ports/ranges comma-separated",
        },
        TunExcludeDstPort => FieldMeta {
            yaml_key: "tun.exclude-dst-port",
            zh_label: "排除目标端口",
            en_label: "Exclude Dst Port",
            zh_hint: "端口/范围逗号分隔，如 22, 443",
            en_hint: "Ports/ranges comma-separated",
        },

        DnsEnable => FieldMeta {
            yaml_key: "dns.enable",
            zh_label: "启用内置 DNS",
            en_label: "DNS Enable",
            zh_hint: "三态：跟随订阅 / 开启 / 关闭",
            en_hint: "Tri-state: Follow / ON / OFF",
        },
        DnsListen => FieldMeta {
            yaml_key: "dns.listen",
            zh_label: "DNS 监听地址",
            en_label: "DNS Listen",
            zh_hint: "如 0.0.0.0:1053",
            en_hint: "e.g. 0.0.0.0:1053",
        },
        DnsListenRoutingMark => FieldMeta {
            yaml_key: "dns.listen-routing-mark",
            zh_label: "DNS 路由标记",
            en_label: "DNS Routing Mark",
            zh_hint: "Linux fwmark 整数",
            en_hint: "Linux fwmark uint32",
        },
        DnsUseHosts => FieldMeta {
            yaml_key: "dns.use-hosts",
            zh_label: "使用配置 Hosts",
            en_label: "Use Hosts",
            zh_hint: "查询顶层 hosts 映射",
            en_hint: "Lookup top-level hosts",
        },
        DnsUseSystemHosts => FieldMeta {
            yaml_key: "dns.use-system-hosts",
            zh_label: "使用系统 Hosts",
            en_label: "Use System Hosts",
            zh_hint: "读取 /etc/hosts",
            en_hint: "Lookup /etc/hosts",
        },
        DnsIpv6 => FieldMeta {
            yaml_key: "dns.ipv6",
            zh_label: "DNS IPv6 解析",
            en_label: "DNS IPv6",
            zh_hint: "允许返回 AAAA 记录",
            en_hint: "Allow AAAA responses",
        },
        DnsIpv6Timeout => FieldMeta {
            yaml_key: "dns.ipv6-timeout",
            zh_label: "IPv6 超时 (ms)",
            en_label: "IPv6 Timeout (ms)",
            zh_hint: "毫秒整数，如 300",
            en_hint: "Milliseconds, e.g. 300",
        },
        DnsRespectRules => FieldMeta {
            yaml_key: "dns.respect-rules",
            zh_label: "遵循路由规则",
            en_label: "Respect Rules",
            zh_hint: "DNS 上游连接遵循分流规则",
            en_hint: "DNS upstream follows rules",
        },
        DnsPreferH3 => FieldMeta {
            yaml_key: "dns.prefer-h3",
            zh_label: "优先 HTTP/3",
            en_label: "Prefer H3",
            zh_hint: "DoH 优先使用 HTTP/3",
            en_hint: "Prefer HTTP/3 for DoH",
        },
        DnsCacheAlgorithm => FieldMeta {
            yaml_key: "dns.cache-algorithm",
            zh_label: "缓存算法",
            en_label: "Cache Algorithm",
            zh_hint: "跟随 / lru / arc",
            en_hint: "Follow / lru / arc",
        },
        DnsCacheMaxSize => FieldMeta {
            yaml_key: "dns.cache-max-size",
            zh_label: "缓存最大条目",
            en_label: "Cache Max Size",
            zh_hint: "正整数，如 4096",
            en_hint: "Entries limit, e.g. 4096",
        },
        DnsEnhancedMode => FieldMeta {
            yaml_key: "dns.enhanced-mode",
            zh_label: "增强模式",
            en_label: "Enhanced Mode",
            zh_hint: "fake-ip / redir-host / normal",
            en_hint: "fake-ip / redir-host / normal",
        },
        DnsFakeIpRange => FieldMeta {
            yaml_key: "dns.fake-ip-range",
            zh_label: "Fake-IP v4 网段",
            en_label: "Fake-IP Range",
            zh_hint: "如 198.18.0.1/16",
            en_hint: "e.g. 198.18.0.1/16",
        },
        DnsFakeIpRange6 => FieldMeta {
            yaml_key: "dns.fake-ip-range6",
            zh_label: "Fake-IP v6 网段",
            en_label: "Fake-IP Range6",
            zh_hint: "如 fc00::/18",
            en_hint: "e.g. fc00::/18",
        },
        DnsFakeIpFilter => FieldMeta {
            yaml_key: "dns.fake-ip-filter",
            zh_label: "Fake-IP 过滤列表",
            en_label: "Fake-IP Filter",
            zh_hint: "逗号分隔域名/规则",
            en_hint: "Comma-separated patterns",
        },
        DnsFakeIpFilterMode => FieldMeta {
            yaml_key: "dns.fake-ip-filter-mode",
            zh_label: "Fake-IP 过滤模式",
            en_label: "Filter Mode",
            zh_hint: "blacklist / whitelist",
            en_hint: "blacklist / whitelist",
        },
        DnsFakeIpTtl => FieldMeta {
            yaml_key: "dns.fake-ip-ttl",
            zh_label: "Fake-IP TTL (s)",
            en_label: "Fake-IP TTL (s)",
            zh_hint: "秒数整数，如 1",
            en_hint: "Seconds, e.g. 1",
        },
        DnsDefaultNameserver => FieldMeta {
            yaml_key: "dns.default-nameserver",
            zh_label: "引导 DNS",
            en_label: "Default Nameserver",
            zh_hint: "纯 IP 逗号分隔，如 223.5.5.5, 1.1.1.1",
            en_hint: "IP servers comma-separated",
        },
        DnsNameserverPolicy => FieldMeta {
            yaml_key: "dns.nameserver-policy",
            zh_label: "域名分流策略",
            en_label: "Nameserver Policy",
            zh_hint: "格式：domain=server, domain2=server2",
            en_hint: "Format: domain=server, ...",
        },
        DnsNameserver => FieldMeta {
            yaml_key: "dns.nameserver",
            zh_label: "主 Nameserver",
            en_label: "Nameserver",
            zh_hint: "逗号分隔上游 DNS URL",
            en_hint: "Comma-separated DNS URLs",
        },
        DnsFallback => FieldMeta {
            yaml_key: "dns.fallback",
            zh_label: "Fallback 上游",
            en_label: "Fallback",
            zh_hint: "逗号分隔备用加密 DNS",
            en_hint: "Comma-separated fallback URLs",
        },
        DnsFallbackLazyQuery => FieldMeta {
            yaml_key: "dns.fallback-lazy-query",
            zh_label: "Fallback 懒查询",
            en_label: "Fallback Lazy",
            zh_hint: "仅在必要时请求 Fallback",
            en_hint: "Query fallback lazily",
        },
        DnsProxyServerNameserver => FieldMeta {
            yaml_key: "dns.proxy-server-nameserver",
            zh_label: "节点域名解析器",
            en_label: "Proxy Server DNS",
            zh_hint: "解析代理节点自身域名",
            en_hint: "DNS for proxy server domains",
        },
        DnsProxyServerNameserverPolicy => FieldMeta {
            yaml_key: "dns.proxy-server-nameserver-policy",
            zh_label: "节点 DNS 策略",
            en_label: "Proxy DNS Policy",
            zh_hint: "格式：domain=server, ...",
            en_hint: "Format: domain=server, ...",
        },
        DnsDirectNameserver => FieldMeta {
            yaml_key: "dns.direct-nameserver",
            zh_label: "直连 Nameserver",
            en_label: "Direct Nameserver",
            zh_hint: "DIRECT 出站专用 DNS",
            en_hint: "DNS for DIRECT outbound",
        },
        DnsDirectNameserverFollowPolicy => FieldMeta {
            yaml_key: "dns.direct-nameserver-follow-policy",
            zh_label: "直连遵循策略",
            en_label: "Direct Follow Policy",
            zh_hint: "直连 DNS 遵循 nameserver-policy",
            en_hint: "Direct DNS follows policy",
        },
        DnsFallbackFilterGeoip => FieldMeta {
            yaml_key: "dns.fallback-filter.geoip",
            zh_label: "GeoIP 过滤",
            en_label: "Filter GeoIP",
            zh_hint: "三态：跟随订阅 / 开启 / 关闭",
            en_hint: "Tri-state: Follow / ON / OFF",
        },
        DnsFallbackFilterGeoipCode => FieldMeta {
            yaml_key: "dns.fallback-filter.geoip-code",
            zh_label: "GeoIP 国家码",
            en_label: "GeoIP Code",
            zh_hint: "如 CN",
            en_hint: "e.g. CN",
        },
        DnsFallbackFilterGeosite => FieldMeta {
            yaml_key: "dns.fallback-filter.geosite",
            zh_label: "GeoSite 列表",
            en_label: "Filter GeoSite",
            zh_hint: "逗号分隔，如 gfw",
            en_hint: "Comma-separated, e.g. gfw",
        },
        DnsFallbackFilterIpcidr => FieldMeta {
            yaml_key: "dns.fallback-filter.ipcidr",
            zh_label: "IP-CIDR 过滤",
            en_label: "Filter IP-CIDR",
            zh_hint: "逗号分隔 CIDR，如 240.0.0.0/4",
            en_hint: "Comma-separated CIDRs",
        },
        DnsFallbackFilterDomain => FieldMeta {
            yaml_key: "dns.fallback-filter.domain",
            zh_label: "强制 Fallback 域名",
            en_label: "Filter Domain",
            zh_hint: "逗号分隔域名，如 +.google.com",
            en_hint: "Comma-separated domains",
        },

        SnifferEnable => FieldMeta {
            yaml_key: "sniffer.enable",
            zh_label: "启用域名嗅探",
            en_label: "Sniffer Enable",
            zh_hint: "三态：跟随订阅 / 开启 / 关闭",
            en_hint: "Tri-state: Follow / ON / OFF",
        },
        SnifferOverrideDestination => FieldMeta {
            yaml_key: "sniffer.override-destination",
            zh_label: "覆写目标域名",
            en_label: "Override Dest",
            zh_hint: "用嗅探域名替换原始 IP 目标",
            en_hint: "Replace IP dest with sniffed host",
        },
        SnifferForceDnsMapping => FieldMeta {
            yaml_key: "sniffer.force-dns-mapping",
            zh_label: "强制 DNS 映射",
            en_label: "Force DNS Mapping",
            zh_hint: "对所有重定向连接启用嗅探",
            en_hint: "Sniff all redirected traffic",
        },
        SnifferParsePureIp => FieldMeta {
            yaml_key: "sniffer.parse-pure-ip",
            zh_label: "解析纯 IP 连接",
            en_label: "Parse Pure IP",
            zh_hint: "对未命中 DNS 的纯 IP 嗅探",
            en_hint: "Sniff pure IP connections",
        },
        SnifferForceDomain => FieldMeta {
            yaml_key: "sniffer.force-domain",
            zh_label: "强制嗅探域名",
            en_label: "Force Domain",
            zh_hint: "逗号分隔域名",
            en_hint: "Comma-separated domains",
        },
        SnifferSkipDomain => FieldMeta {
            yaml_key: "sniffer.skip-domain",
            zh_label: "跳过嗅探域名",
            en_label: "Skip Domain",
            zh_hint: "逗号分隔域名",
            en_hint: "Comma-separated domains",
        },
        SnifferSkipSrcAddress => FieldMeta {
            yaml_key: "sniffer.skip-src-address",
            zh_label: "跳过源地址",
            en_label: "Skip Src Address",
            zh_hint: "逗号分隔 CIDR",
            en_hint: "Comma-separated CIDRs",
        },
        SnifferSkipDstAddress => FieldMeta {
            yaml_key: "sniffer.skip-dst-address",
            zh_label: "跳过目标地址",
            en_label: "Skip Dst Address",
            zh_hint: "逗号分隔 CIDR",
            en_hint: "Comma-separated CIDRs",
        },
        SnifferHttpPorts => FieldMeta {
            yaml_key: "sniffer.sniff.HTTP.ports",
            zh_label: "HTTP 嗅探端口",
            en_label: "Sniff HTTP Ports",
            zh_hint: "逗号分隔，如 80, 8080-8880",
            en_hint: "e.g. 80, 8080-8880",
        },
        SnifferTlsPorts => FieldMeta {
            yaml_key: "sniffer.sniff.TLS.ports",
            zh_label: "TLS 嗅探端口",
            en_label: "Sniff TLS Ports",
            zh_hint: "逗号分隔，如 443, 8443",
            en_hint: "e.g. 443, 8443",
        },
        SnifferQuicPorts => FieldMeta {
            yaml_key: "sniffer.sniff.QUIC.ports",
            zh_label: "QUIC 嗅探端口",
            en_label: "Sniff QUIC Ports",
            zh_hint: "逗号分隔，如 443, 8443",
            en_hint: "e.g. 443, 8443",
        },

        NtpEnable => FieldMeta {
            yaml_key: "ntp.enable",
            zh_label: "启用 NTP 同步",
            en_label: "NTP Enable",
            zh_hint: "三态：跟随订阅 / 开启 / 关闭",
            en_hint: "Tri-state: Follow / ON / OFF",
        },
        NtpServer => FieldMeta {
            yaml_key: "ntp.server",
            zh_label: "NTP 服务器",
            en_label: "NTP Server",
            zh_hint: "如 time.apple.com",
            en_hint: "e.g. time.apple.com",
        },
        NtpPort => FieldMeta {
            yaml_key: "ntp.port",
            zh_label: "NTP 端口",
            en_label: "NTP Port",
            zh_hint: "0~65535，通常 123",
            en_hint: "0..65535, usually 123",
        },
        NtpInterval => FieldMeta {
            yaml_key: "ntp.interval",
            zh_label: "同步间隔 (分钟)",
            en_label: "Interval (min)",
            zh_hint: "正整数分钟，如 30",
            en_hint: "Minutes, e.g. 30",
        },
        NtpDialerProxy => FieldMeta {
            yaml_key: "ntp.dialer-proxy",
            zh_label: "拨号代理",
            en_label: "Dialer Proxy",
            zh_hint: "指定走代理节点名（留空直连）",
            en_hint: "Proxy name for NTP traffic",
        },
        NtpWriteToSystem => FieldMeta {
            yaml_key: "ntp.write-to-system",
            zh_label: "写入系统时钟",
            en_label: "Write to System",
            zh_hint: "将校准时间写回宿主机时钟",
            en_hint: "Sync host system clock",
        },
    }
}

/// 尝试直接原地循环切换（适用于布尔三态或枚举项）；若需要弹出编辑框则返回 `false`。
pub fn try_cycle_inline(cfg: &mut ConfigOverrides, field: OverrideField) -> bool {
    use OverrideField::*;
    match field {
        GenAllowLan => cycle_opt_bool(&mut cfg.general.allow_lan),
        GenIpv6 => cycle_opt_bool(&mut cfg.general.ipv6),
        GenTcpConcurrent => cycle_opt_bool(&mut cfg.general.tcp_concurrent),
        GenUnifiedDelay => cycle_opt_bool(&mut cfg.general.unified_delay),
        GenAppendSystemDns => cycle_opt_bool(&mut cfg.general.append_system_dns),
        GenCloseConnections => cycle_opt_bool(&mut cfg.general.close_connections),
        GenTrafficStatistics => cycle_opt_bool(&mut cfg.general.traffic_statistics),
        GenOnlyStatisticsProxy => cycle_opt_bool(&mut cfg.general.only_statistics_proxy),
        GenOpenLogs => cycle_opt_bool(&mut cfg.general.open_logs),
        GenCheckCertificate => cycle_opt_bool(&mut cfg.general.check_certificate),
        GenFindProcessMode => cycle_opt_enum(
            &mut cfg.general.find_process_mode,
            &["strict", "always", "off"],
        ),
        GenLogLevel => cycle_opt_enum(
            &mut cfg.general.log_level,
            &["debug", "info", "warning", "error", "silent"],
        ),
        NetDisableKeepAlive => cycle_opt_bool(&mut cfg.network.disable_keep_alive),
        TunEnable => cycle_opt_bool(&mut cfg.tun.enable),
        TunStack => cycle_opt_enum(&mut cfg.tun.stack, &["system", "gvisor", "mixed"]),
        TunAutoRoute => cycle_opt_bool(&mut cfg.tun.auto_route),
        TunAutoDetectInterface => cycle_opt_bool(&mut cfg.tun.auto_detect_interface),
        TunStrictRoute => cycle_opt_bool(&mut cfg.tun.strict_route),
        TunDisableIcmpForwarding => cycle_opt_bool(&mut cfg.tun.disable_icmp_forwarding),
        DnsEnable => cycle_opt_bool(&mut cfg.dns.enable),
        DnsUseHosts => cycle_opt_bool(&mut cfg.dns.use_hosts),
        DnsUseSystemHosts => cycle_opt_bool(&mut cfg.dns.use_system_hosts),
        DnsIpv6 => cycle_opt_bool(&mut cfg.dns.ipv6),
        DnsRespectRules => cycle_opt_bool(&mut cfg.dns.respect_rules),
        DnsPreferH3 => cycle_opt_bool(&mut cfg.dns.prefer_h3),
        DnsCacheAlgorithm => cycle_opt_enum(&mut cfg.dns.cache_algorithm, &["lru", "arc"]),
        DnsEnhancedMode => cycle_opt_enum(
            &mut cfg.dns.enhanced_mode,
            &["fake-ip", "redir-host", "normal"],
        ),
        DnsFakeIpFilterMode => cycle_opt_enum(
            &mut cfg.dns.fake_ip_filter_mode,
            &["blacklist", "whitelist"],
        ),
        DnsFallbackLazyQuery => cycle_opt_bool(&mut cfg.dns.fallback_lazy_query),
        DnsDirectNameserverFollowPolicy => {
            cycle_opt_bool(&mut cfg.dns.direct_nameserver_follow_policy)
        }
        DnsFallbackFilterGeoip => cycle_opt_bool(&mut cfg.dns.fallback_filter_geoip),
        SnifferEnable => cycle_opt_bool(&mut cfg.sniffer.enable),
        SnifferOverrideDestination => cycle_opt_bool(&mut cfg.sniffer.override_destination),
        SnifferForceDnsMapping => cycle_opt_bool(&mut cfg.sniffer.force_dns_mapping),
        SnifferParsePureIp => cycle_opt_bool(&mut cfg.sniffer.parse_pure_ip),
        NtpEnable => cycle_opt_bool(&mut cfg.ntp.enable),
        NtpWriteToSystem => cycle_opt_bool(&mut cfg.ntp.write_to_system),
        _ => return false,
    }
    true
}

/// 将指定覆写字段重置为 `None`（跟随订阅原值），若原本就是 `None` 返回 `false`。
pub fn reset_field(cfg: &mut ConfigOverrides, field: OverrideField) -> bool {
    use OverrideField::*;
    fn clear<T>(slot: &mut Option<T>) -> bool {
        slot.take().is_some()
    }
    match field {
        GenMixedPort => clear(&mut cfg.general.mixed_port),
        GenPort => clear(&mut cfg.general.port),
        GenSocksPort => clear(&mut cfg.general.socks_port),
        GenRedirPort => clear(&mut cfg.general.redir_port),
        GenTproxyPort => clear(&mut cfg.general.tproxy_port),
        GenAllowLan => clear(&mut cfg.general.allow_lan),
        GenBindAddress => clear(&mut cfg.general.bind_address),
        GenIpv6 => clear(&mut cfg.general.ipv6),
        GenTcpConcurrent => clear(&mut cfg.general.tcp_concurrent),
        GenUnifiedDelay => clear(&mut cfg.general.unified_delay),
        GenFindProcessMode => clear(&mut cfg.general.find_process_mode),
        GenGlobalUa => clear(&mut cfg.general.global_ua),
        GenAppendSystemDns => clear(&mut cfg.general.append_system_dns),
        GenHosts => clear(&mut cfg.general.hosts),
        GenAuthentication => clear(&mut cfg.general.authentication),
        GenSkipAuthPrefixes => clear(&mut cfg.general.skip_auth_prefixes),
        GenTestUrl => clear(&mut cfg.general.test_url),
        GenDelayTestTimeout => clear(&mut cfg.general.delay_test_timeout),
        GenCloseConnections => clear(&mut cfg.general.close_connections),
        GenTrafficStatistics => clear(&mut cfg.general.traffic_statistics),
        GenOnlyStatisticsProxy => clear(&mut cfg.general.only_statistics_proxy),
        GenOpenLogs => clear(&mut cfg.general.open_logs),
        GenCheckCertificate => clear(&mut cfg.general.check_certificate),
        GenLogLevel => clear(&mut cfg.general.log_level),
        NetRoutingMark => clear(&mut cfg.network.routing_mark),
        NetInterfaceName => clear(&mut cfg.network.interface_name),
        NetDisableKeepAlive => clear(&mut cfg.network.disable_keep_alive),
        NetKeepAliveIdle => clear(&mut cfg.network.keep_alive_idle),
        NetKeepAliveInterval => clear(&mut cfg.network.keep_alive_interval),
        NetBypassDomain => clear(&mut cfg.network.bypass_domain),
        TunEnable => clear(&mut cfg.tun.enable),
        TunDevice => clear(&mut cfg.tun.device),
        TunStack => clear(&mut cfg.tun.stack),
        TunAutoRoute => clear(&mut cfg.tun.auto_route),
        TunAutoDetectInterface => clear(&mut cfg.tun.auto_detect_interface),
        TunMtu => clear(&mut cfg.tun.mtu),
        TunCongestionController => clear(&mut cfg.tun.congestion_controller),
        TunStrictRoute => clear(&mut cfg.tun.strict_route),
        TunRouteAddress => clear(&mut cfg.tun.route_address),
        TunRouteExcludeAddress => clear(&mut cfg.tun.route_exclude_address),
        TunDnsHijack => clear(&mut cfg.tun.dns_hijack),
        TunUdpTimeout => clear(&mut cfg.tun.udp_timeout),
        TunDisableIcmpForwarding => clear(&mut cfg.tun.disable_icmp_forwarding),
        TunIncludeInterface => clear(&mut cfg.tun.include_interface),
        TunExcludeInterface => clear(&mut cfg.tun.exclude_interface),
        TunIncludeUid => clear(&mut cfg.tun.include_uid),
        TunExcludeUid => clear(&mut cfg.tun.exclude_uid),
        TunExcludeSrcPort => clear(&mut cfg.tun.exclude_src_port),
        TunExcludeDstPort => clear(&mut cfg.tun.exclude_dst_port),
        DnsEnable => clear(&mut cfg.dns.enable),
        DnsListen => clear(&mut cfg.dns.listen),
        DnsListenRoutingMark => clear(&mut cfg.dns.listen_routing_mark),
        DnsUseHosts => clear(&mut cfg.dns.use_hosts),
        DnsUseSystemHosts => clear(&mut cfg.dns.use_system_hosts),
        DnsIpv6 => clear(&mut cfg.dns.ipv6),
        DnsIpv6Timeout => clear(&mut cfg.dns.ipv6_timeout),
        DnsRespectRules => clear(&mut cfg.dns.respect_rules),
        DnsPreferH3 => clear(&mut cfg.dns.prefer_h3),
        DnsCacheAlgorithm => clear(&mut cfg.dns.cache_algorithm),
        DnsCacheMaxSize => clear(&mut cfg.dns.cache_max_size),
        DnsEnhancedMode => clear(&mut cfg.dns.enhanced_mode),
        DnsFakeIpRange => clear(&mut cfg.dns.fake_ip_range),
        DnsFakeIpRange6 => clear(&mut cfg.dns.fake_ip_range6),
        DnsFakeIpFilter => clear(&mut cfg.dns.fake_ip_filter),
        DnsFakeIpFilterMode => clear(&mut cfg.dns.fake_ip_filter_mode),
        DnsFakeIpTtl => clear(&mut cfg.dns.fake_ip_ttl),
        DnsDefaultNameserver => clear(&mut cfg.dns.default_nameserver),
        DnsNameserverPolicy => clear(&mut cfg.dns.nameserver_policy),
        DnsNameserver => clear(&mut cfg.dns.nameserver),
        DnsFallback => clear(&mut cfg.dns.fallback),
        DnsFallbackLazyQuery => clear(&mut cfg.dns.fallback_lazy_query),
        DnsProxyServerNameserver => clear(&mut cfg.dns.proxy_server_nameserver),
        DnsProxyServerNameserverPolicy => clear(&mut cfg.dns.proxy_server_nameserver_policy),
        DnsDirectNameserver => clear(&mut cfg.dns.direct_nameserver),
        DnsDirectNameserverFollowPolicy => clear(&mut cfg.dns.direct_nameserver_follow_policy),
        DnsFallbackFilterGeoip => clear(&mut cfg.dns.fallback_filter_geoip),
        DnsFallbackFilterGeoipCode => clear(&mut cfg.dns.fallback_filter_geoip_code),
        DnsFallbackFilterGeosite => clear(&mut cfg.dns.fallback_filter_geosite),
        DnsFallbackFilterIpcidr => clear(&mut cfg.dns.fallback_filter_ipcidr),
        DnsFallbackFilterDomain => clear(&mut cfg.dns.fallback_filter_domain),
        SnifferEnable => clear(&mut cfg.sniffer.enable),
        SnifferOverrideDestination => clear(&mut cfg.sniffer.override_destination),
        SnifferForceDnsMapping => clear(&mut cfg.sniffer.force_dns_mapping),
        SnifferParsePureIp => clear(&mut cfg.sniffer.parse_pure_ip),
        SnifferForceDomain => clear(&mut cfg.sniffer.force_domain),
        SnifferSkipDomain => clear(&mut cfg.sniffer.skip_domain),
        SnifferSkipSrcAddress => clear(&mut cfg.sniffer.skip_src_address),
        SnifferSkipDstAddress => clear(&mut cfg.sniffer.skip_dst_address),
        SnifferHttpPorts => clear(&mut cfg.sniffer.sniff_http_ports),
        SnifferTlsPorts => clear(&mut cfg.sniffer.sniff_tls_ports),
        SnifferQuicPorts => clear(&mut cfg.sniffer.sniff_quic_ports),
        NtpEnable => clear(&mut cfg.ntp.enable),
        NtpServer => clear(&mut cfg.ntp.server),
        NtpPort => clear(&mut cfg.ntp.port),
        NtpInterval => clear(&mut cfg.ntp.interval),
        NtpDialerProxy => clear(&mut cfg.ntp.dialer_proxy),
        NtpWriteToSystem => clear(&mut cfg.ntp.write_to_system),
    }
}

/// 生成用于编辑弹窗的初始文本（对于 `authentication` 返回空串，避免把旧明文密码回显到终端屏幕）。
pub fn initial_edit_text(cfg: &ConfigOverrides, field: OverrideField) -> String {
    use OverrideField::*;
    match field {
        GenMixedPort => opt_to_str(cfg.general.mixed_port),
        GenPort => opt_to_str(cfg.general.port),
        GenSocksPort => opt_to_str(cfg.general.socks_port),
        GenRedirPort => opt_to_str(cfg.general.redir_port),
        GenTproxyPort => opt_to_str(cfg.general.tproxy_port),
        GenBindAddress => cfg.general.bind_address.clone().unwrap_or_default(),
        GenGlobalUa => cfg.general.global_ua.clone().unwrap_or_default(),
        GenHosts => fmt_map_edit(cfg.general.hosts.as_ref()),
        // 入站鉴权密码不回显明文；重新输入将覆盖，留空重置。
        GenAuthentication => String::new(),
        GenSkipAuthPrefixes => fmt_list_edit(cfg.general.skip_auth_prefixes.as_deref()),
        GenTestUrl => cfg.general.test_url.clone().unwrap_or_default(),
        GenDelayTestTimeout => opt_to_str(cfg.general.delay_test_timeout),
        NetRoutingMark => opt_to_str(cfg.network.routing_mark),
        NetInterfaceName => cfg.network.interface_name.clone().unwrap_or_default(),
        NetKeepAliveIdle => opt_to_str(cfg.network.keep_alive_idle),
        NetKeepAliveInterval => opt_to_str(cfg.network.keep_alive_interval),
        NetBypassDomain => fmt_list_edit(cfg.network.bypass_domain.as_deref()),
        TunDevice => cfg.tun.device.clone().unwrap_or_default(),
        TunMtu => opt_to_str(cfg.tun.mtu),
        TunCongestionController => cfg.tun.congestion_controller.clone().unwrap_or_default(),
        TunRouteAddress => fmt_list_edit(cfg.tun.route_address.as_deref()),
        TunRouteExcludeAddress => fmt_list_edit(cfg.tun.route_exclude_address.as_deref()),
        TunDnsHijack => fmt_list_edit(cfg.tun.dns_hijack.as_deref()),
        TunUdpTimeout => opt_to_str(cfg.tun.udp_timeout),
        TunIncludeInterface => fmt_list_edit(cfg.tun.include_interface.as_deref()),
        TunExcludeInterface => fmt_list_edit(cfg.tun.exclude_interface.as_deref()),
        TunIncludeUid => fmt_u32_list_edit(cfg.tun.include_uid.as_deref()),
        TunExcludeUid => fmt_u32_list_edit(cfg.tun.exclude_uid.as_deref()),
        TunExcludeSrcPort => fmt_list_edit(cfg.tun.exclude_src_port.as_deref()),
        TunExcludeDstPort => fmt_list_edit(cfg.tun.exclude_dst_port.as_deref()),
        DnsListen => cfg.dns.listen.clone().unwrap_or_default(),
        DnsListenRoutingMark => opt_to_str(cfg.dns.listen_routing_mark),
        DnsIpv6Timeout => opt_to_str(cfg.dns.ipv6_timeout),
        DnsCacheMaxSize => opt_to_str(cfg.dns.cache_max_size),
        DnsFakeIpRange => cfg.dns.fake_ip_range.clone().unwrap_or_default(),
        DnsFakeIpRange6 => cfg.dns.fake_ip_range6.clone().unwrap_or_default(),
        DnsFakeIpFilter => fmt_list_edit(cfg.dns.fake_ip_filter.as_deref()),
        DnsFakeIpTtl => opt_to_str(cfg.dns.fake_ip_ttl),
        DnsDefaultNameserver => fmt_list_edit(cfg.dns.default_nameserver.as_deref()),
        DnsNameserverPolicy => fmt_map_edit(cfg.dns.nameserver_policy.as_ref()),
        DnsNameserver => fmt_list_edit(cfg.dns.nameserver.as_deref()),
        DnsFallback => fmt_list_edit(cfg.dns.fallback.as_deref()),
        DnsProxyServerNameserver => fmt_list_edit(cfg.dns.proxy_server_nameserver.as_deref()),
        DnsProxyServerNameserverPolicy => {
            fmt_map_edit(cfg.dns.proxy_server_nameserver_policy.as_ref())
        }
        DnsDirectNameserver => fmt_list_edit(cfg.dns.direct_nameserver.as_deref()),
        DnsFallbackFilterGeoipCode => cfg
            .dns
            .fallback_filter_geoip_code
            .clone()
            .unwrap_or_default(),
        DnsFallbackFilterGeosite => fmt_list_edit(cfg.dns.fallback_filter_geosite.as_deref()),
        DnsFallbackFilterIpcidr => fmt_list_edit(cfg.dns.fallback_filter_ipcidr.as_deref()),
        DnsFallbackFilterDomain => fmt_list_edit(cfg.dns.fallback_filter_domain.as_deref()),
        SnifferForceDomain => fmt_list_edit(cfg.sniffer.force_domain.as_deref()),
        SnifferSkipDomain => fmt_list_edit(cfg.sniffer.skip_domain.as_deref()),
        SnifferSkipSrcAddress => fmt_list_edit(cfg.sniffer.skip_src_address.as_deref()),
        SnifferSkipDstAddress => fmt_list_edit(cfg.sniffer.skip_dst_address.as_deref()),
        SnifferHttpPorts => fmt_list_edit(cfg.sniffer.sniff_http_ports.as_deref()),
        SnifferTlsPorts => fmt_list_edit(cfg.sniffer.sniff_tls_ports.as_deref()),
        SnifferQuicPorts => fmt_list_edit(cfg.sniffer.sniff_quic_ports.as_deref()),
        NtpServer => cfg.ntp.server.clone().unwrap_or_default(),
        NtpPort => opt_to_str(cfg.ntp.port),
        NtpInterval => opt_to_str(cfg.ntp.interval),
        NtpDialerProxy => cfg.ntp.dialer_proxy.clone().unwrap_or_default(),
        _ => String::new(),
    }
}

/// 解析弹窗提交的文本并写入对应覆写字段；留空表示清空覆写（重置为 `None`）。
pub fn apply_edit_text(
    cfg: &mut ConfigOverrides,
    field: OverrideField,
    raw: &str,
    lang: UiLanguage,
) -> Result<(), String> {
    use OverrideField::*;
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        reset_field(cfg, field);
        return Ok(());
    }

    match field {
        GenMixedPort => {
            cfg.general.mixed_port = Some(parse_u16(trimmed, lang)?);
        }
        GenPort => {
            cfg.general.port = Some(parse_u16(trimmed, lang)?);
        }
        GenSocksPort => {
            cfg.general.socks_port = Some(parse_u16(trimmed, lang)?);
        }
        GenRedirPort => {
            cfg.general.redir_port = Some(parse_u16(trimmed, lang)?);
        }
        GenTproxyPort => {
            cfg.general.tproxy_port = Some(parse_u16(trimmed, lang)?);
        }
        GenBindAddress => cfg.general.bind_address = Some(trimmed.to_owned()),
        GenGlobalUa => cfg.general.global_ua = Some(trimmed.to_owned()),
        GenHosts => cfg.general.hosts = Some(parse_map(trimmed, lang)?),
        GenAuthentication => {
            let items = parse_str_list(trimmed);
            for item in &items {
                let valid = item
                    .split_once(':')
                    .is_some_and(|(u, p)| !u.trim().is_empty() && !p.trim().is_empty());
                if !valid {
                    return Err(t(
                        lang,
                        "鉴权条目须为 user:password 格式（多项用逗号分隔）",
                        "Auth entries must be user:password (comma-separated)",
                    )
                    .to_owned());
                }
            }
            cfg.general.authentication = Some(items);
        }
        GenSkipAuthPrefixes => cfg.general.skip_auth_prefixes = Some(parse_str_list(trimmed)),
        GenTestUrl => cfg.general.test_url = Some(trimmed.to_owned()),
        GenDelayTestTimeout => {
            cfg.general.delay_test_timeout = Some(parse_u32(trimmed, lang)?);
        }
        NetRoutingMark => cfg.network.routing_mark = Some(parse_u32(trimmed, lang)?),
        NetInterfaceName => cfg.network.interface_name = Some(trimmed.to_owned()),
        NetKeepAliveIdle => cfg.network.keep_alive_idle = Some(parse_u32(trimmed, lang)?),
        NetKeepAliveInterval => cfg.network.keep_alive_interval = Some(parse_u32(trimmed, lang)?),
        NetBypassDomain => cfg.network.bypass_domain = Some(parse_str_list(trimmed)),
        TunDevice => cfg.tun.device = Some(trimmed.to_owned()),
        TunMtu => cfg.tun.mtu = Some(parse_u32(trimmed, lang)?),
        TunCongestionController => cfg.tun.congestion_controller = Some(trimmed.to_owned()),
        TunRouteAddress => cfg.tun.route_address = Some(parse_str_list(trimmed)),
        TunRouteExcludeAddress => cfg.tun.route_exclude_address = Some(parse_str_list(trimmed)),
        TunDnsHijack => cfg.tun.dns_hijack = Some(parse_str_list(trimmed)),
        TunUdpTimeout => cfg.tun.udp_timeout = Some(parse_u32(trimmed, lang)?),
        TunIncludeInterface => cfg.tun.include_interface = Some(parse_str_list(trimmed)),
        TunExcludeInterface => cfg.tun.exclude_interface = Some(parse_str_list(trimmed)),
        TunIncludeUid => cfg.tun.include_uid = Some(parse_u32_list(trimmed, lang)?),
        TunExcludeUid => cfg.tun.exclude_uid = Some(parse_u32_list(trimmed, lang)?),
        TunExcludeSrcPort => cfg.tun.exclude_src_port = Some(parse_str_list(trimmed)),
        TunExcludeDstPort => cfg.tun.exclude_dst_port = Some(parse_str_list(trimmed)),
        DnsListen => cfg.dns.listen = Some(trimmed.to_owned()),
        DnsListenRoutingMark => cfg.dns.listen_routing_mark = Some(parse_u32(trimmed, lang)?),
        DnsIpv6Timeout => cfg.dns.ipv6_timeout = Some(parse_u32(trimmed, lang)?),
        DnsCacheMaxSize => cfg.dns.cache_max_size = Some(parse_u32(trimmed, lang)?),
        DnsFakeIpRange => cfg.dns.fake_ip_range = Some(trimmed.to_owned()),
        DnsFakeIpRange6 => cfg.dns.fake_ip_range6 = Some(trimmed.to_owned()),
        DnsFakeIpFilter => cfg.dns.fake_ip_filter = Some(parse_str_list(trimmed)),
        DnsFakeIpTtl => cfg.dns.fake_ip_ttl = Some(parse_u32(trimmed, lang)?),
        DnsDefaultNameserver => cfg.dns.default_nameserver = Some(parse_str_list(trimmed)),
        DnsNameserverPolicy => cfg.dns.nameserver_policy = Some(parse_map(trimmed, lang)?),
        DnsNameserver => cfg.dns.nameserver = Some(parse_str_list(trimmed)),
        DnsFallback => cfg.dns.fallback = Some(parse_str_list(trimmed)),
        DnsProxyServerNameserver => {
            cfg.dns.proxy_server_nameserver = Some(parse_str_list(trimmed));
        }
        DnsProxyServerNameserverPolicy => {
            cfg.dns.proxy_server_nameserver_policy = Some(parse_map(trimmed, lang)?);
        }
        DnsDirectNameserver => cfg.dns.direct_nameserver = Some(parse_str_list(trimmed)),
        DnsFallbackFilterGeoipCode => cfg.dns.fallback_filter_geoip_code = Some(trimmed.to_owned()),
        DnsFallbackFilterGeosite => cfg.dns.fallback_filter_geosite = Some(parse_str_list(trimmed)),
        DnsFallbackFilterIpcidr => cfg.dns.fallback_filter_ipcidr = Some(parse_str_list(trimmed)),
        DnsFallbackFilterDomain => cfg.dns.fallback_filter_domain = Some(parse_str_list(trimmed)),
        SnifferForceDomain => cfg.sniffer.force_domain = Some(parse_str_list(trimmed)),
        SnifferSkipDomain => cfg.sniffer.skip_domain = Some(parse_str_list(trimmed)),
        SnifferSkipSrcAddress => cfg.sniffer.skip_src_address = Some(parse_str_list(trimmed)),
        SnifferSkipDstAddress => cfg.sniffer.skip_dst_address = Some(parse_str_list(trimmed)),
        SnifferHttpPorts => cfg.sniffer.sniff_http_ports = Some(parse_str_list(trimmed)),
        SnifferTlsPorts => cfg.sniffer.sniff_tls_ports = Some(parse_str_list(trimmed)),
        SnifferQuicPorts => cfg.sniffer.sniff_quic_ports = Some(parse_str_list(trimmed)),
        NtpServer => cfg.ntp.server = Some(trimmed.to_owned()),
        NtpPort => cfg.ntp.port = Some(parse_u16(trimmed, lang)?),
        NtpInterval => cfg.ntp.interval = Some(parse_u32(trimmed, lang)?),
        NtpDialerProxy => cfg.ntp.dialer_proxy = Some(trimmed.to_owned()),
        _ => {}
    }

    Ok(())
}

/// 格式化单字段的右侧胶囊文本及是否处于“显式覆写”状态。
pub fn format_field_value(
    cfg: &ConfigOverrides,
    field: OverrideField,
    lang: UiLanguage,
) -> (String, bool) {
    use OverrideField::*;
    let follow = || (format!("[ {} ]", t(lang, "跟随订阅", "Follow")), false);
    let bool_val = |v: Option<bool>| match v {
        Some(true) => (format!("[ {} ]", t(lang, "开启", "ON")), true),
        Some(false) => (format!("[ {} ]", t(lang, "关闭", "OFF")), true),
        None => follow(),
    };
    let u16_val = |v: Option<u16>| match v {
        Some(0) => (format!("[ 0 ({}) ]", t(lang, "禁用", "Off")), true),
        Some(p) => (format!("[ :{p} ]"), true),
        None => follow(),
    };
    let u32_val = |v: Option<u32>| match v {
        Some(n) => (format!("[ {n} ]"), true),
        None => follow(),
    };
    let str_val = |v: Option<&String>| match v {
        Some(s) => (format!("[ {} ]", theme::truncate_display(s, 24)), true),
        None => follow(),
    };
    let list_val = |v: Option<&Vec<String>>| match v {
        Some(items) if items.is_empty() => (format!("[ {} ]", t(lang, "空列表", "Empty")), true),
        Some(items) => (
            format!(
                "[ {} ({}) ]",
                theme::truncate_display(&items.join(", "), 18),
                items.len()
            ),
            true,
        ),
        None => follow(),
    };
    let u32_list_val = |v: Option<&Vec<u32>>| match v {
        Some(items) if items.is_empty() => (format!("[ {} ]", t(lang, "空列表", "Empty")), true),
        Some(items) => {
            let joined = items
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join(", ");
            (
                format!(
                    "[ {} ({}) ]",
                    theme::truncate_display(&joined, 18),
                    items.len()
                ),
                true,
            )
        }
        None => follow(),
    };
    let map_val = |v: Option<&BTreeMap<String, String>>| match v {
        Some(m) if m.is_empty() => (format!("[ {} ]", t(lang, "空映射", "Empty")), true),
        Some(m) => (
            format!("[ {} {} ]", m.len(), t(lang, "项", "entries")),
            true,
        ),
        None => follow(),
    };

    match field {
        GenMixedPort => u16_val(cfg.general.mixed_port),
        GenPort => u16_val(cfg.general.port),
        GenSocksPort => u16_val(cfg.general.socks_port),
        GenRedirPort => u16_val(cfg.general.redir_port),
        GenTproxyPort => u16_val(cfg.general.tproxy_port),
        GenAllowLan => bool_val(cfg.general.allow_lan),
        GenBindAddress => str_val(cfg.general.bind_address.as_ref()),
        GenIpv6 => bool_val(cfg.general.ipv6),
        GenTcpConcurrent => bool_val(cfg.general.tcp_concurrent),
        GenUnifiedDelay => bool_val(cfg.general.unified_delay),
        GenFindProcessMode => str_val(cfg.general.find_process_mode.as_ref()),
        GenGlobalUa => str_val(cfg.general.global_ua.as_ref()),
        GenAppendSystemDns => bool_val(cfg.general.append_system_dns),
        GenHosts => map_val(cfg.general.hosts.as_ref()),
        GenAuthentication => match &cfg.general.authentication {
            Some(entries) if entries.is_empty() => {
                (format!("[ {} ]", t(lang, "空列表", "Empty")), true)
            }
            Some(entries) => (
                format!(
                    "[ {} ]",
                    theme::truncate_display(&format_masked_auth_list(entries), 24)
                ),
                true,
            ),
            None => follow(),
        },
        GenSkipAuthPrefixes => list_val(cfg.general.skip_auth_prefixes.as_ref()),
        GenTestUrl => str_val(cfg.general.test_url.as_ref()),
        GenDelayTestTimeout => u32_val(cfg.general.delay_test_timeout),
        GenCloseConnections => bool_val(cfg.general.close_connections),
        GenTrafficStatistics => bool_val(cfg.general.traffic_statistics),
        GenOnlyStatisticsProxy => bool_val(cfg.general.only_statistics_proxy),
        GenOpenLogs => bool_val(cfg.general.open_logs),
        GenCheckCertificate => bool_val(cfg.general.check_certificate),
        GenLogLevel => str_val(cfg.general.log_level.as_ref()),

        NetRoutingMark => u32_val(cfg.network.routing_mark),
        NetInterfaceName => str_val(cfg.network.interface_name.as_ref()),
        NetDisableKeepAlive => bool_val(cfg.network.disable_keep_alive),
        NetKeepAliveIdle => u32_val(cfg.network.keep_alive_idle),
        NetKeepAliveInterval => u32_val(cfg.network.keep_alive_interval),
        NetBypassDomain => list_val(cfg.network.bypass_domain.as_ref()),

        TunEnable => bool_val(cfg.tun.enable),
        TunDevice => str_val(cfg.tun.device.as_ref()),
        TunStack => str_val(cfg.tun.stack.as_ref()),
        TunAutoRoute => bool_val(cfg.tun.auto_route),
        TunAutoDetectInterface => bool_val(cfg.tun.auto_detect_interface),
        TunMtu => u32_val(cfg.tun.mtu),
        TunCongestionController => str_val(cfg.tun.congestion_controller.as_ref()),
        TunStrictRoute => bool_val(cfg.tun.strict_route),
        TunRouteAddress => list_val(cfg.tun.route_address.as_ref()),
        TunRouteExcludeAddress => list_val(cfg.tun.route_exclude_address.as_ref()),
        TunDnsHijack => list_val(cfg.tun.dns_hijack.as_ref()),
        TunUdpTimeout => u32_val(cfg.tun.udp_timeout),
        TunDisableIcmpForwarding => bool_val(cfg.tun.disable_icmp_forwarding),
        TunIncludeInterface => list_val(cfg.tun.include_interface.as_ref()),
        TunExcludeInterface => list_val(cfg.tun.exclude_interface.as_ref()),
        TunIncludeUid => u32_list_val(cfg.tun.include_uid.as_ref()),
        TunExcludeUid => u32_list_val(cfg.tun.exclude_uid.as_ref()),
        TunExcludeSrcPort => list_val(cfg.tun.exclude_src_port.as_ref()),
        TunExcludeDstPort => list_val(cfg.tun.exclude_dst_port.as_ref()),

        DnsEnable => bool_val(cfg.dns.enable),
        DnsListen => str_val(cfg.dns.listen.as_ref()),
        DnsListenRoutingMark => u32_val(cfg.dns.listen_routing_mark),
        DnsUseHosts => bool_val(cfg.dns.use_hosts),
        DnsUseSystemHosts => bool_val(cfg.dns.use_system_hosts),
        DnsIpv6 => bool_val(cfg.dns.ipv6),
        DnsIpv6Timeout => u32_val(cfg.dns.ipv6_timeout),
        DnsRespectRules => bool_val(cfg.dns.respect_rules),
        DnsPreferH3 => bool_val(cfg.dns.prefer_h3),
        DnsCacheAlgorithm => str_val(cfg.dns.cache_algorithm.as_ref()),
        DnsCacheMaxSize => u32_val(cfg.dns.cache_max_size),
        DnsEnhancedMode => str_val(cfg.dns.enhanced_mode.as_ref()),
        DnsFakeIpRange => str_val(cfg.dns.fake_ip_range.as_ref()),
        DnsFakeIpRange6 => str_val(cfg.dns.fake_ip_range6.as_ref()),
        DnsFakeIpFilter => list_val(cfg.dns.fake_ip_filter.as_ref()),
        DnsFakeIpFilterMode => str_val(cfg.dns.fake_ip_filter_mode.as_ref()),
        DnsFakeIpTtl => u32_val(cfg.dns.fake_ip_ttl),
        DnsDefaultNameserver => list_val(cfg.dns.default_nameserver.as_ref()),
        DnsNameserverPolicy => map_val(cfg.dns.nameserver_policy.as_ref()),
        DnsNameserver => list_val(cfg.dns.nameserver.as_ref()),
        DnsFallback => list_val(cfg.dns.fallback.as_ref()),
        DnsFallbackLazyQuery => bool_val(cfg.dns.fallback_lazy_query),
        DnsProxyServerNameserver => list_val(cfg.dns.proxy_server_nameserver.as_ref()),
        DnsProxyServerNameserverPolicy => map_val(cfg.dns.proxy_server_nameserver_policy.as_ref()),
        DnsDirectNameserver => list_val(cfg.dns.direct_nameserver.as_ref()),
        DnsDirectNameserverFollowPolicy => bool_val(cfg.dns.direct_nameserver_follow_policy),
        DnsFallbackFilterGeoip => bool_val(cfg.dns.fallback_filter_geoip),
        DnsFallbackFilterGeoipCode => str_val(cfg.dns.fallback_filter_geoip_code.as_ref()),
        DnsFallbackFilterGeosite => list_val(cfg.dns.fallback_filter_geosite.as_ref()),
        DnsFallbackFilterIpcidr => list_val(cfg.dns.fallback_filter_ipcidr.as_ref()),
        DnsFallbackFilterDomain => list_val(cfg.dns.fallback_filter_domain.as_ref()),

        SnifferEnable => bool_val(cfg.sniffer.enable),
        SnifferOverrideDestination => bool_val(cfg.sniffer.override_destination),
        SnifferForceDnsMapping => bool_val(cfg.sniffer.force_dns_mapping),
        SnifferParsePureIp => bool_val(cfg.sniffer.parse_pure_ip),
        SnifferForceDomain => list_val(cfg.sniffer.force_domain.as_ref()),
        SnifferSkipDomain => list_val(cfg.sniffer.skip_domain.as_ref()),
        SnifferSkipSrcAddress => list_val(cfg.sniffer.skip_src_address.as_ref()),
        SnifferSkipDstAddress => list_val(cfg.sniffer.skip_dst_address.as_ref()),
        SnifferHttpPorts => list_val(cfg.sniffer.sniff_http_ports.as_ref()),
        SnifferTlsPorts => list_val(cfg.sniffer.sniff_tls_ports.as_ref()),
        SnifferQuicPorts => list_val(cfg.sniffer.sniff_quic_ports.as_ref()),

        NtpEnable => bool_val(cfg.ntp.enable),
        NtpServer => str_val(cfg.ntp.server.as_ref()),
        NtpPort => u16_val(cfg.ntp.port),
        NtpInterval => u32_val(cfg.ntp.interval),
        NtpDialerProxy => str_val(cfg.ntp.dialer_proxy.as_ref()),
        NtpWriteToSystem => bool_val(cfg.ntp.write_to_system),
    }
}

/// 渲染独立覆写子页（`General` / `TUN` / `Sniffer` / `NTP`）。
pub fn render_subpage(
    frame: &mut Frame<'_>,
    area: Rect,
    state: &mut AppState,
    hit_map: &mut HitMap,
) {
    let fields = fields_for_subpage(state.tools.subpage, state.tools.dns_tab);
    render_override_editor(frame, area, state, fields, hit_map);
}

/// 渲染 `Tools -> DNS` 顶部分段切换栏，并返回剩余内容区。
pub fn render_dns_tabs_header(
    frame: &mut Frame<'_>,
    area: Rect,
    state: &AppState,
    hit_map: &mut HitMap,
) -> Rect {
    if area.height < 3 || area.width < 12 {
        return area;
    }
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .spacing(1)
        .constraints([Constraint::Length(1), Constraint::Min(1)])
        .split(area);

    let lang = state.language;
    let tabs: [(DnsTab, &str); 5] = [
        (DnsTab::Live, t(lang, "缓存与查询", "Cache & Live")),
        (DnsTab::Core, t(lang, "核心选项(12)", "Core(12)")),
        (DnsTab::FakeIp, "Fake-IP(5)"),
        (DnsTab::Nameserver, "Nameserver(9)"),
        (
            DnsTab::FallbackFilter,
            t(lang, "回退过滤(5)", "Fallback(5)"),
        ),
    ];

    frame.render_widget(Block::default().style(theme::canvas_style()), chunks[0]);
    let mut x = chunks[0].x;
    let right_edge = chunks[0].x.saturating_add(chunks[0].width);
    for (tab, label) in tabs {
        let pill = if area.width < 80 {
            format!(
                " {} ",
                match tab {
                    DnsTab::Live => t(lang, "查询", "Live"),
                    DnsTab::Core => t(lang, "核心", "Core"),
                    DnsTab::FakeIp => "Fake-IP",
                    DnsTab::Nameserver => "Nameserver",
                    DnsTab::FallbackFilter => t(lang, "回退", "Fallback"),
                }
            )
        } else {
            format!(" {label} ")
        };
        let w = (theme::display_width(&pill) as u16).min(right_edge.saturating_sub(x));
        if w == 0 {
            break;
        }
        let rect = Rect::new(x, chunks[0].y, w, 1);
        let style = if state.tools.dns_tab == tab {
            theme::pill_accent_style()
        } else {
            theme::pill_subtle_style()
        };
        frame.render_widget(Paragraph::new(Span::styled(pill, style)), rect);
        hit_map.register(rect, MouseTarget::ToolsDnsTab(tab));
        x = x.saturating_add(w).saturating_add(1);
    }

    chunks[1]
}

/// 渲染通用覆写列表编辑区（顶部操作栏 + 端口冲突横幅 + 可滚动字段列表）。
pub fn render_override_editor(
    frame: &mut Frame<'_>,
    area: Rect,
    state: &mut AppState,
    fields: &[OverrideField],
    hit_map: &mut HitMap,
) {
    let lang = state.language;
    if area.height < 4 || area.width < 12 {
        return;
    }

    let conflicts = if state.tools.subpage == ToolsSubpage::General {
        validate_port_conflicts(&state.tools.config_overrides.general)
    } else {
        Vec::new()
    };

    let has_banner = !conflicts.is_empty();
    let chunks = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(if has_banner { 2 } else { 0 }),
        Constraint::Min(1),
        Constraint::Length(if area.height >= 10 { 2 } else { 0 }),
    ])
    .split(area);
    render_toolbar(frame, chunks[0], state, hit_map);

    if has_banner {
        let warn_text = format!(
            " ! {}: {}",
            t(lang, "端口冲突", "Port conflict"),
            conflicts.join(" | ")
        );
        frame.render_widget(
            Paragraph::new(Span::styled(warn_text, theme::status_error_style()))
                .style(theme::inner_card_style())
                .wrap(Wrap { trim: true }),
            chunks[1],
        );
    }
    let list_chunk = chunks[2];

    let list_block = theme::card_block();
    let inner = list_block.inner(list_chunk);
    frame.render_widget(list_block, list_chunk);
    if inner.height == 0 || inner.width < 10 {
        return;
    }
    hit_map.register(inner, MouseTarget::ScrollArea(ScrollRegion::ToolsOverrides));

    if fields.is_empty() {
        return;
    }

    let total = fields.len();
    let selected = state.tools.config_overrides_selected.min(total - 1);
    state.tools.config_overrides_selected = selected;
    let meta = field_meta(fields[selected]);
    frame.render_widget(
        Paragraph::new(Line::from(vec![
            Span::styled(
                format!(" {}/{}   {}   ", selected + 1, total, meta.yaml_key),
                theme::title_style(),
            ),
            Span::styled(meta.hint(lang), theme::muted_style()),
        ]))
        .wrap(Wrap { trim: true }),
        chunks[3],
    );
    // 选项少或窗口足够高才增加行间距，避免常用键被迫滚到下一屏。
    let density = state.preferences.density;
    let stride = if density.comfortable()
        && inner.height >= 22
        && usize::from(inner.height) >= total * 2 - 1
    {
        2
    } else {
        1
    };
    let avail = usize::from(inner.height.div_ceil(stride));
    let scroll = compute_scroll_offset(selected, state.tools.config_overrides_scroll, avail, total);
    state.tools.config_overrides_scroll = scroll;

    for (vis_idx, &field) in fields.iter().enumerate().skip(scroll).take(avail) {
        let row_y = inner.y + (vis_idx - scroll) as u16 * stride;
        let gutter = if state.tools.subpage == ToolsSubpage::General && inner.width >= 69 {
            12
        } else {
            0
        };
        let row_rect = Rect::new(inner.x + gutter, row_y, inner.width - gutter, 1);
        if gutter > 0 && (vis_idx == scroll || matches!(vis_idx, 5 | 8 | 12 | 14 | 16 | 19)) {
            let title = match vis_idx {
                0..=4 => t(lang, "端口", "Ports"),
                5..=7 => t(lang, "网络", "Network"),
                8..=11 => t(lang, "连接", "Connections"),
                12..=13 => t(lang, "解析", "DNS"),
                14..=15 => t(lang, "认证", "Auth"),
                16..=18 => t(lang, "测速", "Latency"),
                _ => t(lang, "高级", "Advanced"),
            };
            frame.render_widget(
                Paragraph::new(title).style(theme::muted_style()),
                Rect::new(inner.x, row_y, gutter, 1),
            );
        }
        let is_sel = vis_idx == selected;
        render_override_field_row(
            frame,
            row_rect,
            &state.tools.config_overrides,
            field,
            is_sel,
            lang,
            MouseTarget::ToolsOverrideRow(vis_idx),
            hit_map,
        );
    }
}

/// 渲染覆写操作栏（`[ 保存并应用 ]` / `[ 重置单键 ]` / `[ 编辑 YAML ]` + 未保存状态提示）。
pub fn render_toolbar(frame: &mut Frame<'_>, area: Rect, state: &AppState, hit_map: &mut HitMap) {
    let lang = state.language;
    let inner = area;
    if inner.height == 0 || inner.width < 10 {
        return;
    }

    let status_badge = if state.tools.config_overrides_saving {
        Span::styled(
            format!(
                " {} ",
                t(lang, "正在保存并热重载...", "Saving & reloading...")
            ),
            theme::status_warn_style(),
        )
    } else if state.tools.config_overrides_dirty {
        Span::styled(
            format!(" * R {} ", t(lang, "放弃未保存修改", "Discard edits")),
            theme::status_warn_style(),
        )
    } else {
        Span::styled(
            format!(
                " {} ",
                t(lang, "未设项沿用订阅", "Unset keys follow profile")
            ),
            theme::muted_style(),
        )
    };

    let mut x = inner.x;
    let right_edge = inner.x.saturating_add(inner.width);
    let (save_lbl, reset_lbl, yaml_lbl) = if inner.width < 75 {
        (
            format!(" s {} ", t(lang, "应用", "Apply")),
            format!(" r {} ", t(lang, "重置", "Reset")),
            " y YAML ".to_string(),
        )
    } else {
        (
            format!(" s  {} ", t(lang, "保存并应用", "Save & Apply")),
            format!(" r  {} ", t(lang, "重置单键", "Reset Key")),
            format!(" y  {} ", t(lang, "编辑 YAML", "Edit YAML")),
        )
    };

    let btns = [
        (
            save_lbl,
            if state.tools.config_overrides_dirty {
                theme::pill_accent_style()
            } else {
                theme::pill_active_tint_style()
            },
            MouseTarget::ToolsOverrideSaveButton,
        ),
        (
            reset_lbl,
            theme::pill_subtle_style(),
            MouseTarget::ToolsOverrideResetButton,
        ),
        (
            yaml_lbl,
            theme::pill_subtle_style(),
            MouseTarget::ToolsOverrideYamlButton,
        ),
    ];

    for (lbl, st, target) in btns {
        let w = (theme::display_width(&lbl) as u16).min(right_edge.saturating_sub(x));
        if w == 0 {
            break;
        }
        let rect = Rect::new(x, inner.y, w, 1);
        frame.render_widget(Paragraph::new(Span::styled(lbl, st)), rect);
        hit_map.register(rect, target);
        x = x.saturating_add(w).saturating_add(1);
    }

    if x < right_edge {
        let status_area = Rect::new(x, inner.y, right_edge - x, 1);
        if state.tools.config_overrides_dirty && !state.tools.config_overrides_saving {
            let width = (status_badge.width() as u16).min(status_area.width);
            hit_map.register(
                Rect {
                    width,
                    ..status_area
                },
                MouseTarget::ToolsOverrideReloadButton,
            );
        }
        frame.render_widget(
            Paragraph::new(status_badge).style(theme::card_style()),
            status_area,
        );
    }
}

/// 渲染单行覆写字段（可供独立子页与 `Tools -> Network` 增强区复用）。
#[allow(clippy::too_many_arguments)]
pub fn render_override_field_row(
    frame: &mut Frame<'_>,
    row_rect: Rect,
    overrides: &ConfigOverrides,
    field: OverrideField,
    is_selected: bool,
    lang: UiLanguage,
    target: MouseTarget,
    hit_map: &mut HitMap,
) {
    let meta = field_meta(field);
    let (val_text, is_overridden) = format_field_value(overrides, field, lang);
    let row_bg = if is_selected {
        theme::colors().bg_active_tint
    } else {
        theme::colors().bg_card
    };
    let row_style = Style::default().fg(theme::colors().text_primary).bg(row_bg);
    frame.render_widget(Block::default().style(row_style), row_rect);
    hit_map.register(row_rect, target);

    let val_w = (theme::display_width(&val_text) as u16).min(row_rect.width.saturating_sub(4));
    let left_budget = usize::from(row_rect.width.saturating_sub(val_w + 2));

    let label_w = 26usize.min(left_budget.saturating_sub(4));
    let short_label = theme::truncate_display(meta.label(lang), label_w);
    let pad = label_w.saturating_sub(theme::display_width(&short_label));
    let hint_budget = left_budget.saturating_sub(label_w + 5);
    let hint_text = meta.yaml_key;

    let mut spans = Vec::with_capacity(6);
    if is_selected {
        spans.push(theme::accent_bar_span());
        spans.push(Span::styled(
            format!(" {} ", icons::ARROW_RIGHT),
            Style::default().fg(theme::colors().accent).bg(row_bg),
        ));
    } else {
        spans.push(Span::styled("    ", row_style));
    }
    spans.push(Span::styled(
        short_label,
        Style::default()
            .fg(if is_selected {
                theme::colors().accent
            } else {
                theme::colors().text_primary
            })
            .bg(row_bg)
            .add_modifier(Modifier::BOLD),
    ));
    spans.push(Span::styled(" ".repeat(pad + 1), row_style));
    if hint_budget >= 6 {
        spans.push(Span::styled(
            theme::truncate_display(hint_text, hint_budget),
            Style::default().fg(theme::colors().text_muted).bg(row_bg),
        ));
    }

    frame.render_widget(Paragraph::new(Line::from(spans)).style(row_style), row_rect);

    if val_w > 0 {
        let pill_style = if is_overridden {
            theme::pill_active_tint_style()
        } else {
            theme::pill_subtle_style()
        };
        let rx = row_rect.x + row_rect.width - val_w - u16::from(row_rect.width > val_w + 1);
        frame.render_widget(
            Paragraph::new(Span::styled(val_text, pill_style)),
            Rect::new(rx, row_rect.y, val_w, 1),
        );
    }
}

/// 渲染单键覆写文本编辑弹窗。
pub fn render_edit_override_modal(
    frame: &mut Frame<'_>,
    full_area: Rect,
    field: OverrideField,
    value: &str,
    error: Option<&str>,
    lang: UiLanguage,
    hit_map: &mut HitMap,
) {
    let meta = field_meta(field);
    let modal = centered_rect(full_area, 64, 11);
    frame.render_widget(Clear, modal);
    let block = theme::modal_block();
    let inner = block.inner(modal);
    frame.render_widget(block, modal);
    hit_map.register(modal, MouseTarget::ModalBody);
    if inner.height < 6 || inner.width < 20 {
        return;
    }

    let title = format!("{} ({})", meta.label(lang), meta.yaml_key);
    frame.render_widget(
        Paragraph::new(Span::styled(title, theme::heading_style())).style(theme::modal_style()),
        Rect::new(inner.x, inner.y, inner.width, 1),
    );
    frame.render_widget(
        Paragraph::new(Span::styled(
            format!(
                "{}  ({})",
                meta.hint(lang),
                t(lang, "留空提交将重置为跟随订阅", "Empty resets to Follow")
            ),
            theme::muted_style(),
        ))
        .style(theme::modal_style()),
        Rect::new(inner.x, inner.y + 1, inner.width, 1),
    );

    let input_rect = Rect::new(inner.x, inner.y + 3, inner.width, 1);
    let display_val = if field == OverrideField::GenAuthentication && !value.is_empty() {
        // 避免明文密码在终端屏幕长时间停留：仅保留用户输入长度提示或用户名脱敏
        value
            .split(',')
            .map(cordtui_domain::mask_auth_entry)
            .collect::<Vec<_>>()
            .join(", ")
    } else {
        value.to_owned()
    };
    let shown = format!(
        " {}_",
        theme::truncate_display(&display_val, usize::from(inner.width).saturating_sub(3))
    );
    frame.render_widget(
        Paragraph::new(Span::styled(shown, theme::pill_active_tint_style()))
            .style(theme::inner_card_style()),
        input_rect,
    );

    if let Some(err) = error {
        frame.render_widget(
            Paragraph::new(Span::styled(
                theme::truncate_display(err, usize::from(inner.width)),
                theme::status_error_style(),
            ))
            .style(theme::modal_style()),
            Rect::new(inner.x, inner.y + 5, inner.width, 1),
        );
    }

    render_modal_footer_buttons(
        frame,
        inner,
        t(lang, "确认修改", "Set value"),
        lang,
        hit_map,
    );
}

/// 渲染 `overrides.yaml` 原始 YAML 多行快速编辑与校验弹窗。
#[allow(clippy::too_many_arguments)]
pub fn render_edit_yaml_modal(
    frame: &mut Frame<'_>,
    providers_only: bool,
    extension: bool,
    full_area: Rect,
    content: &str,
    scroll: usize,
    error: Option<&str>,
    lang: UiLanguage,
    hit_map: &mut HitMap,
) {
    let w = full_area.width.saturating_sub(8).clamp(48, 86);
    let h = full_area.height.saturating_sub(4).clamp(14, 26);
    let modal = centered_rect(full_area, w, h);
    frame.render_widget(Clear, modal);
    let block = theme::modal_block();
    let inner = block.inner(modal);
    frame.render_widget(block, modal);
    hit_map.register(modal, MouseTarget::ModalBody);
    if inner.height < 8 || inner.width < 24 {
        return;
    }

    frame.render_widget(
        Paragraph::new(Span::styled(
            if extension {
                t(
                    lang,
                    "配置扩展 YAML · Ctrl+U 清空，Ctrl+S 校验保存",
                    "Profile extension YAML · Ctrl+U clear, Ctrl+S validate and save",
                )
            } else if providers_only {
                t(
                    lang,
                    "新增集合 YAML (proxy-providers / rule-providers)",
                    "Add providers (proxy-providers / rule-providers)",
                )
            } else {
                t(
                    lang,
                    "overrides.yaml 快速编辑（外部控制器键将自动剥离）",
                    "overrides.yaml Quick Editor (controller keys auto-stripped)",
                )
            },
            theme::heading_style(),
        ))
        .style(theme::modal_style()),
        Rect::new(inner.x, inner.y, inner.width, 1),
    );
    frame.render_widget(
        Paragraph::new(Span::styled(
            t(
                lang,
                "Enter 换行  Ctrl+U 清空  Ctrl+S 校验保存  Esc 关闭",
                "Enter newline  Ctrl+U clear  Ctrl+S save  Esc close",
            ),
            theme::muted_style(),
        ))
        .style(theme::modal_style()),
        Rect::new(inner.x, inner.y + 1, inner.width, 1),
    );

    let err_h = u16::from(error.is_some());
    let body_h = inner.height.saturating_sub(5 + err_h);
    let body_rect = Rect::new(inner.x, inner.y + 2, inner.width, body_h);
    frame.render_widget(Block::default().style(theme::inner_card_style()), body_rect);
    hit_map.register(body_rect, MouseTarget::ModalScrollable);

    let lines: Vec<Line<'_>> = if content.is_empty() {
        vec![Line::from(Span::styled(
            t(
                lang,
                " # (空 overrides.yaml，输入 YAML 内容)_",
                " # (empty overrides.yaml)_",
            ),
            theme::muted_style(),
        ))]
    } else {
        let raw_lines: Vec<&str> = content.split('\n').collect();
        let total = raw_lines.len();
        raw_lines
            .into_iter()
            .enumerate()
            .skip(scroll.min(total.saturating_sub(1)))
            .take(usize::from(body_h))
            .map(|(idx, line)| {
                let cursor = if idx + 1 == total { "_" } else { "" };
                Line::from(vec![
                    Span::styled(format!("{:>3} ", idx + 1), theme::muted_style()),
                    Span::styled(
                        format!("{line}{cursor}"),
                        Style::default()
                            .fg(theme::colors().text_primary)
                            .bg(theme::colors().bg_card_inner),
                    ),
                ])
            })
            .collect()
    };
    frame.render_widget(
        Paragraph::new(lines).style(theme::inner_card_style()),
        body_rect,
    );

    if let Some(err) = error {
        frame.render_widget(
            Paragraph::new(Span::styled(
                theme::truncate_display(err, usize::from(inner.width)),
                theme::status_error_style(),
            ))
            .style(theme::modal_style()),
            Rect::new(inner.x, inner.y + 2 + body_h, inner.width, 1),
        );
    }

    render_modal_footer_buttons(frame, inner, t(lang, "校验保存", "Save"), lang, hit_map);
}

fn render_modal_footer_buttons(
    frame: &mut Frame<'_>,
    inner: Rect,
    label: &str,
    lang: UiLanguage,
    hit_map: &mut HitMap,
) {
    let btn_y = inner.y + inner.height.saturating_sub(1);
    let ok_lbl = format!("[ {label} ]");
    let cancel_lbl = format!("[ {} ]", t(lang, "取消", "Cancel"));
    let ok_w = theme::display_width(&ok_lbl) as u16;
    let cancel_w = theme::display_width(&cancel_lbl) as u16;

    let cancel_x = inner.x + inner.width.saturating_sub(cancel_w);
    let ok_x = cancel_x.saturating_sub(ok_w + 2);
    if ok_x >= inner.x {
        let ok_rect = Rect::new(ok_x, btn_y, ok_w, 1);
        frame.render_widget(
            Paragraph::new(Span::styled(ok_lbl, theme::pill_accent_style())),
            ok_rect,
        );
        hit_map.register(ok_rect, MouseTarget::ModalConfirm);
    }
    if cancel_x >= inner.x {
        let cancel_rect = Rect::new(cancel_x, btn_y, cancel_w, 1);
        frame.render_widget(
            Paragraph::new(Span::styled(cancel_lbl, theme::pill_subtle_style())),
            cancel_rect,
        );
        hit_map.register(cancel_rect, MouseTarget::ModalCancel);
    }
}

fn centered_rect(area: Rect, width: u16, height: u16) -> Rect {
    let w = width.min(area.width);
    let h = height.min(area.height);
    let x = area.x + area.width.saturating_sub(w) / 2;
    let y = area.y + area.height.saturating_sub(h) / 2;
    Rect::new(x, y, w, h)
}

fn cycle_opt_bool(slot: &mut Option<bool>) {
    *slot = match *slot {
        None => Some(true),
        Some(true) => Some(false),
        Some(false) => None,
    };
}

fn cycle_opt_enum(slot: &mut Option<String>, variants: &[&str]) {
    *slot = match slot.as_deref() {
        None => variants.first().map(|s| (*s).to_owned()),
        Some(cur) => {
            let pos = variants.iter().position(|v| v.eq_ignore_ascii_case(cur));
            match pos {
                Some(idx) if idx + 1 < variants.len() => Some(variants[idx + 1].to_owned()),
                _ => None,
            }
        }
    };
}

fn opt_to_str<T: ToString>(val: Option<T>) -> String {
    val.map(|v| v.to_string()).unwrap_or_default()
}

fn fmt_list_edit(items: Option<&[String]>) -> String {
    items.map(|s| s.join(", ")).unwrap_or_default()
}

fn fmt_u32_list_edit(items: Option<&[u32]>) -> String {
    items
        .map(|s| {
            s.iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join(", ")
        })
        .unwrap_or_default()
}

fn fmt_map_edit(map: Option<&BTreeMap<String, String>>) -> String {
    map.map(|m| {
        m.iter()
            .map(|(k, v)| format!("{k}={v}"))
            .collect::<Vec<_>>()
            .join(", ")
    })
    .unwrap_or_default()
}

fn parse_u16(s: &str, lang: UiLanguage) -> Result<u16, String> {
    s.parse::<u16>()
        .map_err(|_| t(lang, "请输入 0~65535 的整数端口", "Enter integer 0..65535").to_owned())
}

fn parse_u32(s: &str, lang: UiLanguage) -> Result<u32, String> {
    s.parse::<u32>()
        .map_err(|_| t(lang, "请输入非负整数", "Enter a non-negative integer").to_owned())
}

fn parse_str_list(s: &str) -> Vec<String> {
    s.split([',', '\n'])
        .map(str::trim)
        .filter(|item| !item.is_empty())
        .map(ToOwned::to_owned)
        .collect()
}

fn parse_u32_list(s: &str, lang: UiLanguage) -> Result<Vec<u32>, String> {
    let mut out = Vec::new();
    for item in s
        .split([',', '\n'])
        .map(str::trim)
        .filter(|i| !i.is_empty())
    {
        let n = item.parse::<u32>().map_err(|_| {
            t(
                lang,
                "UID 列表须为逗号分隔的非负整数",
                "UID list must be comma-separated uint32",
            )
            .to_owned()
        })?;
        out.push(n);
    }
    Ok(out)
}

fn parse_map(s: &str, lang: UiLanguage) -> Result<BTreeMap<String, String>, String> {
    let mut out = BTreeMap::new();
    for pair in s
        .split([',', '\n'])
        .map(str::trim)
        .filter(|i| !i.is_empty())
    {
        let Some((k, v)) = pair.split_once('=') else {
            return Err(t(
                lang,
                "映射格式须为 key=value，多项用逗号分隔",
                "Map format must be key=value, comma-separated",
            )
            .to_owned());
        };
        let tk = k.trim();
        let tv = v.trim();
        if tk.is_empty() || tv.is_empty() {
            return Err(t(
                lang,
                "映射键值不能为空",
                "Map key and value must not be empty",
            )
            .to_owned());
        }
        out.insert(tk.to_owned(), tv.to_owned());
    }
    Ok(out)
}
