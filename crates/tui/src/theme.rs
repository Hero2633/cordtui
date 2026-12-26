//! 页面共享的语义配色、组件样式和终端列宽工具。

use cordtui_domain::{LogLevel, UiLanguage};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Padding};

use crate::preferences::Palette;
use std::cell::Cell;

const fn rgb(backdrop: bool, hex: u32) -> Color {
    const fn channel(value: u8, backdrop: bool) -> u8 {
        if backdrop {
            (value as u16 * 45 / 100) as u8
        } else {
            value
        }
    }
    Color::Rgb(
        channel((hex >> 16) as u8, backdrop),
        channel((hex >> 8) as u8, backdrop),
        channel(hex as u8, backdrop),
    )
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Colors {
    pub bg_sidebar: Color,
    pub bg_canvas: Color,
    pub bg_divider: Color,
    pub bg_card: Color,
    pub bg_card_inner: Color,
    pub bg_active_tint: Color,
    pub bg_modal: Color,
    pub bg_track: Color,
    pub border_subtle: Color,
    pub accent: Color,
    pub accent_soft: Color,
    pub success: Color,
    pub warning: Color,
    pub danger: Color,
    pub info: Color,
    pub text_primary: Color,
    pub text_secondary: Color,
    pub text_muted: Color,
    pub text_on_accent: Color,
    pub upload: Color,
    pub download: Color,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum TerminalColor {
    True,
    Indexed,
    Mono,
}

static TERMINAL: std::sync::OnceLock<TerminalColor> = std::sync::OnceLock::new();

pub(crate) fn init_terminal() {
    TERMINAL.get_or_init(|| {
        let term = std::env::var("TERM").unwrap_or_default();
        let color = std::env::var("COLORTERM").unwrap_or_default();
        if std::env::var_os("NO_COLOR").is_some_and(|v| !v.is_empty()) || term == "dumb" {
            TerminalColor::Mono
        } else if term.ends_with("256color") && !matches!(color.as_str(), "truecolor" | "24bit") {
            TerminalColor::Indexed
        } else {
            TerminalColor::True
        }
    });
}

fn adapt_color(color: Color, mode: TerminalColor) -> Color {
    if mode == TerminalColor::Mono {
        return Color::Reset;
    }
    let Color::Rgb(r, g, b) = color else {
        return color;
    };
    if mode == TerminalColor::True {
        return color;
    }
    // xterm 色立方体和 24 阶灰度中选择距离较小的色值。只转换语义色板。
    let cube = |v: u8| {
        if v < 48 {
            0
        } else if v < 115 {
            1
        } else {
            (v - 35) / 40
        }
    };
    let index = 16 + 36 * cube(r) + 6 * cube(g) + cube(b);
    let channel = |v: u8| if cube(v) == 0 { 0 } else { 55 + 40 * cube(v) };
    let gray = ((i32::from(r) + i32::from(g) + i32::from(b) - 9) / 30).clamp(0, 23) as u8;
    let diff = |a: u8, b: u8| i32::from(a.abs_diff(b)).pow(2);
    let error = |f: &dyn Fn(u8) -> u8| [r, g, b].iter().map(|&v| diff(v, f(v))).sum::<i32>();
    Color::Indexed(if error(&|_| 8 + 10 * gray) < error(&channel) {
        232 + gray
    } else {
        index
    })
}

impl Colors {
    fn terminal(mut self, mode: TerminalColor) -> Self {
        if mode != TerminalColor::True {
            for color in [
                &mut self.bg_sidebar,
                &mut self.bg_canvas,
                &mut self.bg_divider,
                &mut self.bg_card,
                &mut self.bg_card_inner,
                &mut self.bg_active_tint,
                &mut self.bg_modal,
                &mut self.bg_track,
                &mut self.border_subtle,
                &mut self.accent,
                &mut self.accent_soft,
                &mut self.success,
                &mut self.warning,
                &mut self.danger,
                &mut self.info,
                &mut self.text_primary,
                &mut self.text_secondary,
                &mut self.text_muted,
                &mut self.text_on_accent,
                &mut self.upload,
                &mut self.download,
            ] {
                *color = adapt_color(*color, mode);
            }
        }
        self
    }
}

pub(crate) fn monochrome() -> bool {
    TERMINAL.get() == Some(&TerminalColor::Mono)
}

pub(crate) fn emphasis() -> Modifier {
    if monochrome() {
        Modifier::REVERSED
    } else {
        Modifier::empty()
    }
}

impl Palette {
    pub const fn colors(self) -> Colors {
        self.for_layer(false)
    }

    pub(crate) fn swatch(self) -> Colors {
        self.for_layer(CURRENT.get().1)
            .terminal(*TERMINAL.get().unwrap_or(&TerminalColor::True))
    }

    const fn for_layer(self, backdrop: bool) -> Colors {
        // 按画布、导航、面板、内嵌、焦点和品牌色定义层次。语义色与组件样式共用同一组值。
        let [canvas, side, card, inner, selected, accent] = match self {
            Self::Obsidian => [0x101114, 0x1c1d24, 0x1d1e25, 0x272832, 0x32304e, 0xb4adff],
            Self::Aurora => [0x0b1621, 0x101f2e, 0x132839, 0x193447, 0x144047, 0x67e3d2],
            Self::Ember => [0x171412, 0x201b19, 0x272220, 0x372b24, 0x493122, 0xffaf63],
            Self::Amber => [0x131314, 0x0d0d0e, 0x23211f, 0x322f2b, 0x402e1b, 0xf09a3e],
            Self::Ocean => [0x0d1c2d, 0x081221, 0x162a40, 0x1f3a56, 0x183858, 0x70ceff],
            Self::Jade => [0x0c1f1c, 0x071614, 0x162d27, 0x1f3d36, 0x174232, 0x73e5a9],
            Self::Oled => [0, 0, 0x0a0a0c, 0x18171e, 0x33254e, 0xc5a8ff],
            Self::Light => [0xf4f6fb, 0xe8ebf5, 0xffffff, 0xe5ebf8, 0xcfdfff, 0x2852af],
        };
        let light = matches!(self, Self::Light);
        Colors {
            bg_canvas: rgb(backdrop, canvas),
            bg_sidebar: rgb(backdrop, side),
            bg_card: rgb(backdrop, card),
            bg_card_inner: rgb(backdrop, inner),
            bg_active_tint: rgb(backdrop, selected),
            bg_divider: rgb(backdrop, canvas),
            bg_modal: rgb(backdrop, inner),
            bg_track: rgb(backdrop, selected),
            border_subtle: rgb(backdrop, selected),
            accent: rgb(backdrop, accent),
            accent_soft: rgb(backdrop, selected),
            text_primary: rgb(backdrop, if light { 0x161f35 } else { 0xf4f5fb }),
            text_secondary: rgb(backdrop, if light { 0x394458 } else { 0xc6cbdb }),
            text_muted: rgb(backdrop, if light { 0x47516a } else { 0xafb6c6 }),
            text_on_accent: rgb(backdrop, if light { 0xffffff } else { 0x101114 }),
            success: rgb(backdrop, if light { 0x00623e } else { 0x88e2af }),
            warning: rgb(backdrop, if light { 0x704100 } else { 0xffcc79 }),
            danger: rgb(backdrop, if light { 0xa31d35 } else { 0xff958b }),
            info: rgb(backdrop, if light { 0x234f99 } else { 0x80c6ff }),
            download: rgb(backdrop, if light { 0x23539e } else { 0x75bfff }),
            upload: rgb(backdrop, if light { 0x006456 } else { 0x65e1d3 }),
        }
    }
}

// 绘制同步执行且不会跨 await。限定在当前调用内，避免逐格替换颜色或污染另一终端。
thread_local! {
    static CURRENT: Cell<(Colors, bool)> = const { Cell::new((Palette::Obsidian.colors(), false)) };
}
pub fn colors() -> Colors {
    CURRENT.get().0
}

pub(crate) fn with_palette<R>(palette: Palette, backdrop: bool, draw: impl FnOnce() -> R) -> R {
    struct Restore((Colors, bool));
    impl Drop for Restore {
        fn drop(&mut self) {
            CURRENT.set(self.0);
        }
    }
    let _restore = Restore(
        CURRENT.replace((
            palette
                .for_layer(backdrop)
                .terminal(*TERMINAL.get().unwrap_or(&TerminalColor::True)),
            backdrop,
        )),
    );
    draw()
}

/// 跨终端绝对安全的单宽图标表（全部字符 East Asian Width == N 或 Na，严格 1 列宽）。
pub mod icons {
    /// 选中指示 / 列表箭头（U+25B8, N）
    pub const ARROW_RIGHT: &str = "▸";
    /// 空心列表箭头（U+25B9, N）
    pub const ARROW_RIGHT_HOLLOW: &str = "▹";
    /// 实心状态指示小方块（U+25AA, N）
    pub const DOT_SOLID: &str = "▪";
    /// 空心状态指示小方块（U+25AB, N）
    pub const DOT_HOLLOW: &str = "▫";
    /// 进入二级页右尖括号（U+203A, N）
    pub const CHEVRON_RIGHT: &str = "›";
    /// 返回上一级左尖括号（U+2039, N）
    pub const CHEVRON_LEFT: &str = "‹";
    /// 选中对勾（U+2713, N）
    pub const CHECK: &str = "✓";
    /// 新增动作符号（U+002B, Na）
    pub const PLUS: &str = "+";
    /// 搜索符号（U+002F, Na）
    pub const SLASH: &str = "/";
    /// 编号符号（U+0023, Na）
    pub const HASH: &str = "#";
    /// 固定星标（U+002A, Na）
    pub const STAR: &str = "*";
    /// 减号（U+002D, Na）
    pub const MINUS: &str = "-";
    /// 竖线分隔符（U+007C, Na）
    pub const PIPE: &str = "|";

    /// 所有图标常量集合，供单元测试校验严格单宽与零违禁字符。
    pub const ALL: &[&str] = &[
        ARROW_RIGHT,
        ARROW_RIGHT_HOLLOW,
        DOT_SOLID,
        DOT_HOLLOW,
        CHEVRON_RIGHT,
        CHEVRON_LEFT,
        CHECK,
        PLUS,
        SLASH,
        HASH,
        STAR,
        MINUS,
        PIPE,
    ];
}

/// 严禁出现在 TUI 渲染缓冲区中的 26 个 CJK 模糊宽/乱码高危符号。
pub const FORBIDDEN_UI_CHARS: &[char] = &[
    '⊞', '◎', '▤', '⇄', '⚙', '⌫', '↻', '↺', '⇅', '⚡', '☰', '⊙', '◉', '●', '○', '◆', '◇', '■', '□',
    '▲', '▼', '◀', '▶', '•', '·', '×',
];

pub fn canvas_style() -> Style {
    Style::default()
        .fg(colors().text_primary)
        .bg(colors().bg_canvas)
}

pub fn sidebar_style() -> Style {
    Style::default()
        .fg(colors().text_primary)
        .bg(colors().bg_sidebar)
}

/// 卡片内部行间微分隔色带样式。
pub fn divider_style() -> Style {
    Style::default().bg(colors().bg_divider)
}

/// 底部栏锚定样式（使用 `colors().bg_sidebar` 深色底托住整屏）。
pub fn footer_style() -> Style {
    Style::default()
        .fg(colors().text_secondary)
        .bg(colors().bg_sidebar)
}

pub fn card_style() -> Style {
    Style::default()
        .fg(colors().text_primary)
        .bg(colors().bg_card)
}

pub fn inner_card_style() -> Style {
    Style::default()
        .fg(colors().text_primary)
        .bg(colors().bg_card_inner)
}

pub fn active_tint_style() -> Style {
    Style::default()
        .add_modifier(emphasis())
        .fg(colors().text_primary)
        .bg(colors().bg_active_tint)
}

pub fn modal_style() -> Style {
    Style::default()
        .fg(colors().text_primary)
        .bg(colors().bg_modal)
}

pub fn title_style() -> Style {
    Style::default()
        .fg(colors().accent)
        .add_modifier(Modifier::BOLD)
}

pub fn heading_style() -> Style {
    Style::default()
        .fg(colors().text_primary)
        .add_modifier(Modifier::BOLD)
}

pub fn primary_text_style() -> Style {
    Style::default().fg(colors().text_primary)
}

pub fn secondary_text_style() -> Style {
    Style::default().fg(colors().text_secondary)
}

pub fn muted_style() -> Style {
    Style::default().fg(colors().text_muted)
}

/// 无硬边框纯色块浮起卡片容器（依靠与 `colors().bg_canvas` 的明确色差浮起）。
pub fn card_block() -> Block<'static> {
    Block::default()
        .style(card_style())
        .padding(Padding::horizontal(1))
}

/// 无边框内嵌微卡容器（用于 2x2 服务探针、策略组快捷卡、节点卡片等）。
pub fn inner_card_block(active: bool) -> Block<'static> {
    let bg = if active {
        colors().bg_active_tint
    } else {
        colors().bg_card_inner
    };
    Block::default()
        .style(Style::default().fg(colors().text_primary).bg(bg))
        .padding(Padding::horizontal(1))
}

/// 悬浮弹窗纯色块浮卡容器（无硬框线）。
pub fn modal_block() -> Block<'static> {
    Block::default()
        .style(modal_style())
        .padding(Padding::new(2, 2, 1, 1))
}

/// 左侧 1 列暖琥珀橙色块竖条（纯 ASCII 空格 + 背景色，严格 1 列宽、绝不错位）。
pub fn accent_bar_span() -> Span<'static> {
    Span::styled(" ", Style::default().bg(colors().accent))
}

/// 左侧 1 列柔和焦距竖条（用于键盘光标但非生效项）。
pub fn soft_bar_span() -> Span<'static> {
    Span::styled(" ", Style::default().bg(colors().accent_soft))
}

/// 胶囊按钮样式。
pub fn pill_accent_style() -> Style {
    Style::default()
        .add_modifier(emphasis())
        .fg(colors().text_on_accent)
        .bg(colors().accent)
        .add_modifier(Modifier::BOLD)
}

pub fn pill_subtle_style() -> Style {
    Style::default()
        .fg(colors().text_secondary)
        .bg(colors().bg_card_inner)
}

pub fn pill_active_tint_style() -> Style {
    Style::default()
        .fg(colors().accent)
        .bg(colors().bg_active_tint)
        .add_modifier(Modifier::BOLD)
}

pub fn pill_soft_accent_style() -> Style {
    Style::default()
        .fg(colors().accent)
        .bg(colors().accent_soft)
        .add_modifier(Modifier::BOLD)
}

pub fn pill_badge_style(fg: Color, bg: Color) -> Style {
    Style::default().fg(fg).bg(bg).add_modifier(Modifier::BOLD)
}

pub fn status_ok_style() -> Style {
    Style::default().fg(colors().success)
}

pub fn status_warn_style() -> Style {
    Style::default()
        .fg(colors().warning)
        .add_modifier(Modifier::BOLD)
}

pub fn status_error_style() -> Style {
    Style::default()
        .fg(colors().danger)
        .add_modifier(Modifier::BOLD)
}

pub fn status_info_style() -> Style {
    Style::default().fg(colors().info)
}

/// 选中列表行（暖橙底色）。
pub fn selected_row_style(focused: bool) -> Style {
    if focused {
        Style::default()
            .add_modifier(emphasis())
            .fg(colors().text_primary)
            .bg(colors().bg_active_tint)
            .add_modifier(Modifier::BOLD)
    } else {
        Style::default()
            .fg(colors().text_secondary)
            .bg(colors().bg_card_inner)
    }
}

/// 对称纯文字开关胶囊：`[  ON  ]` / `[  OFF ]`（零模糊宽字符）。
pub fn toggle_pill_span(enabled: bool) -> Span<'static> {
    if enabled {
        Span::styled("[  ON  ]", pill_accent_style())
    } else {
        Span::styled(
            "[  OFF ]",
            Style::default()
                .fg(colors().text_muted)
                .bg(colors().bg_card_inner),
        )
    }
}

/// 单色色块进度条（使用纯 ASCII 空格配合背景色，零字形差异）。
pub fn progress_bar_line(ratio: f64, width: usize, fill_color: Color) -> Line<'static> {
    if width == 0 {
        return Line::default();
    }
    let clamped = ratio.clamp(0.0, 1.0);
    let filled = ((clamped * width as f64).round() as usize).min(width);
    let empty = width.saturating_sub(filled);
    Line::from(vec![
        Span::styled(" ".repeat(filled), Style::default().bg(fill_color)),
        Span::styled(" ".repeat(empty), Style::default().bg(colors().bg_track)),
    ])
}

/// 双色色块进度条（用于内存信息卡区分内核内存与应用内存，或流量代理/直连占比）。
pub fn dual_progress_bar_line(
    ratio_a: f64,
    ratio_b: f64,
    width: usize,
    color_a: Color,
    color_b: Color,
) -> Line<'static> {
    if width == 0 {
        return Line::default();
    }
    let fill_a = ((ratio_a.clamp(0.0, 1.0) * width as f64).round() as usize).min(width);
    let remaining = width.saturating_sub(fill_a);
    let fill_b = ((ratio_b.clamp(0.0, 1.0) * width as f64).round() as usize).min(remaining);
    let empty = width.saturating_sub(fill_a + fill_b);
    Line::from(vec![
        Span::styled(" ".repeat(fill_a), Style::default().bg(color_a)),
        Span::styled(" ".repeat(fill_b), Style::default().bg(color_b)),
        Span::styled(" ".repeat(empty), Style::default().bg(colors().bg_track)),
    ])
}

/// 三色比例条（用于请求页分流与质量：代理 / 直连 / 拦截）。
pub fn triple_progress_bar_line(
    ratio_a: f64,
    ratio_b: f64,
    ratio_c: f64,
    width: usize,
    color_a: Color,
    color_b: Color,
    color_c: Color,
) -> Line<'static> {
    if width == 0 {
        return Line::default();
    }
    let fill_a = ((ratio_a.clamp(0.0, 1.0) * width as f64).round() as usize).min(width);
    let rem_b = width.saturating_sub(fill_a);
    let fill_b = ((ratio_b.clamp(0.0, 1.0) * width as f64).round() as usize).min(rem_b);
    let rem_c = width.saturating_sub(fill_a + fill_b);
    let fill_c = ((ratio_c.clamp(0.0, 1.0) * width as f64).round() as usize).min(rem_c);
    let empty = width.saturating_sub(fill_a + fill_b + fill_c);
    Line::from(vec![
        Span::styled(" ".repeat(fill_a), Style::default().bg(color_a)),
        Span::styled(" ".repeat(fill_b), Style::default().bg(color_b)),
        Span::styled(" ".repeat(fill_c), Style::default().bg(color_c)),
        Span::styled(" ".repeat(empty), Style::default().bg(colors().bg_track)),
    ])
}

pub fn delay_style(delay_ms: Option<u32>, alive: bool) -> Style {
    let color = match (alive, delay_ms) {
        (false, _) => colors().danger,
        (true, None | Some(0)) => return muted_style(),
        (true, Some(1..=99)) => colors().success,
        (true, Some(100..=149)) => colors().info,
        (true, Some(150..=400)) => colors().warning,
        (true, Some(_)) => colors().danger,
    };
    Style::default().fg(color).add_modifier(Modifier::BOLD)
}

pub fn log_level_style(level: LogLevel) -> Style {
    match level {
        LogLevel::Debug => Style::default().fg(colors().text_muted),
        LogLevel::Info => Style::default().fg(colors().info),
        LogLevel::Warning => Style::default().fg(colors().warning),
        LogLevel::Error => Style::default()
            .fg(colors().danger)
            .add_modifier(Modifier::BOLD),
        LogLevel::Silent => Style::default().fg(colors().text_muted),
    }
}

/// 将字节数格式化为人类可读单位（B / KB / MB / GB / TB）。
pub fn format_bytes(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut value = bytes as f64;
    let mut idx = 0usize;
    while value >= 1024.0 && idx + 1 < UNITS.len() {
        value /= 1024.0;
        idx += 1;
    }
    if idx == 0 {
        format!("{bytes} B")
    } else if value >= 100.0 {
        format!("{value:.0} {}", UNITS[idx])
    } else if value >= 10.0 {
        format!("{value:.1} {}", UNITS[idx])
    } else {
        format!("{value:.2} {}", UNITS[idx])
    }
}

pub fn format_rate(bytes_per_sec: u64) -> String {
    format!("{}/s", format_bytes(bytes_per_sec))
}

/// 紧凑字节格式化（无空格单字母单位，如 `512B` / `9.0M` / `37.4M` / `1.2G`）。
pub fn format_bytes_compact(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "K", "M", "G", "T"];
    let mut value = bytes as f64;
    let mut idx = 0usize;
    while value >= 1024.0 && idx + 1 < UNITS.len() {
        value /= 1024.0;
        idx += 1;
    }
    if idx == 0 {
        format!("{bytes}B")
    } else if value >= 99.95 {
        format!("{value:.0}{}", UNITS[idx])
    } else {
        format!("{value:.1}{}", UNITS[idx])
    }
}

/// 紧凑速率格式化（如 `0B/s` / `9.0M/s` / `128K/s`）。
pub fn format_rate_compact(bytes_per_sec: u64) -> String {
    format!("{}/s", format_bytes_compact(bytes_per_sec))
}

pub fn format_delay(delay_ms: Option<u32>, alive: bool, lang: UiLanguage) -> String {
    if !alive {
        return match lang {
            UiLanguage::ZhCn => "超时".into(),
            UiLanguage::EnUs => "timeout".into(),
        };
    }
    match delay_ms {
        Some(ms) if ms > 0 => format!("{ms} ms"),
        _ => "--".into(),
    }
}

pub fn format_duration_hms(total_secs: u64) -> String {
    let hours = total_secs / 3600;
    let mins = (total_secs % 3600) / 60;
    let secs = total_secs % 60;
    format!("{hours:02}:{mins:02}:{secs:02}")
}

/// 将 Unix 秒时间戳格式化为 `YYYY-MM-DD`（Howard Hinnant 公历逆转换，零外部依赖）。
pub fn format_unix_date(unix_secs: u64) -> String {
    let days = (unix_secs / 86_400) as i64;
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + i64::from(m <= 2);
    format!("{year:04}-{m:02}-{d:02}")
}

/// 计算单字符的终端显示列宽（兼顾中文 CJK 全角字符与 Emoji 宽字符，零外部依赖）。
pub fn char_display_width(ch: char) -> usize {
    let cp = ch as u32;
    if ch.is_ascii() {
        return if cp < 0x20 || cp == 0x7F { 0 } else { 1 };
    }
    if matches!(
        cp,
        0x0300..=0x036F | 0x1AB0..=0x1AFF | 0x1DC0..=0x1DFF | 0x200B..=0x200F | 0xFE00..=0xFE0F
    ) {
        return 0;
    }
    if matches!(
        cp,
        0x1100..=0x115F
            | 0x2E80..=0x303E
            | 0x3041..=0x33FF
            | 0x3400..=0x4DBF
            | 0x4E00..=0xA4CF
            | 0xAC00..=0xD7A3
            | 0xF900..=0xFAFF
            | 0xFE10..=0xFE19
            | 0xFE30..=0xFE6F
            | 0xFF00..=0xFF60
            | 0xFFE0..=0xFFE6
            | 0x1F300..=0x1FAFF
    ) {
        return 2;
    }
    1
}

/// 计算字符串的终端显示列宽（区域指示符双字符国旗合计按 2 列计算）。
pub fn display_width(text: &str) -> usize {
    let mut width = 0usize;
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        let cp = ch as u32;
        if (0x1F1E6..=0x1F1FF).contains(&cp) {
            if let Some(&next) = chars.peek() {
                let next_cp = next as u32;
                if (0x1F1E6..=0x1F1FF).contains(&next_cp) {
                    let _ = chars.next();
                    width += 2;
                    continue;
                }
            }
            width += 2;
            continue;
        }
        width += char_display_width(ch);
    }
    width
}

/// 单行编辑始终保留插入点前的字符，避免在双宽字符中间截断。
pub(crate) fn input_tail(text: &str, width: usize) -> String {
    use unicode_segmentation::UnicodeSegmentation;
    use unicode_width::UnicodeWidthStr;
    let mut used = 0;
    for (pos, cluster) in text.grapheme_indices(true).rev() {
        used += cluster.width();
        if used > width {
            return text[pos + cluster.len()..].to_owned();
        }
    }
    text.to_owned()
}

/// 按终端显示列宽安全截断字符串并附加纯 ASCII `..`（避免 `…` 在部分 CJK 终端变宽）。
pub fn truncate_display(text: &str, max_cols: usize) -> String {
    if max_cols == 0 {
        return String::new();
    }
    if display_width(text) <= max_cols {
        return text.to_owned();
    }
    if max_cols == 1 {
        return ".".into();
    }
    if max_cols == 2 {
        return "..".into();
    }
    let budget = max_cols - 2;
    let mut out = String::new();
    let mut used = 0usize;
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        let cp = ch as u32;
        if (0x1F1E6..=0x1F1FF).contains(&cp) {
            if let Some(&next) = chars.peek() {
                if (0x1F1E6..=0x1F1FF).contains(&(next as u32)) {
                    if used + 2 > budget {
                        break;
                    }
                    out.push(ch);
                    out.push(next);
                    let _ = chars.next();
                    used += 2;
                    continue;
                }
            }
            if used + 2 > budget {
                break;
            }
            out.push(ch);
            used += 2;
            continue;
        }
        let w = char_display_width(ch);
        if used + w > budget {
            break;
        }
        out.push(ch);
        used += w;
    }
    out.push_str("..");
    out
}

/// 按终端显示列宽左对齐填充空格。
pub fn pad_left_display(text: &str, width: usize) -> String {
    let clipped = truncate_display(text, width);
    let pad = width.saturating_sub(display_width(&clipped));
    if pad == 0 {
        clipped
    } else {
        format!("{clipped}{}", " ".repeat(pad))
    }
}

/// 按终端显示列宽右对齐填充空格。
pub fn pad_right_display(text: &str, width: usize) -> String {
    let clipped = truncate_display(text, width);
    let pad = width.saturating_sub(display_width(&clipped));
    if pad == 0 {
        clipped
    } else {
        format!("{}{clipped}", " ".repeat(pad))
    }
}

/// 脱敏展示订阅来源：仅保留 scheme + host（隐藏路径及查询中的敏感 token）。
pub fn redact_source_url(url: &str) -> String {
    let trimmed = url.trim();
    if let Some((scheme, rest)) = trimmed.split_once("://") {
        let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
        let host = authority.rsplit('@').next().unwrap_or(authority);
        if !host.is_empty() {
            return format!("{scheme}://{host}/..");
        }
    }
    truncate_display(trimmed, 28)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icons_registry_is_strictly_single_width_and_forbidden_free() {
        for &sym in icons::ALL {
            assert_eq!(
                display_width(sym),
                1,
                "icon '{sym}' must have display width 1"
            );
            assert_eq!(sym.chars().count(), 1, "icon '{sym}' must be a single char");
            for ch in sym.chars() {
                assert!(
                    !FORBIDDEN_UI_CHARS.contains(&ch),
                    "icon '{sym}' contains forbidden char '{ch}'"
                );
            }
        }
    }

    #[test]
    fn display_width_and_truncate_handle_cjk_and_flags() {
        assert_eq!(display_width("仪表盘"), 6);
        assert_eq!(display_width("Dashboard"), 9);
        assert_eq!(display_width("🇰🇷 203.0.113.42"), 15);
        assert_eq!(truncate_display("仪表盘测试名称", 8), "仪表盘..");
        assert_eq!(truncate_display("short", 10), "short");
        assert_eq!(display_width(&pad_left_display("目标地址", 28)), 28);
        assert_eq!(display_width(&pad_right_display("下载", 9)), 9);
        assert_eq!(display_width(&pad_left_display("HOST", 28)), 28);
    }

    #[test]
    fn terminal_modes_keep_ink_distinct_or_use_default_colors() {
        for p in Palette::ALL {
            let colors = p.colors().terminal(TerminalColor::Indexed);
            assert_ne!(colors.text_primary, colors.bg_card);
            assert_ne!(colors.text_on_accent, colors.accent);
            assert!(matches!(colors.accent, Color::Indexed(_)));
            assert_eq!(
                p.colors().terminal(TerminalColor::Mono).accent,
                Color::Reset
            );
        }
    }

    #[test]
    fn scrolled_inputs_keep_clusters_intact() {
        assert_eq!(input_tail("word界a", 2), "a");
        assert_eq!(input_tail("word界a", 3), "界a");
        assert_eq!(input_tail("worda\u{301}界", 3), "a\u{301}界");
        assert_eq!(input_tail("word🧑‍💻", 2), "🧑‍💻");
    }

    #[test]
    fn redact_source_url_strips_secret_query_and_path() {
        assert_eq!(
            redact_source_url("https://sub.example.com/api/v1/client?token=secret123"),
            "https://sub.example.com/.."
        );
    }

    #[test]
    fn format_duration_and_date_work() {
        assert_eq!(format_duration_hms(0), "00:00:00");
        assert_eq!(format_duration_hms(3661), "01:01:01");
        assert_eq!(format_unix_date(0), "1970-01-01");
        assert_eq!(format_unix_date(1_766_620_800), "2025-12-25");
    }

    #[test]
    fn format_bytes_compact_and_rate_compact_produce_short_labels() {
        assert_eq!(format_bytes_compact(0), "0B");
        assert_eq!(format_bytes_compact(512), "512B");
        assert_eq!(format_bytes_compact(9_479_127), "9.0M");
        assert_eq!(format_bytes_compact(39_216_742), "37.4M");
        assert_eq!(format_bytes_compact(6_890_000), "6.6M");
        assert_eq!(format_bytes_compact(1_288_490_189), "1.2G");
        assert_eq!(format_bytes_compact(104_857_600), "100M");
        assert_eq!(format_rate_compact(0), "0B/s");
        assert_eq!(format_rate_compact(9_479_127), "9.0M/s");
    }

    #[test]
    fn modal_and_underlying_swatches_use_independent_palettes() {
        for palette in Palette::ALL {
            with_palette(palette, true, || {
                let underlay = colors();
                assert_ne!(underlay, palette.colors());
                assert_eq!(Palette::Light.swatch().bg_card, Color::Rgb(114, 114, 114));
                with_palette(palette, false, || {
                    assert_eq!(colors(), palette.colors());
                    assert_eq!(Palette::Light.swatch(), Palette::Light.colors());
                });
                assert_eq!(colors(), underlay);
            });
        }
    }

    #[test]
    fn palettes_restore_after_nested_draws_and_keep_text_legible() {
        fn luma(c: Color) -> f64 {
            let (r, g, b) = match c {
                Color::Rgb(r, g, b) => (r, g, b),
                Color::Indexed(x @ 16..=231) => {
                    let levels = [0, 95, 135, 175, 215, 255];
                    let i = usize::from(x - 16);
                    (levels[i / 36], levels[i / 6 % 6], levels[i % 6])
                }
                Color::Indexed(x @ 232..=255) => {
                    let gray = 8 + (x - 232) * 10;
                    (gray, gray, gray)
                }
                _ => panic!("expected RGB or xterm 256 colors"),
            };
            let linear = |v: u8| {
                let x = f64::from(v) / 255.;
                if x <= 0.04045 {
                    x / 12.92
                } else {
                    ((x + 0.055) / 1.055).powf(2.4)
                }
            };
            0.2126 * linear(r) + 0.7152 * linear(g) + 0.0722 * linear(b)
        }
        let initial = colors();
        for palette in Palette::ALL {
            with_palette(palette, false, || {
                let c = colors();
                assert_eq!(c, palette.colors());
                with_palette(Palette::Light, false, || {
                    assert_eq!(title_style().fg, Some(Palette::Light.colors().accent))
                });
                assert_eq!(card_style().bg, Some(c.bg_card));
                assert_eq!(title_style().fg, Some(c.accent));
                for c in [c, c.terminal(TerminalColor::Indexed)] {
                    let check = |fg, bg| {
                        let (a, b) = (luma(fg), luma(bg));
                        assert!(
                            (a.max(b) + 0.05) / (a.min(b) + 0.05) >= 4.5,
                            "{palette:?} {fg:?} {bg:?}"
                        );
                    };
                    for bg in [
                        c.bg_canvas,
                        c.bg_card,
                        c.bg_card_inner,
                        c.bg_sidebar,
                        c.bg_active_tint,
                    ] {
                        for fg in [
                            c.text_primary,
                            c.text_secondary,
                            c.text_muted,
                            c.accent,
                            c.success,
                            c.warning,
                            c.danger,
                            c.info,
                            c.download,
                            c.upload,
                        ] {
                            check(fg, bg);
                        }
                    }
                    for bg in [c.accent, c.success, c.warning, c.danger] {
                        check(c.text_on_accent, bg);
                    }
                }
            });
            assert_eq!(colors(), initial);
        }
    }
}
