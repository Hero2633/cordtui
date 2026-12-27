//! 中英双语系统（`UiLanguage::ZhCn` / `UiLanguage::EnUs`）。
//! 严格零违禁模糊宽字符，侧栏与页面标签遵循 2 空格呼吸感规范。

use cordtui_domain::{
    ConnectionSortField, LogLevel, ProxySortOrder, TrafficRange, TunnelMode, UiLanguage,
};

use crate::action::{CommandId, ProxiesLayout, ProxiesViewMode, ProxyCardSize, Tab, ToolsSubpage};

/// 侧边栏 6 项主导航标签（数字序号 + 固定 2 空格呼吸感，零模糊宽图标）。
pub fn nav_label(tab: Tab, lang: UiLanguage, compact: bool) -> &'static str {
    match (tab, lang, compact) {
        (Tab::Dashboard, UiLanguage::ZhCn, false) => "1  仪表盘",
        (Tab::Proxies, UiLanguage::ZhCn, false) => "2  代理节点",
        (Tab::Profiles, UiLanguage::ZhCn, false) => "3  配置管理",
        (Tab::Requests, UiLanguage::ZhCn, false) => "4  请求分析",
        (Tab::Traffic, UiLanguage::ZhCn, false) => "5  流量统计",
        (Tab::Tools, UiLanguage::ZhCn, false) => "6  工具",

        (Tab::Dashboard, UiLanguage::ZhCn, true) => "1  仪表",
        (Tab::Proxies, UiLanguage::ZhCn, true) => "2  代理",
        (Tab::Profiles, UiLanguage::ZhCn, true) => "3  配置",
        (Tab::Requests, UiLanguage::ZhCn, true) => "4  请求",
        (Tab::Traffic, UiLanguage::ZhCn, true) => "5  流量",
        (Tab::Tools, UiLanguage::ZhCn, true) => "6  工具",

        (Tab::Dashboard, UiLanguage::EnUs, false) => "1  Dashboard",
        (Tab::Proxies, UiLanguage::EnUs, false) => "2  Proxies",
        (Tab::Profiles, UiLanguage::EnUs, false) => "3  Profiles",
        (Tab::Requests, UiLanguage::EnUs, false) => "4  Requests",
        (Tab::Traffic, UiLanguage::EnUs, false) => "5  Traffic",
        (Tab::Tools, UiLanguage::EnUs, false) => "6  Tools",

        (Tab::Dashboard, UiLanguage::EnUs, true) => "1  Dash",
        (Tab::Proxies, UiLanguage::EnUs, true) => "2  Proxy",
        (Tab::Profiles, UiLanguage::EnUs, true) => "3  Prof",
        (Tab::Requests, UiLanguage::EnUs, true) => "4  Req",
        (Tab::Traffic, UiLanguage::EnUs, true) => "5  Stats",
        (Tab::Tools, UiLanguage::EnUs, true) => "6  Tools",
    }
}

/// 主画布顶部大标题。
pub fn page_title(tab: Tab, lang: UiLanguage) -> &'static str {
    match (tab, lang) {
        (Tab::Dashboard, UiLanguage::ZhCn) => "仪表盘",
        (Tab::Proxies, UiLanguage::ZhCn) => "代理",
        (Tab::Profiles, UiLanguage::ZhCn) => "配置",
        (Tab::Requests, UiLanguage::ZhCn) => "请求",
        (Tab::Traffic, UiLanguage::ZhCn) => "流量统计",
        (Tab::Tools, UiLanguage::ZhCn) => "工具",

        (Tab::Dashboard, UiLanguage::EnUs) => "Dashboard",
        (Tab::Proxies, UiLanguage::EnUs) => "Proxies",
        (Tab::Profiles, UiLanguage::EnUs) => "Profiles",
        (Tab::Requests, UiLanguage::EnUs) => "Requests",
        (Tab::Traffic, UiLanguage::EnUs) => "Traffic",
        (Tab::Tools, UiLanguage::EnUs) => "Tools",
    }
}

/// Tools 二级子页标题。
pub fn tools_subpage_title(subpage: ToolsSubpage, lang: UiLanguage) -> &'static str {
    match (subpage, lang) {
        (ToolsSubpage::Menu, UiLanguage::ZhCn) => "工具",
        (ToolsSubpage::Resources, UiLanguage::ZhCn) => "资源管理",
        (ToolsSubpage::Network, UiLanguage::ZhCn) => "网络设置",
        (ToolsSubpage::Dns, UiLanguage::ZhCn) => "DNS 工具",
        (ToolsSubpage::Logs, UiLanguage::ZhCn) => "运行日志",
        (ToolsSubpage::Tailscale, UiLanguage::ZhCn) => "Tailscale 组网",
        (ToolsSubpage::MitmCapture, UiLanguage::ZhCn) => "MITM 抓包",
        (ToolsSubpage::MitmCertificate, UiLanguage::ZhCn) => "MITM 证书",
        (ToolsSubpage::MitmModules, UiLanguage::ZhCn) => "MITM 模块",
        (ToolsSubpage::MitmHostnames, UiLanguage::ZhCn) => "MITM 主机名",
        (ToolsSubpage::MitmOptions, UiLanguage::ZhCn) => "MITM 选项",
        (ToolsSubpage::About, lang) => t(lang, "关于", "About"),
        (ToolsSubpage::Theme, UiLanguage::ZhCn) => "外观主题",
        (ToolsSubpage::Keybindings, UiLanguage::ZhCn) => "快捷键管理",
        (ToolsSubpage::Backup, UiLanguage::ZhCn) => "备份与恢复",
        (ToolsSubpage::General, UiLanguage::ZhCn) => "常规",
        (ToolsSubpage::Tun, UiLanguage::ZhCn) => "TUN 覆写配置",
        (ToolsSubpage::Sniffer, UiLanguage::ZhCn) => "Sniffer 嗅探覆写",
        (ToolsSubpage::Ntp, UiLanguage::ZhCn) => "NTP 时间同步覆写",

        (ToolsSubpage::Menu, UiLanguage::EnUs) => "Tools",
        (ToolsSubpage::Resources, UiLanguage::EnUs) => "Resources",
        (ToolsSubpage::Network, UiLanguage::EnUs) => "Network",
        (ToolsSubpage::Dns, UiLanguage::EnUs) => "DNS Tools",
        (ToolsSubpage::Logs, UiLanguage::EnUs) => "Logs",
        (ToolsSubpage::Tailscale, UiLanguage::EnUs) => "Tailscale",
        (ToolsSubpage::MitmCapture, UiLanguage::EnUs) => "MITM Capture",
        (ToolsSubpage::MitmCertificate, UiLanguage::EnUs) => "MITM Certificate",
        (ToolsSubpage::MitmModules, UiLanguage::EnUs) => "MITM Modules",
        (ToolsSubpage::MitmHostnames, UiLanguage::EnUs) => "MITM Hostnames",
        (ToolsSubpage::MitmOptions, UiLanguage::EnUs) => "MITM Options",
        (ToolsSubpage::Theme, UiLanguage::EnUs) => "Theme",
        (ToolsSubpage::Keybindings, UiLanguage::EnUs) => "Keybindings",
        (ToolsSubpage::Backup, UiLanguage::EnUs) => "Backup & Restore",
        (ToolsSubpage::General, UiLanguage::EnUs) => "General Overrides",
        (ToolsSubpage::Tun, UiLanguage::EnUs) => "TUN Overrides",
        (ToolsSubpage::Sniffer, UiLanguage::EnUs) => "Sniffer Overrides",
        (ToolsSubpage::Ntp, UiLanguage::EnUs) => "NTP Overrides",
    }
}

pub fn tunnel_mode_label(mode: TunnelMode, lang: UiLanguage) -> &'static str {
    match (mode, lang) {
        (TunnelMode::Rule, UiLanguage::ZhCn) => "规则",
        (TunnelMode::Global, UiLanguage::ZhCn) => "全局",
        (TunnelMode::Direct, UiLanguage::ZhCn) => "直连",
        (TunnelMode::Rule, UiLanguage::EnUs) => "Rule",
        (TunnelMode::Global, UiLanguage::EnUs) => "Global",
        (TunnelMode::Direct, UiLanguage::EnUs) => "Direct",
    }
}

pub fn proxy_sort_label(sort: ProxySortOrder, lang: UiLanguage) -> &'static str {
    match (sort, lang) {
        (ProxySortOrder::Default, UiLanguage::ZhCn) => "默认",
        (ProxySortOrder::DelayAsc, UiLanguage::ZhCn) => "延迟",
        (ProxySortOrder::NameAsc, UiLanguage::ZhCn) => "名称",
        (ProxySortOrder::Default, UiLanguage::EnUs) => "Default",
        (ProxySortOrder::DelayAsc, UiLanguage::EnUs) => "Delay",
        (ProxySortOrder::NameAsc, UiLanguage::EnUs) => "Name",
    }
}

pub fn proxies_view_mode_label(mode: ProxiesViewMode, lang: UiLanguage) -> &'static str {
    match (mode, lang) {
        (ProxiesViewMode::Tab, UiLanguage::ZhCn) => "分组",
        (ProxiesViewMode::List, UiLanguage::ZhCn) => "列表",
        (ProxiesViewMode::Tab, UiLanguage::EnUs) => "Tabs",
        (ProxiesViewMode::List, UiLanguage::EnUs) => "List",
    }
}

pub fn proxies_layout_label(layout: ProxiesLayout, lang: UiLanguage) -> &'static str {
    match (layout, lang) {
        (ProxiesLayout::Tight, UiLanguage::ZhCn) => "紧凑",
        (ProxiesLayout::Standard, UiLanguage::ZhCn) => "标准",
        (ProxiesLayout::Loose, UiLanguage::ZhCn) => "宽松",
        (ProxiesLayout::Tight, UiLanguage::EnUs) => "Tight",
        (ProxiesLayout::Standard, UiLanguage::EnUs) => "Std",
        (ProxiesLayout::Loose, UiLanguage::EnUs) => "Loose",
    }
}

pub fn proxies_card_size_label(size: ProxyCardSize, lang: UiLanguage) -> &'static str {
    match (size, lang) {
        (ProxyCardSize::Compact, UiLanguage::ZhCn) => "短",
        (ProxyCardSize::Standard, UiLanguage::ZhCn) => "中",
        (ProxyCardSize::Loose, UiLanguage::ZhCn) => "高",
        (ProxyCardSize::Compact, UiLanguage::EnUs) => "S",
        (ProxyCardSize::Standard, UiLanguage::EnUs) => "M",
        (ProxyCardSize::Loose, UiLanguage::EnUs) => "L",
    }
}

pub fn conn_sort_label(sort: ConnectionSortField, lang: UiLanguage) -> &'static str {
    match (sort, lang) {
        (ConnectionSortField::StartTime, UiLanguage::ZhCn) => "时间",
        (ConnectionSortField::Download, UiLanguage::ZhCn) => "下载",
        (ConnectionSortField::Upload, UiLanguage::ZhCn) => "上传",
        (ConnectionSortField::TotalTraffic, UiLanguage::ZhCn) => "总流量",
        (ConnectionSortField::Rate, UiLanguage::ZhCn) => "速率",
        (ConnectionSortField::StartTime, UiLanguage::EnUs) => "Time",
        (ConnectionSortField::Download, UiLanguage::EnUs) => "Down",
        (ConnectionSortField::Upload, UiLanguage::EnUs) => "Up",
        (ConnectionSortField::TotalTraffic, UiLanguage::EnUs) => "Total",
        (ConnectionSortField::Rate, UiLanguage::EnUs) => "Rate",
    }
}

pub fn traffic_range_label(range: TrafficRange, lang: UiLanguage) -> &'static str {
    match (range, lang) {
        (TrafficRange::Day, UiLanguage::ZhCn) => "日",
        (TrafficRange::Week, UiLanguage::ZhCn) => "周",
        (TrafficRange::Month, UiLanguage::ZhCn) => "月",
        (TrafficRange::Day, UiLanguage::EnUs) => "Day",
        (TrafficRange::Week, UiLanguage::EnUs) => "Week",
        (TrafficRange::Month, UiLanguage::EnUs) => "Month",
    }
}

pub fn log_level_label(level: LogLevel) -> &'static str {
    match level {
        LogLevel::Debug => "Debug",
        LogLevel::Info => "Info",
        LogLevel::Warning => "Warn",
        LogLevel::Error => "Error",
        LogLevel::Silent => "Silent",
    }
}

pub fn command_description(id: CommandId, lang: UiLanguage) -> &'static str {
    match (id, lang) {
        (CommandId::GoRequests, UiLanguage::ZhCn) => "连接、历史与 DNS",
        (CommandId::GoTraffic, UiLanguage::ZhCn) => "流量趋势与排行",
        (CommandId::CopyEnv, lang) => t(lang, "显示终端代理环境变量", "Show proxy exports"),
        (CommandId::CheckUpdates, lang) => {
            t(lang, "检查两个项目的正式版", "Check both stable releases")
        }
        (CommandId::Upgrade(crate::UpgradeScope::Pair), lang) => t(
            lang,
            "升级或修复 cordtui 和 cordd",
            "Upgrade or repair cordtui and cordd",
        ),
        (CommandId::Upgrade(crate::UpgradeScope::Core), lang) => {
            t(lang, "升级 Concord 内核", "Upgrade Concord")
        }
        (CommandId::Upgrade(crate::UpgradeScope::All), lang) => t(
            lang,
            "全部升级，跳过待验证内核",
            "Upgrade all, skip unverified cores",
        ),
        (CommandId::ToggleAutoCheck, lang) => {
            t(lang, "切换每日自动检查", "Toggle daily update checks")
        }
        (CommandId::About, lang) => t(lang, "关于与版本检查", "About and updates"),
        (CommandId::General, lang) => t(lang, "常规设置", "General settings"),
        (CommandId::GoLogs, UiLanguage::ZhCn) => "实时运行日志",
        (CommandId::GoDns, UiLanguage::ZhCn) => "DNS 记录与配置",
        (CommandId::DnsQueryModal, UiLanguage::ZhCn) => "查询 A / AAAA 记录",
        (CommandId::ModeRule, UiLanguage::ZhCn) => "切换出站模式为规则（Rule）",
        (CommandId::ModeGlobal, UiLanguage::ZhCn) => "切换出站模式为全局（Global）",
        (CommandId::ModeDirect, UiLanguage::ZhCn) => "切换出站模式为直连（Direct）",
        (CommandId::TunOn, UiLanguage::ZhCn) => "开启虚拟网卡（TUN）",
        (CommandId::TunOff, UiLanguage::ZhCn) => "关闭虚拟网卡（TUN）",
        (CommandId::TunToggle, UiLanguage::ZhCn) => "切换虚拟网卡（TUN）状态",
        (CommandId::SysProxyOn, UiLanguage::ZhCn) => "开启系统代理（profile.d / APT / env）",
        (CommandId::SysProxyOff, UiLanguage::ZhCn) => "关闭系统代理并移除代理文件",
        (CommandId::SysProxyToggle, UiLanguage::ZhCn) => "切换系统代理开关状态",
        (CommandId::DelayGroup, UiLanguage::ZhCn) => "并发测试当前策略组全部节点延迟",
        (CommandId::ProfileReload, UiLanguage::ZhCn) => "重建并热重载当前激活配置",
        (CommandId::ProfileNodeSync, lang) => {
            t(lang, "同步本地配置节点", "Sync local profile nodes")
        }
        (CommandId::ProfileUpdateAll, UiLanguage::ZhCn) => "更新全部远程订阅配置",
        (CommandId::CacheFlushDns, UiLanguage::ZhCn) => "清理内核 DNS 缓存",
        (CommandId::CacheFlushFakeip, UiLanguage::ZhCn) => "清理内核 Fake-IP 缓存",
        (CommandId::GeoUpdate, UiLanguage::ZhCn) => "更新 GeoIP / GeoSite 数据库",
        (CommandId::ConnectionsCloseAll, UiLanguage::ZhCn) => "断开全部活跃代理连接",
        (CommandId::LangZh, UiLanguage::ZhCn) => "切换界面语言为简体中文",
        (CommandId::LangEn, UiLanguage::ZhCn) => "切换界面语言为 English",
        (CommandId::LangToggle, UiLanguage::ZhCn) => "在中英文界面之间即时切换",
        (CommandId::ProbeRefresh, UiLanguage::ZhCn) => "刷新出口和服务延迟",
        (CommandId::Quit, UiLanguage::ZhCn) => "退出 cordtui（后台内核保持运行）",

        (CommandId::GoRequests, UiLanguage::EnUs) => "Connections and DNS",
        (CommandId::GoTraffic, UiLanguage::EnUs) => "Usage and rankings",
        (CommandId::GoLogs, UiLanguage::EnUs) => "Live core logs",
        (CommandId::GoDns, UiLanguage::EnUs) => "DNS activity",
        (CommandId::DnsQueryModal, UiLanguage::EnUs) => "Lookup A / AAAA",
        (CommandId::ModeRule, UiLanguage::EnUs) => "Use rules",
        (CommandId::ModeGlobal, UiLanguage::EnUs) => "Global proxy",
        (CommandId::ModeDirect, UiLanguage::EnUs) => "Direct routing",
        (CommandId::TunOn, UiLanguage::EnUs) => "Enable TUN virtual interface",
        (CommandId::TunOff, UiLanguage::EnUs) => "Disable TUN virtual interface",
        (CommandId::TunToggle, UiLanguage::EnUs) => "Toggle TUN virtual interface",
        (CommandId::SysProxyOn, UiLanguage::EnUs) => "Enable system proxy (profile.d / APT / env)",
        (CommandId::SysProxyOff, UiLanguage::EnUs) => "Disable system proxy and remove proxy files",
        (CommandId::SysProxyToggle, UiLanguage::EnUs) => "Toggle system proxy state",
        (CommandId::DelayGroup, UiLanguage::EnUs) => "Test latency for all nodes in current group",
        (CommandId::ProfileReload, UiLanguage::EnUs) => "Rebuild and reload active profile",
        (CommandId::ProfileUpdateAll, UiLanguage::EnUs) => {
            "Update all remote subscription profiles"
        }
        (CommandId::CacheFlushDns, UiLanguage::EnUs) => "Flush core DNS cache",
        (CommandId::CacheFlushFakeip, UiLanguage::EnUs) => "Flush core Fake-IP cache",
        (CommandId::GeoUpdate, UiLanguage::EnUs) => "Update GeoIP and GeoSite databases",
        (CommandId::ConnectionsCloseAll, UiLanguage::EnUs) => "Close all active proxy connections",
        (CommandId::LangZh, UiLanguage::EnUs) => "Switch UI language to Simplified Chinese",
        (CommandId::LangEn, UiLanguage::EnUs) => "Switch UI language to English",
        (CommandId::LangToggle, UiLanguage::EnUs) => "Toggle UI language (Zh/En)",
        (CommandId::ProbeRefresh, UiLanguage::EnUs) => "Probe exit and services",
        (CommandId::Quit, UiLanguage::EnUs) => "Exit cordtui (keeps core running)",
    }
}

pub fn bottom_hint(tab: Tab, tools_subpage: ToolsSubpage, lang: UiLanguage) -> &'static str {
    match (tab, tools_subpage, lang) {
        (Tab::Dashboard, _, UiLanguage::ZhCn) => "m 模式  T TUN  a 导入  f 国旗  p 探测",
        (Tab::Proxies, _, UiLanguage::ZhCn) => {
            "单击切换  点延迟单测  [/] 切组  p 组菜单  v 视图  d 密度  c 卡片  H 隐超时  T 组测"
        }
        (Tab::Profiles, _, UiLanguage::ZhCn) => {
            "Enter 激活  a 导入  n 同步  e 编辑  p 预览  x 导出  K/J 排序  u 更新  v 校验  d 删除"
        }
        (Tab::Requests, _, UiLanguage::ZhCn) => {
            "h/l 连接/HTTP/DNS  Enter/i 详情  n DNS查询  / 过滤  Space 暂停  x 断开  X 全断"
        }
        (Tab::Traffic, _, UiLanguage::ZhCn) => "v 切换日/周/月  [/] 翻页周期  r 刷新快照",
        (Tab::Tools, ToolsSubpage::Menu, UiLanguage::ZhCn) => {
            "j/k 移动  Enter/单击 进入子页  1-6 切主页面"
        }
        (Tab::Tools, ToolsSubpage::Logs, UiLanguage::ZhCn) => {
            "Esc 返回工具  Space 暂停  f 级别  / 搜索  c 清空"
        }
        (Tab::Tools, ToolsSubpage::Resources, UiLanguage::ZhCn) => {
            "Esc 返回工具  h/l 规则与提供者  Enter/Space 切换  u 更新  t 检查  / 搜索  g Geo"
        }
        (Tab::Tools, ToolsSubpage::Dns, UiLanguage::ZhCn) => {
            "Esc 返回  h/l 切页签  Enter 编辑  r 重置单键  s 保存重载  y YAML  n 查询"
        }
        (
            Tab::Tools,
            ToolsSubpage::General | ToolsSubpage::Tun | ToolsSubpage::Sniffer | ToolsSubpage::Ntp,
            UiLanguage::ZhCn,
        ) => "Esc 返回  j/k 选择  Enter/Space 切换或编辑  r 重置单键  s 保存重载  y YAML",
        (Tab::Tools, ToolsSubpage::Tailscale, UiLanguage::ZhCn) => {
            "Esc 返回工具  j/k 选节点  Enter/Space 切换 Exit Node  c 清除出口  r 刷新"
        }
        (Tab::Tools, ToolsSubpage::MitmCapture, UiLanguage::ZhCn) => {
            "Esc 返回工具  Enter/Space 开关抓包  e 解密开关  j/k 滚动会话  r 刷新"
        }
        (Tab::Tools, ToolsSubpage::MitmCertificate, UiLanguage::ZhCn) => {
            "Esc 返回工具  g 生成/重生成 CA  x 导出 PEM  c 复检信任  r 刷新"
        }
        (Tab::Tools, ToolsSubpage::MitmModules, UiLanguage::ZhCn) => {
            "Esc 返回工具  j/k 选择  u 拉取选中  U 拉取全部  s 运行脚本  r 刷新"
        }
        (Tab::Tools, ToolsSubpage::MitmHostnames, UiLanguage::ZhCn) => {
            "Esc 返回工具  a 添加  e 编辑  d 删除  v 校验  Enter 应用重载"
        }
        (Tab::Tools, ToolsSubpage::MitmOptions, UiLanguage::ZhCn) => {
            "Esc 返回工具  j/k 选择  Space 切换  Enter 应用并重载"
        }
        (Tab::Tools, ToolsSubpage::About, lang) => t(
            lang,
            "Esc 返回  ↑↓ 选择  Enter 执行  u 检查  e 环境变量",
            "Esc Back  ↑↓ Select  Enter Run  u Check  e Env",
        ),
        (Tab::Tools, ToolsSubpage::Theme, UiLanguage::ZhCn) => {
            "Esc 返回  c 密度  f 刷新策略  d 仪表盘"
        }
        (Tab::Tools, ToolsSubpage::Backup, UiLanguage::ZhCn) => {
            "Esc 返回工具  h/l 切换更新间隔  e 导出备份  i 恢复备份  Enter 自定义间隔"
        }
        (Tab::Tools, _, UiLanguage::ZhCn) => "Esc 返回工具  Enter/Space 切换  f 清缓存  g 更新Geo",

        (Tab::Dashboard, _, UiLanguage::EnUs) => "1-6 Tab  m Mode  T/Space TUN  L LAN  r Refresh",
        (Tab::Proxies, _, UiLanguage::EnUs) => {
            "Click Switch  Click Delay Test  [/] Group  p Picker  v View  d Density  c Card  H HideTO"
        }
        (Tab::Profiles, _, UiLanguage::EnUs) => {
            "Enter Act  a Import  n Sync  e Edit  p Preview  x Export  K/J Move  u Upd  v Val  d Del"
        }
        (Tab::Requests, _, UiLanguage::EnUs) => {
            "h/l Conn/HTTP/DNS  Enter/i Detail  n DNS Query  / Filter  Space Pause  x Close  X All"
        }
        (Tab::Traffic, _, UiLanguage::EnUs) => "v Day/Week/Month  [/] Prev/Next Period  r Refresh",
        (Tab::Tools, ToolsSubpage::Menu, UiLanguage::EnUs) => {
            "j/k Move  Enter/Click Open Subpage  1-6 Switch Page"
        }
        (Tab::Tools, ToolsSubpage::Logs, UiLanguage::EnUs) => {
            "Esc Back  Space Pause  f Level  / Filter  c Clear"
        }
        (Tab::Tools, ToolsSubpage::Resources, UiLanguage::EnUs) => {
            "Esc Back  h/l Rules/Providers  Enter/Space Toggle  u Upd  t Check  / Filter  g Geo"
        }
        (Tab::Tools, ToolsSubpage::Dns, UiLanguage::EnUs) => {
            "Esc Back  h/l Tabs  Enter Edit  r Reset  s Save & Reload  y YAML  n Query"
        }
        (
            Tab::Tools,
            ToolsSubpage::General | ToolsSubpage::Tun | ToolsSubpage::Sniffer | ToolsSubpage::Ntp,
            UiLanguage::EnUs,
        ) => "Esc Back  j/k Move  Enter/Space Edit  r Reset Key  s Save & Reload  y YAML",
        (Tab::Tools, ToolsSubpage::Tailscale, UiLanguage::EnUs) => {
            "Esc Back  j/k Select Peer  Enter/Space Toggle Exit Node  c Clear Exit  r Refresh"
        }
        (Tab::Tools, ToolsSubpage::MitmCapture, UiLanguage::EnUs) => {
            "Esc Back  Enter/Space Capture  e Decrypt  j/k Scroll  r Refresh"
        }
        (Tab::Tools, ToolsSubpage::MitmCertificate, UiLanguage::EnUs) => {
            "Esc Back  g Generate/Regen CA  x Export PEM  c Check Trust  r Refresh"
        }
        (Tab::Tools, ToolsSubpage::MitmModules, UiLanguage::EnUs) => {
            "Esc Back  j/k Select  u Fetch  U Fetch All  s Run Script  r Refresh"
        }
        (Tab::Tools, ToolsSubpage::MitmHostnames, UiLanguage::EnUs) => {
            "Esc Back  a Add  e Edit  d Delete  v Validate  Enter Apply"
        }
        (Tab::Tools, ToolsSubpage::MitmOptions, UiLanguage::EnUs) => {
            "Esc Back  j/k Select  Space Toggle  Enter Apply & Reload"
        }
        (Tab::Tools, ToolsSubpage::Theme, UiLanguage::EnUs) => {
            "Esc Back  c Density  f Refresh rate  d Dashboard"
        }
        (Tab::Tools, ToolsSubpage::Backup, UiLanguage::EnUs) => {
            "Esc Back  h/l Interval  e Export Backup  i Restore Backup  Enter Custom"
        }
        (Tab::Tools, _, UiLanguage::EnUs) => "Esc Back  Enter/Space Toggle  f Flush  g Geo",
    }
}

/// 便捷中英文选择函数。
#[inline]
pub fn t<'a>(lang: UiLanguage, zh: &'a str, en: &'a str) -> &'a str {
    match lang {
        UiLanguage::ZhCn => zh,
        UiLanguage::EnUs => en,
    }
}
