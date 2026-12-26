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
    General,
}
impl Page {
    pub const ALL: [Self; 3] = [Self::Dashboard, Self::Proxies, Self::General];
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Action {
    Design(Skin),
    Go(Page),
    Language,
    Quit,
    Back,
    Help,
    Move(isize),
    Group(usize),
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
    Edit { value: String, error: bool },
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
pub struct Preview {
    skin: Skin,
    pub page: Page,
    pub quit: bool,
    zh: bool,
    data: AppState,
    nodes: Vec<Node>,
    active: usize,
    focus: [usize; 3],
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
            .take(2)
            .map(|n| Node {
                name: n.name.clone(),
                kind: "VLESS".into(),
                delay: n.delay_ms.map_or(Delay::Unknown, Delay::Ms),
            })
            .collect();
        for (name, kind, delay) in [
            ("SG-01", "Trojan", Delay::Timeout),
            ("KR-01", "Hysteria2", Delay::Queued),
            ("DE-01", "VLESS", Delay::Ms(126)),
            ("NL-01", "Trojan", Delay::Ms(148)),
            ("FR-01", "VLESS", Delay::Unknown),
            ("GB-01", "Hysteria2", Delay::Ms(165)),
            ("US-01", "Trojan", Delay::Ms(97)),
            ("US-02", "VLESS", Delay::Ms(108)),
            ("CA-01", "Hysteria2", Delay::Ms(112)),
            ("BR-01", "Trojan", Delay::Ms(198)),
        ] {
            nodes.push(Node {
                name: name.into(),
                kind: kind.into(),
                delay,
            });
        }
        let mut saved = [None; 9];
        saved[4] = Some(1);
        saved[6] = Some(1);
        Self {
            skin,
            page: Page::Dashboard,
            quit: false,
            zh: lang == UiLanguage::ZhCn,
            data,
            nodes,
            active: 0,
            focus: [0, 1, 0],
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
        }
    }
    // 同负载测量使用相同流量序列、节点数、焦点和测量状态。
    pub fn baseline(&self) -> AppState {
        let mut app = self.data.clone();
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
            Page::General => FIELDS.len(),
        }
    }
    fn group_size(&self) -> usize {
        if self.page == Page::Proxies { 4 } else { 3 }
    }
    fn focused_action(&self) -> Action {
        if self.collapsed {
            Action::Group(self.cursor() / self.group_size())
        } else if self.page == Page::General {
            Action::Edit(self.cursor())
        } else {
            Action::Use(self.cursor())
        }
    }
    fn key(&self, code: KeyCode) -> Action {
        use Action::*;
        use KeyCode::*;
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
            Char('a' | 'A') => Design(Skin::Obsidian),
            Char('b' | 'B') => Design(Skin::Aurora),
            Char('c' | 'C') => Design(Skin::Ember),
            Char('1') => Go(Page::Dashboard),
            Char('2') => Go(Page::Proxies),
            Char('6') => Go(Page::General),
            Tab => Go(Page::ALL[(self.page as usize + 1) % 3]),
            BackTab => Go(Page::ALL[(self.page as usize + 2) % 3]),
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
            Char('[' | ']') if self.page != Page::Dashboard => {
                let g = i / self.group_size();
                Group((g + if code == Char('[') { 2 } else { 1 }) % 3)
            }
            Char(' ') if self.skin == Skin::Ember && self.page != Page::Dashboard => {
                Group(i / self.group_size())
            }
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
        match action {
            Ignore => return false,
            Quit => self.quit = true,
            Back => {
                if self.overlay.take().is_none() {
                    if !self.collapsed {
                        return false;
                    }
                    self.collapsed = false;
                }
            }
            Help => self.overlay = Some(Overlay::Help),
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
                self.page = p;
                self.collapsed = false;
            }
            Language => self.zh = !self.zh,
            Move(d) => {
                let next = old.saturating_add_signed(d).min(self.count() - 1);
                if old == next {
                    return false;
                }
                self.focus[page] = next;
                self.collapsed = false;
            }
            Group(g) => {
                let same = old / self.group_size() == g;
                self.collapsed = self.skin == Skin::Ember && same && !self.collapsed;
                if !same {
                    self.focus[page] = g * self.group_size();
                }
            }
            Use(i) => {
                self.focus[page] = i;
                if self.page == Page::Proxies {
                    self.active = i;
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
