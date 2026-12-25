//! 中英双语系统（`UiLanguage::ZhCn` / `UiLanguage::EnUs`）。
//! 所有导航项、卡片标题、按钮、状态标签、弹窗、命令面板与底栏提示均经本模块统一提供。

use cordtui_domain::{ConnectionSortField, LogLevel, ProxySortOrder, TunnelMode, UiLanguage};

use crate::action::{CommandId, SettingsSection, Tab};

/// 侧边栏标准导航名称（含图标）。
pub fn nav_label(tab: Tab, lang: UiLanguage, compact: bool) -> &'static str {
    match (tab, lang, compact) {
        (Tab::Overview, UiLanguage::ZhCn, false) => "⊞ 仪表盘",
        (Tab::Proxies, UiLanguage::ZhCn, false) => "◎ 代理",
        (Tab::Profiles, UiLanguage::ZhCn, false) => "▤ 配置",
        (Tab::Connections, UiLanguage::ZhCn, false) => "⇄ 连接",
        (Tab::Logs, UiLanguage::ZhCn, false) => "☰ 日志",
        (Tab::Settings, UiLanguage::ZhCn, false) => "⚙ 工具",

        (Tab::Overview, UiLanguage::ZhCn, true) => "⊞ 仪表",
        (Tab::Proxies, UiLanguage::ZhCn, true) => "◎ 代理",
        (Tab::Profiles, UiLanguage::ZhCn, true) => "▤ 配置",
        (Tab::Connections, UiLanguage::ZhCn, true) => "⇄ 连接",
        (Tab::Logs, UiLanguage::ZhCn, true) => "☰ 日志",
        (Tab::Settings, UiLanguage::ZhCn, true) => "⚙ 工具",

        (Tab::Overview, UiLanguage::EnUs, false) => "⊞ Dashboard",
        (Tab::Proxies, UiLanguage::EnUs, false) => "◎ Proxies",
        (Tab::Profiles, UiLanguage::EnUs, false) => "▤ Profiles",
        (Tab::Connections, UiLanguage::EnUs, false) => "⇄ Connections",
        (Tab::Logs, UiLanguage::EnUs, false) => "☰ Logs",
        (Tab::Settings, UiLanguage::EnUs, false) => "⚙ Tools",

        (Tab::Overview, UiLanguage::EnUs, true) => "⊞ Dash",
        (Tab::Proxies, UiLanguage::EnUs, true) => "◎ Proxy",
        (Tab::Profiles, UiLanguage::EnUs, true) => "▤ Prof",
        (Tab::Connections, UiLanguage::EnUs, true) => "⇄ Conn",
        (Tab::Logs, UiLanguage::EnUs, true) => "☰ Logs",
        (Tab::Settings, UiLanguage::EnUs, true) => "⚙ Tool",
    }
}

/// 主画布顶部大标题。
pub fn page_title(tab: Tab, lang: UiLanguage) -> &'static str {
    match (tab, lang) {
        (Tab::Overview, UiLanguage::ZhCn) => "仪表盘",
        (Tab::Proxies, UiLanguage::ZhCn) => "代理节点",
        (Tab::Profiles, UiLanguage::ZhCn) => "配置订阅",
        (Tab::Connections, UiLanguage::ZhCn) => "实时连接",
        (Tab::Logs, UiLanguage::ZhCn) => "运行日志",
        (Tab::Settings, UiLanguage::ZhCn) => "工具与设置",

        (Tab::Overview, UiLanguage::EnUs) => "Dashboard",
        (Tab::Proxies, UiLanguage::EnUs) => "Proxies",
        (Tab::Profiles, UiLanguage::EnUs) => "Profiles",
        (Tab::Connections, UiLanguage::EnUs) => "Connections",
        (Tab::Logs, UiLanguage::EnUs) => "Logs",
        (Tab::Settings, UiLanguage::EnUs) => "Tools & Settings",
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

pub fn settings_section_label(section: SettingsSection, lang: UiLanguage) -> &'static str {
    match (section, lang) {
        (SettingsSection::General, UiLanguage::ZhCn) => "常规设置",
        (SettingsSection::Rules, UiLanguage::ZhCn) => "规则列表",
        (SettingsSection::Providers, UiLanguage::ZhCn) => "资源管理",
        (SettingsSection::General, UiLanguage::EnUs) => "General",
        (SettingsSection::Rules, UiLanguage::EnUs) => "Rules",
        (SettingsSection::Providers, UiLanguage::EnUs) => "Providers",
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
        (CommandId::ModeRule, UiLanguage::ZhCn) => "切换出站模式为规则（Rule）",
        (CommandId::ModeGlobal, UiLanguage::ZhCn) => "切换出站模式为全局（Global）",
        (CommandId::ModeDirect, UiLanguage::ZhCn) => "切换出站模式为直连（Direct）",
        (CommandId::TunOn, UiLanguage::ZhCn) => "开启虚拟网卡（TUN）",
        (CommandId::TunOff, UiLanguage::ZhCn) => "关闭虚拟网卡（TUN）",
        (CommandId::TunToggle, UiLanguage::ZhCn) => "切换虚拟网卡（TUN）状态",
        (CommandId::DelayGroup, UiLanguage::ZhCn) => "并发测试当前策略组全部节点延迟",
        (CommandId::ProfileReload, UiLanguage::ZhCn) => "重建并热重载当前激活配置",
        (CommandId::ProfileUpdateAll, UiLanguage::ZhCn) => "更新全部远程订阅配置",
        (CommandId::CacheFlushDns, UiLanguage::ZhCn) => "清理内核 DNS 缓存",
        (CommandId::CacheFlushFakeip, UiLanguage::ZhCn) => "清理内核 Fake-IP 缓存",
        (CommandId::GeoUpdate, UiLanguage::ZhCn) => "更新 GeoIP / GeoSite 数据库",
        (CommandId::ConnectionsCloseAll, UiLanguage::ZhCn) => "断开全部活跃代理连接",
        (CommandId::LangZh, UiLanguage::ZhCn) => "切换界面语言为简体中文",
        (CommandId::LangEn, UiLanguage::ZhCn) => "切换界面语言为 English",
        (CommandId::LangToggle, UiLanguage::ZhCn) => "在中英文界面之间即时切换",
        (CommandId::ProbeRefresh, UiLanguage::ZhCn) => "立即刷新出口 IP 与 2×2 服务延迟探针",
        (CommandId::Quit, UiLanguage::ZhCn) => "退出 cordtui（后台内核保持运行）",

        (CommandId::ModeRule, UiLanguage::EnUs) => "Switch outbound mode to Rule",
        (CommandId::ModeGlobal, UiLanguage::EnUs) => "Switch outbound mode to Global",
        (CommandId::ModeDirect, UiLanguage::EnUs) => "Switch outbound mode to Direct",
        (CommandId::TunOn, UiLanguage::EnUs) => "Enable TUN virtual interface",
        (CommandId::TunOff, UiLanguage::EnUs) => "Disable TUN virtual interface",
        (CommandId::TunToggle, UiLanguage::EnUs) => "Toggle TUN virtual interface",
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
        (CommandId::ProbeRefresh, UiLanguage::EnUs) => "Refresh exit IP and 2x2 service probes",
        (CommandId::Quit, UiLanguage::EnUs) => "Exit cordtui (keeps core running)",
    }
}

pub fn bottom_hint(tab: Tab, lang: UiLanguage) -> &'static str {
    match (tab, lang) {
        (Tab::Overview, UiLanguage::ZhCn) => "1-6 切页  m 出站模式  T/Space TUN  r 刷新",
        (Tab::Proxies, UiLanguage::ZhCn) => {
            "单击节点即切换  [/] 切组  ↑↓←→ 移动  t 单测  T 组测  s 排序  / 搜索  u 取消固定"
        }
        (Tab::Profiles, UiLanguage::ZhCn) => {
            "Enter/双击 激活  a 导入  u 更新  U 全部更新  v 校验  d 删除"
        }
        (Tab::Connections, UiLanguage::ZhCn) => "s 排序  / 过滤  Space 暂停  x 断开  X 全部断开",
        (Tab::Logs, UiLanguage::ZhCn) => "Space 暂停  f 级别  / 搜索  c 清空",
        (Tab::Settings, UiLanguage::ZhCn) => "h/l 切子页  Enter/Space 切换  f 清缓存  g 更新 Geo",

        (Tab::Overview, UiLanguage::EnUs) => "1-6 Tab  m Mode  T/Space TUN  r Refresh",
        (Tab::Proxies, UiLanguage::EnUs) => {
            "Click to Switch  [/] Group  Arrows Move  t Test  T Test All  s Sort  / Filter  u Unfix"
        }
        (Tab::Profiles, UiLanguage::EnUs) => {
            "Enter Activate  a Import  u Update  U Update All  v Validate  d Delete"
        }
        (Tab::Connections, UiLanguage::EnUs) => {
            "s Sort  / Filter  Space Pause  x Close  X Close All"
        }
        (Tab::Logs, UiLanguage::EnUs) => "Space Pause  f Level  / Filter  c Clear",
        (Tab::Settings, UiLanguage::EnUs) => {
            "h/l Section  Enter/Space Toggle  f Flush Cache  g Update Geo"
        }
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
