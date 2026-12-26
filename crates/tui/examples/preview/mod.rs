#[cfg(test)]
mod tests;
mod view;

use cordtui_domain::UiLanguage;
use cordtui_tui::AppState;
use crossterm::event::{Event, KeyCode, KeyEventKind, KeyModifiers, MouseButton, MouseEventKind};
use ratatui::layout::{Position, Rect};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Skin {
    Obsidian,
    Aurora,
    Ember,
}
impl Skin {
    pub const ALL: [Self; 3] = [Self::Obsidian, Self::Aurora, Self::Ember];
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Dashboard,
    Proxies,
    Profiles,
    Requests,
    Traffic,
    Tools,
    General,
}
impl Page {
    pub const ALL: [Self; 7] = [
        Self::Dashboard,
        Self::Proxies,
        Self::Profiles,
        Self::Requests,
        Self::Traffic,
        Self::Tools,
        Self::General,
    ];
    fn tab(self) -> usize {
        (self as usize).min(Self::Tools as usize)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Action {
    Design(Skin),
    Go(Page),
    Language,
    ToggleFlag,
    Quit,
    Back,
    Help,
    Import,
    Rename,
    EditName(usize),
    Refresh(usize),
    Update,
    Source(bool),
    Type(char),
    Period,
    Inspect,
    Tool(usize),
    Move(isize),
    Group(usize),
    Fold(usize),
    Use(usize),
    Test(usize),
    Locate,
    Edit(usize),
    Reset,
    Save,
    Digit(char),
    Erase,
    Confirm,
    Ignore,
}
#[derive(Default)]
struct HitMap {
    targets: Vec<(Rect, Action)>,
    scroll: Rect,
}
impl HitMap {
    fn at(&self, p: Position) -> Option<Action> {
        self.targets
            .iter()
            .rev()
            .find(|(r, _)| r.contains(p))
            .map(|(_, a)| *a)
    }
}
#[derive(Clone, Debug)]
enum Overlay {
    Help,
    Profile {
        name: String,
        local: bool,
        rename: bool,
        error: bool,
    },
    Detail,
    Edit {
        value: String,
        error: bool,
    },
}
#[derive(Clone, Copy)]
enum Delay {
    Ms(u32),
    Timeout,
    Queued,
    Unknown,
}
struct Node {
    name: String,
    kind: String,
    exit_code: &'static str,
    delay: Delay,
}
type Label = (&'static str, &'static str);
struct Field {
    key: &'static str,
    label: Label,
    hint: Label,
    default: u16,
}
const FIELDS: [Field; 9] = [
    Field {
        key: "mixed-port",
        label: ("混合端口", "Mixed port"),
        hint: ("共用 HTTP 与 SOCKS 入口", "Share one HTTP and SOCKS port"),
        default: 7890,
    },
    Field {
        key: "port",
        label: ("HTTP 端口", "HTTP port"),
        hint: ("仅监听 HTTP 代理请求", "Listen for HTTP requests only"),
        default: 0,
    },
    Field {
        key: "socks-port",
        label: ("SOCKS 端口", "SOCKS port"),
        hint: ("单独监听 SOCKS 请求", "Use a separate SOCKS listener"),
        default: 0,
    },
    Field {
        key: "allow-lan",
        label: ("允许局域网", "Allow LAN"),
        hint: ("允许局域网设备使用代理", "Accept connections from LAN"),
        default: 0,
    },
    Field {
        key: "ipv6",
        label: ("启用 IPv6", "Enable IPv6"),
        hint: ("允许通过 IPv6 建立连接", "Allow connections over IPv6"),
        default: 1,
    },
    Field {
        key: "append-system-dns",
        label: ("追加系统 DNS", "System DNS"),
        hint: ("追加系统提供的解析器", "Include system DNS resolvers"),
        default: 0,
    },
    Field {
        key: "tcp-concurrent",
        label: ("TCP 并发", "Concurrent TCP"),
        hint: ("同时尝试多个目标地址", "Try several addresses at once"),
        default: 1,
    },
    Field {
        key: "unified-delay",
        label: ("统一延迟", "Unified delay"),
        hint: ("测速时消除握手耗时差异", "Exclude handshake overhead"),
        default: 0,
    },
    Field {
        key: "disable-keep-alive",
        label: ("禁用保活", "Disable keep-alive"),
        hint: ("关闭空闲连接保活", "Disable idle keep-alives"),
        default: 0,
    },
];
const GROUPS: [Label; 3] = [
    ("端口", "Ports"),
    ("网络", "Network"),
    ("连接", "Connections"),
];
const TOOLS: [Label; 19] = [
    ("常规", "General"),
    ("语言", "Language"),
    ("主题", "Theme"),
    ("快捷键管理", "Keybindings"),
    ("备份与恢复", "Backup & restore"),
    ("网络", "Network"),
    ("DNS", "DNS"),
    ("运行日志", "Logs"),
    ("Tailscale", "Tailscale"),
    ("资源", "Resources"),
    ("TUN", "TUN"),
    ("Sniffer", "Sniffer"),
    ("NTP", "NTP"),
    ("HTTPS 解密", "HTTPS inspection"),
    ("证书", "Certificate"),
    ("模块", "Modules"),
    ("主机名", "Hostnames"),
    ("选项", "Options"),
    ("关于", "About"),
];
const TOOL_GROUPS: [(usize, Label); 6] = [
    (0, ("设置", "Settings")),
    (5, ("核心", "Core")),
    (9, ("资源", "Resources")),
    (10, ("配置覆写", "Overrides")),
    (13, ("MITM", "MITM")),
    (18, ("信息", "Info")),
];
const HOSTS: [&str; 8] = [
    "cdn.example.com",
    "api.example.com",
    "media.example.com",
    "docs.example.com",
    "sync.example.com",
    "img.example.com",
    "status.example.com",
    "example.com",
];
struct Profile {
    name: String,
    local: bool,
    used: u16,
    quota: u16,
    updated: bool,
}
impl Profile {
    fn sample(name: &str, used: u16, quota: u16) -> Self {
        Self {
            name: name.into(),
            local: quota == 0,
            used,
            quota,
            updated: false,
        }
    }
}
pub struct Preview {
    skin: Skin,
    pub page: Page,
    pub quit: bool,
    zh: bool,
    show_flag: bool,
    data: AppState,
    nodes: Vec<Node>,
    active: usize,
    focus: [usize; 7],
    profiles: Vec<Profile>,
    current: Option<usize>,
    period: usize,
    paused: bool,
    notice: Option<Label>,
    mode: usize,
    system: bool,
    tun: bool,
    draft: [Option<u16>; 9],
    saved: [Option<u16>; 9],
    overlay: Option<Overlay>,
    collapsed: bool,
    hits: HitMap,
    hover: Option<Action>,
    stride: usize,
}
impl Preview {
    pub fn new(skin: Skin, lang: UiLanguage) -> Self {
        let mut data = crate::support::sample(lang);
        // 相同的 48 秒离线样本，末值与当前速率一致。
        data.overview.down_history = [
            2, 3, 4, 4, 5, 7, 6, 8, 11, 14, 13, 9, 7, 7, 5, 4, 3, 3, 4, 5, 8, 9, 8, 10, 12, 15, 16,
            13, 11, 9, 5, 4, 6, 8, 8, 7, 5, 4, 4, 5, 6, 8, 10, 9, 10, 13, 14, 12,
        ]
        .map(|n| n * 262144)
        .into();
        data.overview.up_history = [
            3, 4, 5, 4, 3, 5, 7, 7, 6, 5, 3, 4, 8, 15, 18, 16, 12, 9, 7, 6, 7, 6, 5, 3, 4, 4, 8,
            10, 13, 12, 9, 7, 8, 11, 15, 18, 21, 18, 16, 13, 9, 8, 7, 8, 10, 13, 14, 16,
        ]
        .map(|n| n * 8192)
        .into();
        let mut nodes: Vec<_> = data
            .proxies
            .catalog
            .nodes
            .iter()
            .zip(["HK", "JP"])
            .map(|(n, exit_code)| Node {
                exit_code,
                name: n.name.clone(),
                kind: "VLESS".into(),
                delay: n.delay_ms.map_or(Delay::Unknown, Delay::Ms),
            })
            .collect();
        for (name, exit_code, kind, delay) in [
            ("SG-01", "SG", "Trojan", Delay::Timeout),
            ("KR-01", "KR", "Hysteria2", Delay::Queued),
            ("DE-01", "DE", "VLESS", Delay::Ms(126)),
            ("NL-01", "NL", "Trojan", Delay::Ms(148)),
            ("FR-01", "FR", "VLESS", Delay::Unknown),
            ("GB-01", "GB", "Hysteria2", Delay::Ms(165)),
            ("US-01", "US", "Trojan", Delay::Ms(97)),
            ("US-02", "US", "VLESS", Delay::Ms(108)),
            ("CA-01", "CA", "Hysteria2", Delay::Ms(112)),
            ("BR-01", "BR", "Trojan", Delay::Ms(198)),
        ] {
            nodes.push(Node {
                name: name.into(),
                exit_code,
                kind: kind.into(),
                delay,
            });
        }
        let mut saved = [None; 9];
        saved[4] = Some(1);
        saved[6] = Some(1);
        let mut preview = Self {
            skin,
            page: Page::Dashboard,
            quit: false,
            zh: lang == UiLanguage::ZhCn,
            show_flag: true,
            data,
            nodes,
            active: 0,
            focus: [0, 1, 0, 0, 0, 0, 0],
            profiles: vec![
                Profile::sample("Sample", 38, 100),
                Profile::sample("Studio", 152, 200),
                Profile::sample("Travel", 9, 50),
                Profile::sample("Local", 0, 0),
            ],
            current: Some(0),
            period: 0,
            paused: false,
            notice: None,
            mode: 0,
            system: true,
            tun: false,
            draft: saved,
            saved,
            overlay: None,
            collapsed: false,
            hits: HitMap::default(),
            hover: None,
            stride: 1,
        };
        preview.activate_node(0);
        preview
    }
    fn activate_node(&mut self, index: usize) {
        self.active = index;
        // 离线模式模拟出口探测结果，不从节点名称推断真实地理位置。
        if let Some(exit) = &mut self.data.overview.exit_ip {
            exit.ip = format!("203.0.113.{}", 42 + index);
            exit.country_code = Some(self.nodes[index].exit_code.into());
            exit.city = None;
            exit.country = None;
        }
    }
    // 同负载测量使用相同流量序列、节点数、焦点和测量状态。
    pub fn baseline(&self) -> AppState {
        let mut app = self.data.clone();
        app.profiles.entries = self
            .profiles
            .iter()
            .enumerate()
            .map(|(i, profile)| cordtui_domain::ProfileEntry {
                id: format!("demo-{i}"),
                name: profile.name.clone(),
                active: Some(i) == self.current,
                source_url: (!profile.local).then(|| format!("https://example.com/{i}")),
                subscription_info: (!profile.local).then_some(
                    cordtui_domain::SubscriptionUserInfo {
                        total_bytes: u64::from(profile.quota) << 30,
                        download_bytes: u64::from(profile.used) << 30,
                        upload_bytes: 0,
                        expire_unix: None,
                    },
                ),
                updated_at_rfc3339: None,
                auto_update: None,
                auto_update_interval_minutes: None,
                has_age_key: false,
            })
            .collect();
        app.sysproxy_available = true;
        app.sysproxy.enabled = self.system;
        app.overview.service_probing = false;
        for (service, ms) in app
            .overview
            .service_probes
            .iter_mut()
            .zip([45, 82, 112, 68])
        {
            service.ok = true;
            service.delay_ms = Some(ms);
        }
        if let Some(report) = &mut app.persisted_traffic_report {
            let mib = 1 << 20;
            let volumes = [
                12, 8, 10, 14, 8, 4, 12, 23, 36, 48, 42, 32, 14, 36, 52, 76, 32, 40, 64, 94, 69,
                40, 24, 14,
            ];
            report.buckets = volumes
                .into_iter()
                .enumerate()
                .map(|(i, n)| cordtui_domain::TrafficBucket {
                    label: format!("{i:02}"),
                    proxy_bytes: n * 5 * mib,
                    direct_bytes: n * mib,
                })
                .collect();
            let unit = volumes.iter().sum::<u64>() * mib;
            report.total_bytes = unit * 6;
            report.proxy_bytes = unit * 5;
            report.direct_bytes = unit;
            report.proxy_ratio_percent = 83;
            report.download_bytes = unit * 5;
            report.upload_bytes = unit;
            let rank = |names: [&str; 3]| {
                names
                    .into_iter()
                    .zip([3, 2, 1])
                    .map(|(name, n)| cordtui_domain::TrafficRankItem {
                        name: name.to_string(),
                        total_bytes: n * unit,
                    })
                    .collect()
            };
            report.total_app_count = 3;
            report.total_domain_count = 3;
            report.total_node_count = 3;
            report.top_apps = rank(["Browser", "Editor", "Terminal"]);
            report.top_domains = rank(["example.com", "example.net", "example.org"]);
            report.top_nodes = rank(["HK-01", "JP-01", "DIRECT"]);
        }
        let proxies = &mut app.proxies;
        proxies.selected_node = self.focus[Page::Proxies as usize];
        proxies.catalog.groups.truncate(1);
        proxies.catalog.groups[0].members = self.nodes.iter().map(|n| n.name.clone()).collect();
        proxies.catalog.nodes = self
            .nodes
            .iter()
            .map(|n| {
                if matches!(n.delay, Delay::Queued) {
                    proxies.queued_proxies.insert(n.name.clone());
                }
                cordtui_domain::ProxyNode {
                    name: n.name.clone(),
                    node_type: n.kind.clone(),
                    udp: true,
                    alive: !matches!(n.delay, Delay::Timeout),
                    delay_ms: match n.delay {
                        Delay::Ms(ms) => Some(ms),
                        _ => None,
                    },
                }
            })
            .collect();
        app
    }
    pub fn empty(&mut self) {
        self.profiles.clear();
        self.current = None;
    }
    fn current_name(&self) -> &str {
        self.current.map_or(self.t(("未配置", "No profile")), |i| {
            &self.profiles[i].name
        })
    }
    fn t(&self, (zh, en): Label) -> &'static str {
        if self.zh { zh } else { en }
    }
    fn cursor(&self) -> usize {
        self.focus[self.page as usize]
    }
    fn count(&self) -> usize {
        match self.page {
            Page::Dashboard => 4,
            Page::Proxies => self.nodes.len(),
            Page::Profiles => self.profiles.len().max(1),
            Page::Tools => TOOLS.len(),
            Page::Traffic | Page::Requests => HOSTS.len(),
            Page::General => FIELDS.len(),
        }
    }
    fn group_size(&self) -> usize {
        if self.page == Page::Proxies { 4 } else { 3 }
    }
    fn needs_profile(&self) -> bool {
        self.current.is_none() && !matches!(self.page, Page::Tools | Page::General)
    }
    fn focused_action(&self) -> Action {
        if self.needs_profile() {
            return Action::Import;
        }
        match self.page {
            Page::Tools => return Action::Tool(self.cursor()),
            Page::Requests | Page::Traffic => return Action::Inspect,
            _ => {}
        }
        if self.collapsed {
            Action::Fold(self.cursor() / self.group_size())
        } else if self.page == Page::General {
            Action::Edit(self.cursor())
        } else {
            Action::Use(self.cursor())
        }
    }
    fn key(&self, code: KeyCode) -> Action {
        use Action::*;
        use KeyCode::*;
        if let Some(Overlay::Profile { rename, local, .. }) = &self.overlay {
            return match code {
                Esc => Back,
                Enter => Confirm,
                Backspace => Erase,
                Tab | BackTab | Left | Right if !rename => Source(!local),
                Char(ch) if ch.is_alphanumeric() || " -_".contains(ch) => Type(ch),
                _ => Ignore,
            };
        }
        if self.overlay.is_some() {
            return match code {
                Esc | Char('q' | '?') => Back,
                Enter => Confirm,
                Backspace => Erase,
                Char(c) if c.is_ascii_digit() => Digit(c),
                _ => Ignore,
            };
        }
        let i = self.cursor();
        let delta = if self.collapsed {
            self.group_size()
        } else {
            self.stride
        };
        match code {
            Char('a')
                if self.needs_profile()
                    || matches!(self.page, Page::Profiles | Page::Dashboard) =>
            {
                Import
            }
            Char('u') if self.page == Page::Profiles => Update,
            Char('E') if self.page == Page::Profiles => Rename,
            Char('v') if self.page == Page::Traffic => Period,
            Char(' ') if self.page == Page::Requests => Period,
            Char('a' | 'A') => Design(Skin::Obsidian),
            Char('b' | 'B') => Design(Skin::Aurora),
            Char('c' | 'C') => Design(Skin::Ember),
            Char('1') => Go(Page::Dashboard),
            Char('2') => Go(Page::Proxies),
            Char('3') => Go(Page::Profiles),
            Char('4') => Go(Page::Requests),
            Char('5') => Go(Page::Traffic),
            Char('6') => Go(Page::Tools),
            Tab => Go(Page::ALL[(self.page.tab() + 1) % 6]),
            BackTab => Go(Page::ALL[(self.page.tab() + 5) % 6]),
            Char('e' | 'E') => Language,
            Char('q') => Quit,
            Esc => Back,
            Char('?') => Help,
            Up | Char('k') => Move(-(delta as isize)),
            Down | Char('j') => Move(delta as isize),
            Left | Char('h') => Move(-1),
            Right | Char('l') => Move(1),
            Home | Char('g') => Move(-(i as isize)),
            End | Char('G') => Move(self.count() as isize),
            PageUp => Move(-(self.group_size() as isize)),
            PageDown => Move(self.group_size() as isize),
            Enter => self.focused_action(),
            Char('[' | ']') if matches!(self.page, Page::General | Page::Proxies) => {
                let g = i / self.group_size();
                Group((g + if code == Char('[') { 2 } else { 1 }) % 3)
            }
            Char(' ')
                if self.skin == Skin::Ember
                    && matches!(self.page, Page::General | Page::Proxies) =>
            {
                Fold(i / self.group_size())
            }
            Char('f') if self.page == Page::Dashboard => ToggleFlag,
            Char('m') if self.page == Page::Dashboard => Use(1),
            Char('T' | ' ') if self.page == Page::Dashboard => Use(3),
            Char('t') if self.page == Page::Proxies => Test(i),
            Char('L') if self.page == Page::Proxies => Locate,
            Char('s') if self.page == Page::General => Save,
            Char('r') if self.page == Page::General => Reset,
            _ => Ignore,
        }
    }
    pub fn event(&mut self, event: Event) -> bool {
        use MouseEventKind::*;
        let action = match event {
            Event::Resize(..) => {
                self.hover = None;
                return true;
            }
            Event::Key(k) if k.kind != KeyEventKind::Release => {
                if k.code == KeyCode::Char('c') && k.modifiers.contains(KeyModifiers::CONTROL) {
                    Action::Quit
                } else {
                    self.key(k.code)
                }
            }
            Event::Paste(text) if matches!(self.overlay, Some(Overlay::Profile { .. })) => {
                if text
                    .chars()
                    .all(|ch| ch.is_alphanumeric() || " -_".contains(ch))
                {
                    for ch in text.chars().take(18) {
                        self.reduce(Action::Type(ch));
                    }
                    return true;
                }
                return false;
            }
            Event::Mouse(m) => {
                let p = Position::new(m.column, m.row);
                let target = self.hits.at(p);
                match m.kind {
                    Moved => {
                        let next = target.filter(|a| !matches!(a, Action::Ignore | Action::Back));
                        if self.hover == next {
                            return false;
                        }
                        self.hover = next;
                        return true;
                    }
                    Down(MouseButton::Left) => target.unwrap_or(Action::Ignore),
                    ScrollUp | ScrollDown
                        if self.overlay.is_none() && self.hits.scroll.contains(p) =>
                    {
                        let n = if self.collapsed {
                            self.group_size()
                        } else {
                            self.stride
                        };
                        Action::Move(if m.kind == ScrollUp {
                            -(n as isize)
                        } else {
                            n as isize
                        })
                    }
                    _ => return false,
                }
            }
            _ => return false,
        };
        self.reduce(action)
    }
    fn port_conflict(&self, index: usize, value: Option<u16>) -> bool {
        let v = value.unwrap_or(FIELDS[index].default);
        v != 0
            && FIELDS[..3]
                .iter()
                .enumerate()
                .any(|(i, f)| i != index && self.draft[i].unwrap_or(f.default) == v)
    }
    fn reduce(&mut self, action: Action) -> bool {
        use Action::*;
        let page = self.page as usize;
        let old = self.cursor();
        if self.needs_profile()
            && matches!(
                action,
                Move(_) | Period | Test(_) | Locate | Group(_) | Fold(_) | Update | Use(_) | Rename
            )
        {
            return false;
        }
        match action {
            Ignore => return false,
            Quit => self.quit = true,
            Back => {
                if self.overlay.take().is_none() {
                    if self.page == Page::General && !self.collapsed {
                        return self.reduce(Go(Page::Tools));
                    }
                    if !self.collapsed {
                        return false;
                    }
                    self.collapsed = false;
                }
            }
            Help => self.overlay = Some(Overlay::Help),
            Period => {
                if self.page == Page::Requests {
                    self.paused = !self.paused
                } else {
                    self.period = (self.period + 1) % 3
                }
            }
            Inspect => self.overlay = Some(Overlay::Detail),
            Tool(i) => {
                self.focus[page] = i;
                match i {
                    0 => return self.reduce(Go(Page::General)),
                    1 => return self.reduce(Language),
                    2 => return self.reduce(Design(Skin::ALL[(self.skin as usize + 1) % 3])),
                    3 => return self.reduce(Help),
                    _ => self.overlay = Some(Overlay::Detail),
                }
            }
            EditName(i) | Refresh(i) => {
                self.focus[page] = i;
                return self.reduce(if matches!(action, EditName(_)) {
                    Rename
                } else {
                    Update
                });
            }
            Import | Rename => {
                let rename = action == Rename;
                let (name, local) = if rename {
                    let Some(p) = self.profiles.get(old) else {
                        return false;
                    };
                    (p.name.clone(), p.local)
                } else {
                    (String::new(), false)
                };
                self.overlay = Some(Overlay::Profile {
                    name,
                    local,
                    rename,
                    error: false,
                });
            }
            Update => {
                let Some(p) = self.profiles.get_mut(old) else {
                    return false;
                };
                p.updated = true;
                self.notice = Some(if p.local {
                    ("已重新加载样例", "Sample reloaded")
                } else {
                    ("订阅已更新", "Updated")
                });
            }
            Source(_) | Type(_) | Erase
                if matches!(self.overlay, Some(Overlay::Profile { .. })) =>
            {
                if let Some(Overlay::Profile {
                    name, local, error, ..
                }) = &mut self.overlay
                {
                    *error = false;
                    match action {
                        Source(v) => *local = v,
                        Erase => {
                            name.pop();
                        }
                        Type(ch) => {
                            let next = format!("{name}{ch}");
                            if cordtui_tui::theme::display_width(&next) <= 18 {
                                *name = next;
                            }
                        }
                        _ => {}
                    }
                }
            }
            Type(_) | Source(_) => return false,
            Confirm if matches!(self.overlay, Some(Overlay::Profile { .. })) => {
                if let Some(Overlay::Profile {
                    name,
                    local,
                    rename,
                    error,
                }) = &mut self.overlay
                {
                    let name = name.trim();
                    let default_name = format!("Demo-{:02}", self.profiles.len() + 1);
                    let name = if name.is_empty() && !*rename {
                        &default_name
                    } else {
                        name
                    };
                    if name.is_empty()
                        || self.profiles.iter().enumerate().any(|(i, p)| {
                            (!*rename || i != old) && p.name.eq_ignore_ascii_case(name)
                        })
                        || (!*rename && self.profiles.len() >= 32)
                    {
                        *error = true;
                        return true;
                    }
                    if *rename {
                        self.profiles[old].name = name.into();
                        self.notice = Some(("名称已更新", "Renamed"));
                    } else {
                        let idx = self.profiles.len();
                        self.profiles.push(if *local {
                            Profile::sample(name, 0, 0)
                        } else {
                            Profile::sample(name, 8, 100)
                        });
                        self.focus[Page::Profiles as usize] = idx;
                        self.page = Page::Profiles;
                        if self.current.is_none() {
                            self.current = Some(idx);
                            self.notice = Some(("已导入并启用", "Imported and active"));
                        } else {
                            self.notice =
                                Some(("已导入，按 Enter 启用", "Imported · Enter to use"));
                        }
                    }
                }
                self.overlay = None;
            }
            Design(s) => {
                if self.skin == s {
                    return false;
                }
                self.skin = s;
                self.collapsed = false;
            }
            Go(p) => {
                if p == self.page {
                    return false;
                }
                self.notice = None;
                self.page = p;
                self.collapsed = false;
            }
            Language => self.zh = !self.zh,
            ToggleFlag => self.show_flag = !self.show_flag,
            Move(d) => {
                let next = old.saturating_add_signed(d).min(self.count() - 1);
                if old == next {
                    return false;
                }
                self.notice = None;
                self.focus[page] = next;
                self.collapsed = false;
            }
            Fold(g) => {
                let same = old / self.group_size() == g;
                self.collapsed = !same || !self.collapsed;
                if !same {
                    self.focus[page] = g * self.group_size();
                }
            }
            Group(g) => {
                let same = old / self.group_size() == g;
                self.collapsed = false;
                if !same {
                    self.focus[page] = g * self.group_size();
                }
            }
            Use(i) => {
                self.collapsed = false;
                self.focus[page] = i;
                if self.page == Page::Profiles {
                    self.current = Some(i);
                    self.notice = Some(("已切换配置", "Profile activated"));
                } else if matches!(self.page, Page::Requests | Page::Traffic) {
                    self.overlay = Some(Overlay::Detail);
                } else if self.page == Page::Proxies {
                    self.activate_node(i);
                } else {
                    match i {
                        0 => self.page = Page::Proxies,
                        1 => self.mode = (self.mode + 1) % 3,
                        2 => self.system = !self.system,
                        _ => self.tun = !self.tun,
                    }
                }
            }
            Locate => {
                self.focus[page] = self.active;
                self.collapsed = false;
            }
            Test(i) => {
                self.focus[page] = i;
                self.collapsed = false;
                self.nodes[i].delay = Delay::Ms(match self.nodes[i].delay {
                    Delay::Ms(n) => n % 200 + 1,
                    _ => 54,
                });
            }
            Reset => {
                if old < 3 && self.port_conflict(old, None) {
                    self.overlay = Some(Overlay::Edit {
                        value: String::new(),
                        error: true,
                    });
                } else {
                    self.draft[old] = None;
                }
                self.collapsed = false;
            }
            Save => self.saved = self.draft,
            Edit(i) => {
                self.collapsed = false;
                self.focus[page] = i;
                if i < 3 {
                    self.overlay = Some(Overlay::Edit {
                        value: self.draft[i].map(|v| v.to_string()).unwrap_or_default(),
                        error: false,
                    });
                } else {
                    self.draft[i] = Some(1 - self.draft[i].unwrap_or(FIELDS[i].default));
                }
            }
            Digit(_) | Erase => {
                let Some(Overlay::Edit { value, error }) = &mut self.overlay else {
                    return false;
                };
                *error = false;
                if let Digit(c) = action {
                    if value.len() < 5 {
                        value.push(c)
                    }
                } else {
                    value.pop();
                }
            }
            Confirm => {
                if let Some(Overlay::Edit { value, .. }) = &self.overlay {
                    let port = value.parse::<u16>().ok();
                    if (!value.is_empty() && port.is_none()) || self.port_conflict(old, port) {
                        self.overlay = Some(Overlay::Edit {
                            value: value.clone(),
                            error: true,
                        });
                        return true;
                    }
                    self.draft[old] = port;
                }
                self.overlay = None;
            }
        }
        self.hover = None;
        true
    }
}
