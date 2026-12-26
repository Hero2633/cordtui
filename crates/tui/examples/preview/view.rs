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
        let text = if active { format!("• {s}") } else { s.into() };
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
            c.label(
                inset(rail, 3),
                rail.height - 5,
                self.t(("● 已连接", "● Connected")),
                GOOD,
            );
            c.label(inset(rail, 3), rail.height - 3, "Sample", DIM);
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
        if top.width >= 74 || side {
            c.label(
                col(top, if side { 0 } else { 13 }, 20),
                y,
                self.t(("离线预览", "Offline preview")),
                DIM,
            );
        }
        let inline = !side && top.width >= 108;
        let names = [
            self.t(("1 仪表盘", "1 Dashboard")),
            self.t(("2 代理节点", "2 Proxies")),
            self.t(("6 常规设置", "6 General")),
        ];
        for (i, page) in Page::ALL.into_iter().enumerate() {
            let i = i as u16;
            let area = if side {
                row(nav, 5 + i * 3, 1)
            } else if inline {
                col(row(nav, y, 1), 30 + i * 15, 15)
            } else {
                col(row(nav, y + 2, 1), i * 17, 16)
            };
            c.link(area, Action::Go(page), names[i as usize], self.page == page);
        }
        let foot = row(top, top.height - 1 - u16::from(roomy), 1);
        let tools = col(foot, foot.width - 20, 20);
        for (x, a, s) in [
            (0, Action::Language, self.t(("e EN", "e 中文"))),
            (8, Action::Help, "?"),
            (13, Action::Quit, self.t(("q 退出", "q Quit"))),
        ] {
            c.link(col(tools, x, if x == 8 { 4 } else { 7 }), a, s, false);
        }
        let hints = if self.collapsed {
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
                    (Action::Use(0), self.t(("2 出口", "2 Nodes"))),
                ],
                Page::Proxies => [
                    (
                        Action::Use(self.cursor()),
                        self.t(("Enter 切换", "Enter Use")),
                    ),
                    (Action::Test(self.cursor()), self.t(("t 测速", "t Test"))),
                    (Action::Locate, self.t(("L 定位", "L Locate"))),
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
        let start = if side || inline { 4 } else { y + 4 };
        let body = row(top, start, top.height - start - if roomy { 3 } else { 2 });
        c.hits.scroll = body;
        self.stride = 1;
        match self.page {
            Page::Dashboard => self.dashboard(&mut c, body),
            Page::Proxies => self.stride = self.proxies(&mut c, body),
            Page::General => self.general(&mut c, body),
        }
        if let Some(overlay) = &self.overlay {
            self.modal(&mut c, screen, overlay);
        }
        self.hits = c.hits;
    }
    fn modal(&self, c: &mut Canvas, r: Rect, overlay: &Overlay) {
        let b = Rect::new(r.x + (r.width - 56) / 2, r.y + (r.height - 14) / 2, 56, 14);
        c.hit(r, Action::Back);
        ratatui::widgets::Clear.render(b, c.buf);
        c.fill(b, c.p.panel);
        c.hit(b, Action::Ignore);
        let b = inset(b, 3);
        match overlay {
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
                        "1 2 6      跳转页面     Tab  下一页",
                        "1 2 6      Go to page    Tab  Next page",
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
                        "设置只在预览期间保留，Esc 取消编辑",
                        "Settings last this session. Esc cancels edits",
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
            self.t(("Enter 确认", "Enter OK")),
            true,
        );
    }
}

impl Preview {
    fn dashboard(&self, c: &mut Canvas, r: Rect) {
        let wide = r.width >= 90 && r.height >= 26;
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
                    let (l, r2) = split(row(r, 11, h - 11), r.width * 3 / 5, 3);
                    (row(r, 0, 9), row(l, 0, 9), r2, row(l, 10, h - 21))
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
        if wide && !aurora {
            c.label(b, 1, self.t(("当前出口", "Current exit")), accent);
            c.right(b, 1, running, GOOD);
            c.label(b, 3, &format!("{marker} {addr}   /   Seoul"), INK);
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
            let y = if hero.height > 3 { 1 } else { 0 };
            c.label(b, y, &format!("{marker} {addr}   /   Seoul"), INK);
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
        let offset = u16::from(wide || compact_split);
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
            let graph = row(
                cell,
                y + if wide { 2 } else { 1 },
                cell.height.saturating_sub(y + if wide { 3 } else { 1 }),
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
    fn groups(&self, c: &mut Canvas, r: Rect, labels: [Label; 3]) {
        for (i, label) in labels.into_iter().enumerate() {
            let active = self.cursor() / self.group_size() == i;
            let name = self.t(label);
            let arrow = if !active || self.skin != Skin::Ember {
                ""
            } else if self.collapsed {
                " +"
            } else {
                " −"
            };
            let w = r.width / 3;
            c.link(
                col(r, i as u16 * w, w - 1),
                Action::Group(i),
                &format!("{name}{arrow}"),
                active,
            );
        }
    }
    fn proxies(&self, c: &mut Canvas, r: Rect) -> usize {
        let wide = r.width >= 90;
        let active = &self.nodes[self.active];
        let index = self.cursor();
        let ember = self.skin == Skin::Ember;
        let aurora = self.skin == Skin::Aurora;
        let accent = c.p.accent;
        let big = wide && r.height >= 22;
        let summary = if self.skin == Skin::Obsidian && big {
            3
        } else {
            1
        };
        if summary > 1 {
            c.fill(row(r, 0, summary), c.p.panel);
        }
        let b = inset(r, if summary > 1 { 3 } else { 0 });
        c.hit(row(r, 0, summary), Action::Locate);
        c.label(
            b,
            summary / 2,
            &format!(
                "{}   PROXY  →  {}",
                self.t(("当前出口", "Active exit")),
                active.name
            ),
            INK,
        );
        c.right(
            b,
            summary / 2,
            &format!(
                "{}   ·   {}",
                self.latency(self.active).0,
                self.t(("12 个节点", "12 nodes"))
            ),
            accent,
        );
        let mut list = row(r, summary + 1, r.height);
        if !ember && b.width >= 70 {
            c.label(
                col(b, b.width / 2 - 5, 12),
                summary / 2,
                &format!("{:02} / 12", index + 1),
                DIM,
            );
        }
        if aurora {
            c.label(list, 0, self.t(("节点", "Node")), DIM);
            c.label(
                col(list, 19, 30),
                0,
                self.t(("往返延迟   0 – 200 ms", "Round trip   0 – 200 ms")),
                DIM,
            );
            list = row(list, 1, list.height);
        }
        if ember {
            self.groups(
                c,
                row(list, 0, 1),
                [
                    ("亚太  4", "Asia  4"),
                    ("欧洲  4", "Europe  4"),
                    ("美洲  4", "Americas  4"),
                ],
            );
            if self.collapsed {
                c.label(
                    list,
                    3,
                    self.t(("选择分组展开节点", "Choose a group to show nodes")),
                    DIM,
                );
                return 1;
            }
            list = row(list, 2, list.height);
        }
        if aurora && big {
            let (left, info) = split(list, list.width - 36, 3);
            list = left;
            let node = &self.nodes[index];
            c.fill(info, c.p.panel);
            let detail = inset(info, 3);
            c.label(detail, 1, self.t(("焦点节点", "Focused node")), accent);
            c.label(detail, 3, &node.name, INK);
            c.right(detail, 3, &self.latency(index).0, self.latency(index).1);
            c.label(detail, 5, &node.kind, DIM);
            c.right(detail, 5, "UDP", DIM);
            c.label(
                detail,
                8,
                self.t(("相对当前出口", "Compared with active")),
                DIM,
            );
            let diff = match (node.delay, active.delay) {
                (Delay::Ms(n), Delay::Ms(m)) => format!("{:+} ms", n as i64 - m as i64),
                _ => "—".into(),
            };
            c.label(detail, 10, &diff, INK);
            c.link(
                row(detail, detail.height - 4, 1),
                Action::Use(index),
                self.t(("Enter 使用节点", "Enter Use node")),
                true,
            );
            c.link(
                row(detail, detail.height - 2, 1),
                Action::Test(index),
                self.t(("t 重新测速", "t Retest")),
                false,
            );
        }
        let columns = if aurora || r.width < 78 {
            1
        } else if big || ember {
            2
        } else {
            1
        };
        let step = if ember {
            (list.height / (4 / columns as u16)).min(9)
        } else if aurora {
            if list.height >= 24 { 2 } else { 1 }
        } else if big {
            (list.height / 6).clamp(3, 5)
        } else {
            2
        };
        let n = (list.height / step) as usize * columns;
        let start = if ember {
            index / 4 * 4
        } else {
            (index / columns * columns).saturating_sub(n - columns)
        };
        let end = if ember {
            start + 4
        } else {
            (start + n).min(self.nodes.len())
        };
        c.hits.scroll = list;
        for i in start..end {
            let node = &self.nodes[i];
            let j = i - start;
            let w = (list.width + 2) / columns as u16;
            let cell = col(
                row(
                    list,
                    (j / columns) as u16 * step,
                    step - u16::from(!aurora && step > 2),
                ),
                (j % columns) as u16 * w,
                w - 2,
            );
            let focus = i == index;
            if !aurora && (ember || cell.height >= 3) {
                c.fill(cell, c.p.panel);
            }

            let b = inset(cell, 2);
            let y = cell.height / 2;
            let title = if ember && cell.height >= 3 { y - 1 } else { y };
            c.selectable(cell, Action::Use(i), focus, title);
            c.label(b, title, &node.name, if focus { accent } else { INK });
            if self.active == i {
                c.label(col(b, 7, 9), title, self.t(("✓ 生效", "✓ Active")), GOOD);
            }
            let (delay, color) = self.latency(i);
            let target = col(row(b, title, 1), b.width - 9, 9);
            c.hit(target, Action::Test(i));
            c.right(target, 0, &delay, color);
            if ember && cell.height >= 3 {
                c.label(b, y + 1, &node.kind, DIM);
                c.right(b, y + 1, "UDP", DIM);
            } else if aurora {
                let track = col(b, 17, b.width - 28);
                let scale = track.width;
                c.label(track, y, &"─".repeat(scale as usize), rgb(0x405669));
                if let Delay::Ms(ms) = node.delay {
                    let len = (ms * scale as u32).div_ceil(200).min(scale.into());
                    c.label(
                        track,
                        y,
                        &"━".repeat(len as usize),
                        if ms < 100 { UP } else { DOWN },
                    );
                }
            } else {
                c.label(col(b, 17, b.width - 27), y, &node.kind, DIM);
            }
        }
        columns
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
    fn general(&self, c: &mut Canvas, r: Rect) {
        let wide = r.width >= 90 && r.height >= 21;
        let i = self.cursor();
        let field = &FIELDS[i];
        let group = i / 3;
        let ember = self.skin == Skin::Ember;
        let aurora = self.skin == Skin::Aurora;
        let accent = c.p.accent;
        c.label(
            r,
            0,
            self.t(("常规设置   /   Sample", "General   /   Sample")),
            INK,
        );
        let pending = self
            .draft
            .iter()
            .zip(self.saved)
            .filter(|(a, b)| **a != *b)
            .count();
        let state = if pending == 0 {
            self.t(("✓ 已应用", "✓ Applied")).into()
        } else {
            format!("{pending}  {}", self.t(("待应用", "pending")))
        };
        c.right(r, 0, &state, if pending == 0 { GOOD } else { WARN });
        let body = row(r, 2, r.height);
        let (mut list, details) = if aurora && wide {
            split(body, body.width - 42, 3)
        } else {
            let h = if wide { 6 } else { 3 };
            (
                row(body, 0, body.height - h - 1),
                row(body, body.height - h, h),
            )
        };
        if ember {
            let spacing = if list.height >= 12 { 2 } else { 1 };
            let open_height = if self.collapsed {
                0
            } else {
                list.height - 3 * spacing
            };
            for (n, label) in GROUPS.into_iter().enumerate() {
                let expanded = n == group && !self.collapsed;
                let y = n as u16 * spacing + if n > group { open_height } else { 0 };
                let header = row(list, y, 1);
                c.hit(header, Action::Group(n));
                let prefix = if expanded { "−" } else { "+" };
                c.label(
                    header,
                    0,
                    &format!("{prefix}  {}", self.t(label)),
                    if n == group { accent } else { INK },
                );
                let names = [
                    ("监听与端口", "Listeners"),
                    ("局域网与解析", "LAN and DNS"),
                    ("传输与测速", "Transport"),
                ];
                c.right(header, 0, self.t(names[n]), DIM);
            }
            list = inset(row(list, (group as u16 + 1) * spacing, open_height), 1);
        } else if !aurora {
            if wide {
                let (nav, right) = split(list, 19, 3);
                c.fill(nav, c.p.panel);
                for (n, title) in GROUPS.into_iter().enumerate() {
                    c.link(
                        row(inset(nav, 1), 2 + n as u16 * 3, 1),
                        Action::Group(n),
                        self.t(title),
                        group == n,
                    );
                }
                list = right;
            } else {
                self.groups(c, row(list, 0, 1), GROUPS);
                list = row(list, 2, list.height);
            }
        }
        if self.collapsed {
            c.label(
                details,
                1,
                self.t(("Enter 展开当前分组", "Enter to expand group")),
                DIM,
            );
            return;
        }
        c.hits.scroll = list;
        let start = if aurora {
            i.saturating_sub(list.height as usize - 1)
        } else {
            group * 3
        };
        let step = if aurora {
            (list.height / 9).max(1)
        } else {
            (list.height / 3).clamp(1, 6)
        };
        let end = if aurora {
            (start + (list.height / step) as usize).min(9)
        } else {
            start + 3
        };
        for (n, f) in FIELDS.iter().enumerate().take(end).skip(start) {
            let cell = row(
                list,
                (n - start) as u16 * step,
                step - u16::from(step >= 3 && !aurora),
            );
            if !aurora && (ember || cell.height >= 3) {
                c.fill(cell, c.p.panel);
            }
            c.selectable(cell, Action::Edit(n), n == i, cell.height / 2);
            let line = inset(cell, 2);
            let y = cell.height / 2;
            c.label(line, y, self.t(f.label), if i == n { accent } else { INK });
            let (origin, color) = if self.draft[n] != self.saved[n] {
                (self.t(("待应用", "Pending")), WARN)
            } else if self.draft[n].is_none() {
                (self.t(("继承", "Inherited")), DIM)
            } else {
                (self.t(("覆写", "Override")), UP)
            };
            c.right(col(line, 0, line.width - 12), y, origin, color);
            c.right(
                line,
                y,
                &format!("{}  ›", self.value(n, self.draft[n])),
                INK,
            );
            if ember && cell.height >= 3 {
                c.label(line, y + 1, self.t(f.hint), DIM);
            }
        }
        c.fill(details, c.p.panel);
        let b = inset(details, 2);
        let applied = format!(
            "{}  {}",
            self.t(("已生效", "Effective")),
            self.value(i, self.saved[i])
        );
        let default = format!("{}  {}", self.t(("订阅", "Profile")), self.value(i, None));
        if aurora && wide {
            c.label(b, 1, self.t(field.label), INK);
            c.label(b, 3, field.key, accent);
            c.label(b, 5, self.t(field.hint), DIM);
            c.label(b, 9, &default, DIM);
            c.label(b, 11, &applied, GOOD);
            c.link(
                row(b, b.height - 5, 1),
                Action::Edit(i),
                self.t(("Enter 编辑", "Enter Edit")),
                true,
            );
            c.link(
                row(b, b.height - 3, 1),
                Action::Reset,
                self.t(("r 跟随订阅", "r Inherit")),
                false,
            );
        } else {
            let y = u16::from(wide);
            c.label(b, y, field.key, accent);
            c.right(b, y, &applied, GOOD);
            if ember && step >= 4 {
                c.label(
                    b,
                    y + 1 + y,
                    self.t((
                        "仅应用到离线样例，退出后重置",
                        "Session only. Quitting resets all changes.",
                    )),
                    DIM,
                );
            } else {
                c.label(b, y + 1 + y, self.t(field.hint), INK);
            }
            c.right(b, y + 2 + y, &default, DIM);
        }
    }
}
