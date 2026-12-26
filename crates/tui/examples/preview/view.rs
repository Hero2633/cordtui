mod pages;
use super::*;
use cordtui_tui::theme::truncate_display;
use ratatui::style::Stylize;
use ratatui::{
    Frame,
    buffer::Buffer,
    style::{Color, Style},
    text::Line,
    widgets::{Block, Widget},
};

#[derive(Clone, Copy)]
struct Palette {
    bg: Color,
    panel: Color,
    accent: Color,
    selected: Color,
    hover: Color,
}
const fn rgb(n: u32) -> Color {
    Color::Rgb((n >> 16) as u8, (n >> 8) as u8, n as u8)
}
const INK: Color = rgb(0xf4f5fb);
const DIM: Color = rgb(0xafb6c6);
const DOWN: Color = rgb(0x75bfff);
const UP: Color = rgb(0x65e1d3);
const GOOD: Color = rgb(0x88e2af);
const WARN: Color = rgb(0xffcc79);
const BAD: Color = rgb(0xff958b);
impl Skin {
    fn palette(self) -> Palette {
        let [bg, panel, accent, selected, hover] = match self {
            Self::Obsidian => [0x101114, 0x1c1d24, 0xb4adff, 0x32304e, 0x27273b],
            Self::Aurora => [0x0b1621, 0x132839, 0x67e3d2, 0x144047, 0x193447],
            Self::Ember => [0x171412, 0x272220, 0xffaf63, 0x493122, 0x372b24],
        }
        .map(rgb);
        Palette {
            bg,
            panel,
            accent,
            selected,
            hover,
        }
    }
}
struct Canvas<'a> {
    buf: &'a mut Buffer,
    hits: HitMap,
    p: Palette,
    hover: Option<Action>,
}
fn row(r: Rect, y: u16, h: u16) -> Rect {
    Rect::new(r.x, r.y + y, r.width, h).intersection(r)
}
fn inset(r: Rect, n: u16) -> Rect {
    Rect::new(r.x + n, r.y, r.width.saturating_sub(2 * n), r.height)
}
fn col(r: Rect, x: u16, w: u16) -> Rect {
    Rect::new(r.x + x, r.y, w, r.height).intersection(r)
}
fn split(r: Rect, w: u16, gap: u16) -> (Rect, Rect) {
    (col(r, 0, w), col(r, w + gap, r.width))
}
impl Canvas<'_> {
    fn fill(&mut self, r: Rect, c: Color) {
        Block::default()
            .style(Style::new().bg(c))
            .render(r, self.buf);
    }
    fn label(&mut self, r: Rect, y: u16, s: &str, c: Color) {
        let area = row(r, y, 1);
        if area.is_empty() {
            return;
        }
        let mut style = Style::new().fg(c);
        if c == INK || c == self.p.accent {
            style = style.bold()
        }
        Line::from(ratatui::text::Span::styled(
            truncate_display(s, area.width.into()),
            style,
        ))
        .render(area, self.buf);
    }
    fn right(&mut self, r: Rect, y: u16, s: &str, c: Color) {
        Line::from(ratatui::text::Span::styled(s, Style::new().fg(c)))
            .right_aligned()
            .render(row(r, y, 1), self.buf);
    }
    fn hit(&mut self, r: Rect, a: Action) {
        self.hits.targets.push((r, a));
        if self.hover == Some(a) {
            self.fill(r, self.p.hover);
        }
    }
    fn selectable(&mut self, r: Rect, a: Action, focus: bool, y: u16) {
        self.hit(r, a);
        if focus {
            self.fill(r, self.p.selected);
            self.label(r, y, "▸", self.p.accent);
        }
    }
    fn link(&mut self, r: Rect, a: Action, s: &str, active: bool) {
        self.hit(r, a);
        if active {
            self.fill(r, self.p.selected);
        }
        let text = if active && !s.starts_with('+') {
            format!("• {s}")
        } else {
            s.into()
        };
        Line::styled(
            text,
            Style::new()
                .fg(if active { self.p.accent } else { INK })
                .bold(),
        )
        .centered()
        .render(r, self.buf);
    }
}
impl Preview {
    pub fn draw(&mut self, f: &mut Frame) {
        let screen = f.area();
        let p = self.skin.palette();
        let mut c = Canvas {
            buf: f.buffer_mut(),
            p,
            hits: HitMap::default(),
            hover: self.hover,
        };
        c.fill(screen, p.bg);
        if screen.width < 60 || screen.height < 20 {
            c.label(
                screen,
                0,
                self.t(("请放大至 60×20  ·  q 退出", "Resize to 60×20  ·  q quit")),
                INK,
            );
            self.hits = c.hits;
            return;
        }
        let r = inset(screen, (screen.width.saturating_sub(160)) / 2);
        let r = row(r, 0, r.height.min(47));
        let side = self.skin == Skin::Obsidian && r.width >= 100;
        let roomy = r.height >= 30;
        let pad = if roomy && r.width >= 80 { 3 } else { 1 };
        let nav = if side {
            let rail = col(r, 0, 19);
            c.fill(rail, p.panel);
            c.label(inset(rail, 3), 1, "◈ cordtui", p.accent);
            if rail.height >= 23 {
                c.label(
                    inset(rail, 2),
                    rail.height - 6,
                    self.t(("当前配置", "Profile")),
                    DIM,
                );
                c.label(
                    inset(rail, 2),
                    rail.height - 4,
                    &truncate_display(self.current_name(), 15),
                    p.accent,
                );
                c.link(
                    row(inset(rail, 1), rail.height - 2, 1),
                    Action::Go(Page::Profiles),
                    self.t(("管理订阅 ›", "Profiles ›")),
                    false,
                );
            }
            inset(rail, 1)
        } else {
            inset(r, pad)
        };
        let top = if side {
            inset(col(r, 19, r.width), pad)
        } else {
            nav
        };
        let y = u16::from(roomy);
        if !side {
            c.label(
                top,
                y,
                if self.skin == Skin::Aurora {
                    "≋ cordtui"
                } else {
                    "◆ cordtui"
                },
                p.accent,
            );
        }
        let switch = col(top, top.width - 32, 32);
        for (i, s) in Skin::ALL.into_iter().enumerate() {
            c.link(
                col(row(switch, y, 1), i as u16 * 5, 5),
                Action::Design(s),
                ["A", "B", "C"][i],
                self.skin == s,
            );
        }
        c.right(switch, y, &format!("{:?}  ", self.skin), DIM);
        let inline = !side && top.width >= 114;
        if !inline {
            c.label(
                col(top, if side { 0 } else { 13 }, 18),
                y,
                if top.width < 64 {
                    self.t(("离线", "Offline"))
                } else {
                    self.t(("离线预览", "Offline preview"))
                },
                DIM,
            );
        }
        let short = !side && (top.width < 84 || inline && top.width < 124);
        let names = if short {
            [
                ("1 仪表盘", "1 Home"),
                ("2 代理", "2 Nodes"),
                ("3 配置", "3 Files"),
                ("4 请求", "4 Flows"),
                ("5 流量", "5 Stats"),
                ("6 工具", "6 Tools"),
            ]
        } else {
            [
                ("1 仪表盘", "1 Dashboard"),
                ("2 代理节点", "2 Proxies"),
                ("3 配置管理", "3 Profiles"),
                ("4 请求分析", "4 Requests"),
                ("5 流量统计", "5 Traffic"),
                ("6 工具", "6 Tools"),
            ]
        };
        let bar = if inline {
            col(nav, 11, nav.width - 44)
        } else {
            nav
        };
        for (i, name) in names.into_iter().enumerate() {
            let x = i as u16;
            let area = if side {
                row(nav, 4 + x * 2, 1)
            } else {
                let l = bar.width * x / 6;
                let right = bar.width * (x + 1) / 6;
                col(row(bar, if inline { y } else { y + 2 }, 1), l, right - l)
            };
            let active = self.page.tab() == i;
            let title = self.t(name);
            if side {
                c.hit(area, Action::Go(Page::ALL[i]));
                if active {
                    c.fill(area, p.selected);
                    c.label(area, 0, "▸", p.accent);
                }
                c.label(
                    col(area, 2, 15),
                    0,
                    title,
                    if active { p.accent } else { DIM },
                );
            } else {
                c.link(area, Action::Go(Page::ALL[i]), title, active);
            }
        }
        let foot = row(top, top.height - 1 - u16::from(roomy), 1);
        if inline {
            c.label(
                col(foot, top.width / 2 - 6, 17),
                0,
                self.t(("离线预览", "Offline preview")),
                DIM,
            );
        }
        let tools = col(foot, foot.width - 20, 20);
        for (x, a, s) in [
            (0, Action::Language, self.t(("e EN", "e 中文"))),
            (8, Action::Help, "?"),
            (13, Action::Quit, self.t(("q 退出", "q Quit"))),
        ] {
            c.link(col(tools, x, if x == 8 { 4 } else { 7 }), a, s, false);
        }
        let empty = self.needs_profile();
        let hints = if empty {
            [
                (Action::Import, self.t(("a 导入订阅", "a Import"))),
                (Action::Go(Page::Profiles), self.t(("3 配置", "3 Profiles"))),
                (Action::Help, "?"),
            ]
        } else if self.collapsed {
            [
                (self.focused_action(), self.t(("Enter 展开", "Enter Open"))),
                (Action::Back, "Esc"),
                (Action::Help, "?"),
            ]
        } else {
            match self.page {
                Page::Dashboard => [
                    (Action::Use(1), self.t(("m 模式", "m Mode"))),
                    (Action::Use(3), "T TUN"),
                    (Action::Import, self.t(("a 导入订阅", "a Import"))),
                ],
                Page::Proxies => [
                    (
                        Action::Use(self.cursor()),
                        self.t(("Enter 切换", "Enter Use")),
                    ),
                    (Action::Test(self.cursor()), self.t(("t 测速", "t Test"))),
                    (Action::Locate, self.t(("L 定位", "L Locate"))),
                ],
                Page::Profiles => [
                    (
                        Action::Use(self.cursor()),
                        self.t(("Enter 启用", "Enter Use")),
                    ),
                    (Action::Rename, self.t(("E 编辑", "E Edit"))),
                    (Action::Update, self.t(("u 更新", "u Update"))),
                ],
                Page::Tools => [
                    (self.focused_action(), self.t(("Enter 打开", "Enter Open"))),
                    (Action::Move(-20), "Home"),
                    (Action::Move(20), "End"),
                ],
                Page::Traffic | Page::Requests => [
                    (Action::Inspect, self.t(("Enter 详情", "Enter Info"))),
                    (
                        Action::Period,
                        if self.page == Page::Traffic {
                            self.t(("v 周期", "v Period"))
                        } else if self.paused {
                            self.t(("空格 继续", "Space Run"))
                        } else {
                            self.t(("空格 暂停", "Space Hold"))
                        },
                    ),
                    (Action::Move(-10), "Home"),
                ],
                Page::General => [
                    (
                        Action::Edit(self.cursor()),
                        self.t(("Enter 编辑", "Enter Edit")),
                    ),
                    (Action::Reset, self.t(("r 继承", "r Reset"))),
                    (Action::Save, self.t(("s 应用", "s Apply"))),
                ],
            }
        };
        for (i, (a, s)) in hints.into_iter().enumerate() {
            let button = col(foot, i as u16 * 12, 11);
            c.hit(button, a);
            c.label(button, 0, s, DIM);
        }
        let start = if side || inline { y + 2 } else { y + 4 };
        let body = row(top, start, top.height - start - if roomy { 3 } else { 2 });
        c.hits.scroll = body;
        self.stride = 1;
        if empty {
            self.welcome(&mut c, body);
        } else {
            match self.page {
                Page::Dashboard => {
                    let header = row(body, 0, 1);
                    c.hit(col(header, 0, body.width - 20), Action::Go(Page::Profiles));
                    c.label(
                        header,
                        0,
                        &format!(
                            "{}  {}  ›",
                            self.t(("当前配置", "Profile")),
                            self.current_name()
                        ),
                        p.accent,
                    );
                    c.link(
                        col(header, body.width - 18, 18),
                        Action::Import,
                        self.t(("+ 导入订阅  a", "+ Import  a")),
                        false,
                    );
                    if body.width >= 72 {
                        if let Some(profile) = self.current.map(|i| &self.profiles[i]) {
                            let usage = if profile.local {
                                "YAML".to_string()
                            } else {
                                format!("{} / {} GiB", profile.used, profile.quota)
                            };
                            c.label(col(header, 34, 18), 0, &usage, DIM);
                        }
                    }
                    let margin = if body.height >= 18 { 2 } else { 1 };
                    self.dashboard(&mut c, row(body, margin, body.height));
                }
                Page::Profiles => self.profiles_view(&mut c, body),
                Page::Requests | Page::Traffic => self.activity(&mut c, body),
                Page::Tools => self.tools(&mut c, body),
                Page::Proxies => self.stride = self.proxies(&mut c, body),
                Page::General => self.general(&mut c, body),
            }
        }
        if let Some(overlay) = &self.overlay {
            self.modal(&mut c, screen, overlay);
        }
        self.hits = c.hits;
    }
    fn modal(&self, c: &mut Canvas, r: Rect, overlay: &Overlay) {
        let b = Rect::new(r.x + (r.width - 56) / 2, r.y + (r.height - 14) / 2, 56, 14);
        c.hit(r, Action::Back);
        // 保留背景上下文，同时降低弹窗外正文亮度。
        c.buf.set_style(r, Style::new().fg(rgb(0x747987)));
        ratatui::widgets::Clear.render(b, c.buf);
        c.fill(b, c.p.hover);
        c.hit(b, Action::Ignore);
        let b = inset(b, 3);
        match overlay {
            Overlay::Detail => self.detail(c, b),
            Overlay::Profile {
                name,
                local,
                rename,
                error,
            } => self.profile_modal(c, b, name, (*local, *rename, *error)),
            Overlay::Help => {
                c.label(
                    b,
                    1,
                    self.t((
                        "离线预览   /   仅修改样例",
                        "Offline preview   /   Sample data only",
                    )),
                    c.p.accent,
                );
                for (n, line) in [
                    (
                        "A B C      设计方案     e  语言",
                        "A B C      Design        e  Language",
                    ),
                    (
                        "1–6        跳转页面     Tab  下一页",
                        "1–6        Go to page    Tab  Next page",
                    ),
                    (
                        "↑ ↓ ← →    移动焦点     Enter  执行",
                        "↑ ↓ ← →    Focus         Enter  Activate",
                    ),
                    (
                        "[ ]        切换分组     空格  Ember 折叠",
                        "[ ]        Groups        Space  Fold in Ember",
                    ),
                    (
                        "单击切换节点，点击延迟模拟测速",
                        "Click a node to use it or latency to test",
                    ),
                    (
                        "3 配置 → a 导入订阅    6 工具 → 常规",
                        "3 Profiles → a Import    6 Tools → General",
                    ),
                    (
                        "f          仪表盘切换国旗与地区码",
                        "f          Dashboard flag / region code",
                    ),
                ]
                .into_iter()
                .enumerate()
                {
                    c.label(b, n as u16 + 3, self.t(line), INK);
                }
            }
            Overlay::Edit { value, error } => {
                let field = &FIELDS[self.cursor()];
                c.label(b, 1, self.t(field.label), INK);
                c.right(b, 1, field.key, DIM);
                c.label(
                    b,
                    3,
                    self.t((
                        "0 关闭，留空继承，范围 0–65535",
                        "0 disables, blank inherits. Range 0–65535",
                    )),
                    DIM,
                );
                c.fill(row(b, 5, 1), c.p.bg);
                c.label(b, 5, &format!(" {value}▏"), c.p.accent);
                if *error {
                    c.label(
                        b,
                        7,
                        self.t((
                            "端口冲突或超出范围，请修改",
                            "Conflict or out of range. Choose another port",
                        )),
                        BAD,
                    );
                }
                c.link(
                    col(row(b, 9, 1), 0, 17),
                    Action::Erase,
                    self.t(("退格", "Backspace")),
                    false,
                );
            }
        }
        c.link(
            col(row(b, 11, 1), 0, 17),
            Action::Back,
            self.t(("Esc 返回", "Esc Back")),
            false,
        );
        c.link(
            col(row(b, 11, 1), 30, 20),
            Action::Confirm,
            match overlay {
                Overlay::Profile { rename: false, .. } => self.t(("Enter 导入", "Enter Import")),
                Overlay::Profile { rename: true, .. } => self.t(("Enter 保存", "Enter Save")),
                _ => self.t(("Enter 确认", "Enter OK")),
            },
            true,
        );
    }
}

impl Preview {
    fn dashboard(&self, c: &mut Canvas, r: Rect) {
        let wide = r.width >= 90 && r.height >= 23;
        let h = r.height;
        let aurora = self.skin == Skin::Aurora;
        let ember = self.skin == Skin::Ember;
        let ip = self.data.overview.exit_ip.as_ref();
        let addr = ip.map_or("—", |v| v.ip.as_str());
        let org = ip.and_then(|v| v.org.as_deref()).unwrap_or("—");
        let compact_split = self.skin == Skin::Obsidian && !wide && r.width >= 74 && h >= 16;
        let (hero, controls, chart, probes) = if compact_split {
            let (l, r) = split(r, r.width - 28, 2);
            (
                row(l, 0, 6),
                row(r, 0, 8),
                row(l, 6, h - 6),
                row(r, 9, h - 9),
            )
        } else if wide {
            match self.skin {
                Skin::Obsidian => {
                    let (l, r) = split(r, r.width * 2 / 3, 3);
                    (
                        row(l, 0, 10),
                        row(r, 0, 13),
                        row(l, 12, h - 12),
                        row(r, 15, h - 15),
                    )
                }
                Skin::Aurora => {
                    let (l, r2) = split(row(r, h - 9, 9), r.width / 2, 3);
                    (row(r, 0, 4), l, row(r, 5, h - 16), r2)
                }
                Skin::Ember => {
                    let (l, r2) = split(row(r, 10, h - 10), r.width * 3 / 5, 3);
                    (row(r, 0, 9), row(l, 0, 8), r2, row(l, 8, h - 18))
                }
            }
        } else {
            let (left, right) = split(row(r, h - 6, 6), r.width / 2, 2);
            if aurora {
                (row(r, 0, 3), left, row(r, 3, h - 10), right)
            } else if ember {
                (row(r, 0, 4), right, row(r, 4, h - 11), left)
            } else {
                (row(r, 0, 4), left, row(r, 4, h - 11), right)
            }
        };
        let accent = c.p.accent;
        let running = self.t(("● 运行中", "● Online"));
        let node = &self.nodes[self.active].name;
        c.fill(hero, if ember { rgb(0x39271f) } else { c.p.panel });
        c.hit(hero, Action::Use(0));
        let b = inset(hero, if wide { 3 } else { 1 });
        let marker = if self.cursor() == 0 { "▸" } else { " " };
        let y = if wide && !aurora {
            3
        } else {
            u16::from(hero.height > 3)
        };
        let prefix = format!("{marker} {addr}   /   ");
        c.label(b, y, &prefix, INK);
        let region = col(
            row(b, y, 1),
            cordtui_tui::theme::display_width(&prefix) as u16,
            2,
        );
        c.hit(region, Action::ToggleFlag);
        let flag = ip.and_then(|exit| exit.flag_emoji());
        let label = match (
            flag.as_deref(),
            ip.and_then(|exit| exit.country_code.as_deref()),
        ) {
            (Some(flag), _) if self.show_flag => flag,
            (Some(_), Some(code)) => code,
            _ => "—",
        };
        c.label(region, 0, label, INK);
        if wide && !aurora {
            c.label(b, 1, self.t(("当前出口", "Current exit")), accent);
            c.right(b, 1, running, GOOD);
            c.label(b, 5, &format!("  {org}   ·   AS64512"), DIM);
            c.label(
                b,
                hero.height - 2,
                &format!("  PROXY   →   {node}   ›"),
                accent,
            );
            if ember {
                let horizon = col(b, b.width / 2 - 13, 20);
                for (y, (text, color)) in [
                    ("        ▂▄▆▆▄▂", 0xffc582),
                    ("      ▄████████▄", 0xf6a35e),
                    ("     ▄██████████▄", 0xd77b50),
                    ("  ─────────────────", 0xe79567),
                    ("      ──────────", 0xae654a),
                    ("         ─────", 0x915342),
                ]
                .into_iter()
                .enumerate()
                {
                    c.label(horizon, y as u16 + 1, text, rgb(color));
                }
                let meta = col(b, b.width - 36, 36);
                c.label(meta, 3, "01:24:36", INK);
                c.label(meta, 5, self.t(("运行时长", "Uptime")), DIM);
                c.right(meta, 3, &self.value(0, self.saved[0]), INK);
                c.right(meta, 5, self.t(("混合端口", "Mixed port")), DIM);
            } else {
                let (delay, color) = self.latency(self.active);
                c.right(b, hero.height - 2, &delay, color);
                c.right(b, 3, "01:24:36", DIM);
                c.right(b, 5, &format!(":{}", self.value(0, self.saved[0])), DIM);
            }
        } else {
            c.right(b, y, running, GOOD);
            c.label(b, y + 1, &format!("  {org}   ·   AS64512"), DIM);
            if compact_split {
                c.label(b, 4, &format!("  PROXY  →  {node}  ›"), accent);
                let (delay, color) = self.latency(self.active);
                c.right(b, 4, &delay, color);
            } else {
                c.right(b, y + 1, &format!("PROXY → {node} ›"), accent);
            }
            if wide {
                c.label(
                    col(b, 40, 36),
                    1,
                    &format!("01:24:36   ·   :{}", self.value(0, self.saved[0])),
                    DIM,
                );
            }
        }
        let mode = self.t([("规则", "Rule"), ("全局", "Global"), ("直连", "Direct")][self.mode]);
        let on = |v| {
            if v {
                self.t(("开启", "On"))
            } else {
                self.t(("关闭", "Off"))
            }
        };
        let settings = [
            (self.t(("代理模式", "Mode")), mode),
            (self.t(("系统代理", "System proxy")), on(self.system)),
            ("TUN", on(self.tun)),
        ];
        if !ember {
            c.fill(controls, c.p.panel);
        }
        let b = inset(controls, if wide { 2 } else { 1 });
        let offset = u16::from((wide && !ember) || compact_split);
        c.label(b, offset, self.t(("快速控制", "Controls")), accent);
        let step = if b.height >= 12 {
            3
        } else if wide || compact_split {
            2
        } else {
            1
        };
        for (i, (k, v)) in settings.into_iter().enumerate() {
            let line = row(
                b,
                offset + step * (i as u16 + 1) + u16::from(!wide && !compact_split),
                1,
            );
            c.selectable(line, Action::Use(i + 1), self.cursor() == i + 1, 0);
            c.label(inset(line, 2), 0, k, INK);
            c.right(
                line,
                0,
                &format!("{v} ›"),
                if i == 0 {
                    accent
                } else if (i == 1 && self.system) || (i == 2 && self.tun) {
                    GOOD
                } else {
                    DIM
                },
            );
        }
        if (wide || compact_split) && !ember {
            c.fill(probes, c.p.panel);
        }
        let b = inset(probes, if wide { 2 } else { 1 });
        let y = if b.height >= 8 { 1 } else { 0 };
        c.label(b, y, self.t(("服务延迟", "Service latency")), accent);
        let grid = b.width >= 40;
        for (i, (name, ms)) in [
            ("Google", 42),
            ("GitHub", 68),
            ("YouTube", 55),
            ("OpenAI", 95),
        ]
        .into_iter()
        .enumerate()
        {
            let i = i as u16;
            let (cell, dy) = if grid {
                (
                    col(b, i % 2 * (b.width / 2 + 1), b.width / 2 - 2),
                    i / 2 * 2,
                )
            } else {
                (b, i * if b.height >= 11 { 2 } else { 1 })
            };
            let y = y + if b.height >= 6 { 2 } else { 1 } + dy;
            c.label(cell, y, name, INK);
            c.right(cell, y, &format!("{ms:>3} ms"), GOOD);
        }
        self.chart(c, chart, wide);
    }
    fn chart(&self, c: &mut Canvas, r: Rect, wide: bool) {
        if wide {
            c.fill(r, c.p.panel);
        }
        let r = if !wide && r.height > 4 {
            row(r, 1, r.height - 1)
        } else {
            r
        };
        let b = inset(r, if wide { 3 } else { 1 });
        let a = &self.data.overview;
        let stacked = wide && self.skin != Skin::Aurora
            || self.skin == Skin::Obsidian && r.width < 72 && r.height >= 8;
        let aurora = self.skin == Skin::Aurora;
        if wide {
            c.label(b, 1, self.t(("流量趋势", "Throughput")), c.p.accent);
            c.right(
                b,
                1,
                self.t(("48 秒  ·  独立刻度", "48 s  ·  Auto scale")),
                DIM,
            );
        }
        for (i, (name, rate, color, values, peak)) in [
            (
                self.t(("↓ 下载", "↓ Down")),
                format!(
                    "{:.2} MiB/s",
                    a.current_traffic.down_bytes_per_sec as f64 / 1048576.
                ),
                DOWN,
                &a.down_history,
                a.peak_down,
            ),
            (
                self.t(("↑ 上传", "↑ Up")),
                format!("{} KiB/s", a.current_traffic.up_bytes_per_sec / 1024),
                UP,
                &a.up_history,
                a.peak_up,
            ),
        ]
        .into_iter()
        .enumerate()
        {
            let i = i as u16;
            let cell = if stacked {
                let base = if wide { 3 } else { 0 };
                let h = (b.height - base) / 2;
                row(b, base + i * h, h)
            } else {
                col(b, i * (b.width / 2 + 1), b.width / 2 - 1)
            };
            let y = if wide && !stacked { 3 } else { 0 };
            c.label(cell, y, name, color);
            c.right(cell, y, &rate, INK);
            // 矮窗口优先保留曲线的纵向分辨率。
            let padding = u16::from(wide && cell.height >= y + 6);
            let graph = row(
                cell,
                y + 1 + padding,
                cell.height.saturating_sub(y + 1 + 2 * padding),
            );
            if graph.is_empty() {
                continue;
            }
            // 两条曲线分别按各自峰值归一化，避免小流量被大流量淹没。
            if self.skin == Skin::Ember {
                let samples: Vec<u64> = (0..graph.width as usize)
                    .map(|x| values[x * (values.len() - 1) / (graph.width as usize - 1)])
                    .collect();
                ratatui::widgets::Sparkline::default()
                    .data(&samples)
                    .max(peak)
                    .style(Style::new().fg(color))
                    .render(
                        row(
                            graph,
                            graph.height.saturating_sub(4) / 2,
                            graph.height.min(4),
                        ),
                        c.buf,
                    );
            } else {
                use ratatui::widgets::canvas::{Canvas as Plot, Line as Segment};
                let mut graph = graph;
                if aurora && graph.height >= 5 {
                    graph.height -= 1;
                    c.label(cell, cell.height - 1, "−48 s", DIM);
                    c.right(cell, cell.height - 1, self.t(("现在", "Now")), DIM);
                }
                Plot::default()
                    .x_bounds([0., (values.len() - 1) as f64])
                    .y_bounds([0., peak as f64])
                    .background_color(if wide { c.p.panel } else { c.p.bg })
                    .paint(|ctx| {
                        for (x, (a, b)) in values.iter().zip(values.iter().skip(1)).enumerate() {
                            ctx.draw(&Segment {
                                x1: x as f64,
                                y1: *a as f64,
                                x2: (x + 1) as f64,
                                y2: *b as f64,
                                color,
                            });
                        }
                    })
                    .render(graph, c.buf);
            }
        }
    }
}

impl Preview {
    fn latency(&self, i: usize) -> (String, Color) {
        match self.nodes[i].delay {
            Delay::Ms(n) => (format!("{n} ms"), if n < 100 { GOOD } else { WARN }),
            Delay::Timeout => (self.t(("超时", "Timeout")).into(), BAD),
            Delay::Queued => (self.t(("排队中", "Queued")).into(), WARN),
            Delay::Unknown => (self.t(("未测", "Untested")).into(), DIM),
        }
    }
    fn value(&self, i: usize, v: Option<u16>) -> String {
        let v = v.unwrap_or(FIELDS[i].default);
        if v == 0 {
            self.t(("关闭", "Off")).into()
        } else if i >= 3 {
            self.t(("开启", "On")).into()
        } else {
            v.to_string()
        }
    }
}
