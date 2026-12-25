//! FlClash 暖碳黑 + 琥珀橙无硬边框纯色块主题、零错位单宽图标表与终端排版工具。

use cordtui_domain::{LogLevel, UiLanguage};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Padding};

/// 侧边栏深底 `#0D0D0E`（最深静谧锚点）
pub const BG_SIDEBAR: Color = Color::Rgb(13, 13, 14);
/// 主画布底色 `#131314`
pub const BG_CANVAS: Color = Color::Rgb(19, 19, 20);
/// 卡片内部行间微分隔色带 `#1A1918`（比卡片略暗、比画布略亮，零线框字符却清晰分出每一行）
pub const BG_DIVIDER: Color = Color::Rgb(26, 25, 24);
/// 浮起卡片底 `#23211F`（相对画布抬高 +16，清晰浮起）
pub const BG_CARD: Color = Color::Rgb(35, 33, 31);
/// 内嵌微卡底 `#322F2B`（相对卡片再抬高 +15）
pub const BG_CARD_INNER: Color = Color::Rgb(50, 47, 43);
/// 选中/高亮暖橙底 `#402E1B`（更通透温暖的琥珀橙选中态）
pub const BG_ACTIVE_TINT: Color = Color::Rgb(64, 46, 27);
/// 悬浮弹窗底 `#2A2724`
pub const BG_MODAL: Color = Color::Rgb(42, 39, 36);
/// 进度条未填充暗轨道 `#3A3632`
pub const BG_TRACK: Color = Color::Rgb(58, 54, 50);

/// 极低对比度辅助基线色 `#3A3632`（用于 Braille 画布空态基准线）
pub const BORDER_SUBTLE: Color = Color::Rgb(58, 54, 50);

/// 主强调色：暖琥珀橙 `#F09A3E`
pub const ACCENT: Color = Color::Rgb(240, 154, 62);
/// 柔和琥珀橙徽章底色 `#4E371F`
pub const ACCENT_SOFT: Color = Color::Rgb(78, 55, 31);
/// 语义成功色 `#4ADE80`
pub const SUCCESS: Color = Color::Rgb(74, 222, 128);
/// 语义告警色 `#FACC15`
pub const WARNING: Color = Color::Rgb(250, 204, 21);
/// 语义危险色 `#F87171`
pub const DANGER: Color = Color::Rgb(248, 113, 113);
/// 语义信息色 `#60A5FA`
pub const INFO: Color = Color::Rgb(96, 165, 250);

/// 文字层级
pub const TEXT_PRIMARY: Color = Color::Rgb(243, 239, 234);
pub const TEXT_SECONDARY: Color = Color::Rgb(182, 176, 168);
pub const TEXT_MUTED: Color = Color::Rgb(130, 124, 117);
pub const TEXT_ON_ACCENT: Color = Color::Rgb(13, 13, 14);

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
    Style::default().fg(TEXT_PRIMARY).bg(BG_CANVAS)
}

pub fn sidebar_style() -> Style {
    Style::default().fg(TEXT_PRIMARY).bg(BG_SIDEBAR)
}

/// 卡片内部行间微分隔色带样式。
pub fn divider_style() -> Style {
    Style::default().bg(BG_DIVIDER)
}

/// 底部栏锚定样式（使用 `BG_SIDEBAR` 深色底托住整屏）。
pub fn footer_style() -> Style {
    Style::default().fg(TEXT_SECONDARY).bg(BG_SIDEBAR)
}

pub fn card_style() -> Style {
    Style::default().fg(TEXT_PRIMARY).bg(BG_CARD)
}

pub fn inner_card_style() -> Style {
    Style::default().fg(TEXT_PRIMARY).bg(BG_CARD_INNER)
}

pub fn active_tint_style() -> Style {
    Style::default().fg(TEXT_PRIMARY).bg(BG_ACTIVE_TINT)
}

pub fn modal_style() -> Style {
    Style::default().fg(TEXT_PRIMARY).bg(BG_MODAL)
}

pub fn title_style() -> Style {
    Style::default().fg(ACCENT).add_modifier(Modifier::BOLD)
}

pub fn heading_style() -> Style {
    Style::default()
        .fg(TEXT_PRIMARY)
        .add_modifier(Modifier::BOLD)
}

pub fn primary_text_style() -> Style {
    Style::default().fg(TEXT_PRIMARY)
}

pub fn secondary_text_style() -> Style {
    Style::default().fg(TEXT_SECONDARY)
}

pub fn muted_style() -> Style {
    Style::default().fg(TEXT_MUTED)
}

/// 无硬边框纯色块浮起卡片容器（依靠与 `BG_CANVAS` 的明确色差浮起）。
pub fn card_block() -> Block<'static> {
    Block::default()
        .style(card_style())
        .padding(Padding::horizontal(1))
}

/// 无边框内嵌微卡容器（用于 2x2 服务探针、策略组快捷卡、节点卡片等）。
pub fn inner_card_block(active: bool) -> Block<'static> {
    let bg = if active {
        BG_ACTIVE_TINT
    } else {
        BG_CARD_INNER
    };
    Block::default()
        .style(Style::default().fg(TEXT_PRIMARY).bg(bg))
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
    Span::styled(" ", Style::default().bg(ACCENT))
}

/// 左侧 1 列柔和焦距竖条（用于键盘光标但非生效项）。
pub fn soft_bar_span() -> Span<'static> {
    Span::styled(" ", Style::default().bg(ACCENT_SOFT))
}

/// 胶囊按钮样式。
pub fn pill_accent_style() -> Style {
    Style::default()
        .fg(TEXT_ON_ACCENT)
        .bg(ACCENT)
        .add_modifier(Modifier::BOLD)
}

pub fn pill_subtle_style() -> Style {
    Style::default().fg(TEXT_SECONDARY).bg(BG_CARD_INNER)
}

pub fn pill_active_tint_style() -> Style {
    Style::default()
        .fg(ACCENT)
        .bg(BG_ACTIVE_TINT)
        .add_modifier(Modifier::BOLD)
}

pub fn pill_soft_accent_style() -> Style {
    Style::default()
        .fg(ACCENT)
        .bg(ACCENT_SOFT)
        .add_modifier(Modifier::BOLD)
}

pub fn pill_badge_style(fg: Color, bg: Color) -> Style {
    Style::default().fg(fg).bg(bg).add_modifier(Modifier::BOLD)
}

pub fn status_ok_style() -> Style {
    Style::default().fg(SUCCESS)
}

pub fn status_warn_style() -> Style {
    Style::default().fg(WARNING).add_modifier(Modifier::BOLD)
}

pub fn status_error_style() -> Style {
    Style::default().fg(DANGER).add_modifier(Modifier::BOLD)
}

pub fn status_info_style() -> Style {
    Style::default().fg(INFO)
}

/// 选中列表行（暖橙底色）。
pub fn selected_row_style(focused: bool) -> Style {
    if focused {
        Style::default()
            .fg(TEXT_PRIMARY)
            .bg(BG_ACTIVE_TINT)
            .add_modifier(Modifier::BOLD)
    } else {
        Style::default().fg(TEXT_SECONDARY).bg(BG_CARD_INNER)
    }
}

/// 对称纯文字开关胶囊：`[  ON  ]` / `[  OFF ]`（零模糊宽字符）。
pub fn toggle_pill_span(enabled: bool) -> Span<'static> {
    if enabled {
        Span::styled("[  ON  ]", pill_accent_style())
    } else {
        Span::styled(
            "[  OFF ]",
            Style::default().fg(TEXT_MUTED).bg(BG_CARD_INNER),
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
        Span::styled(" ".repeat(empty), Style::default().bg(BG_TRACK)),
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
        Span::styled(" ".repeat(empty), Style::default().bg(BG_TRACK)),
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
        Span::styled(" ".repeat(empty), Style::default().bg(BG_TRACK)),
    ])
}

/// 延迟分级配色：<150ms 绿，150..=400ms 黄，>400ms 或超时红。
pub fn delay_style(delay_ms: Option<u32>, alive: bool) -> Style {
    if !alive {
        return Style::default().fg(DANGER);
    }
    match delay_ms {
        None | Some(0) => Style::default().fg(TEXT_MUTED),
        Some(ms) if ms < 150 => Style::default().fg(SUCCESS),
        Some(ms) if ms <= 400 => Style::default().fg(WARNING),
        Some(_) => Style::default().fg(DANGER),
    }
}

pub fn log_level_style(level: LogLevel) -> Style {
    match level {
        LogLevel::Debug => Style::default().fg(TEXT_MUTED),
        LogLevel::Info => Style::default().fg(INFO),
        LogLevel::Warning => Style::default().fg(WARNING),
        LogLevel::Error => Style::default().fg(DANGER).add_modifier(Modifier::BOLD),
        LogLevel::Silent => Style::default().fg(TEXT_MUTED),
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

/// 在 Linux 上零依赖读取 `/proc/self/statm` 计算 TUI 进程自身常驻内存（RSS 字节）。
pub fn read_self_rss_bytes() -> u64 {
    #[cfg(target_os = "linux")]
    {
        let Ok(content) = std::fs::read_to_string("/proc/self/statm") else {
            return 0;
        };
        let Some(resident_pages) = content
            .split_whitespace()
            .nth(1)
            .and_then(|v| v.parse::<u64>().ok())
        else {
            return 0;
        };
        resident_pages.saturating_mul(4096)
    }
    #[cfg(not(target_os = "linux"))]
    {
        0
    }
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
    fn dark_surface_luminance_ladder_is_strictly_ascending_with_clear_card_pop() {
        fn rgb_luma(color: Color) -> f64 {
            match color {
                Color::Rgb(r, g, b) => {
                    0.2126 * f64::from(r) + 0.7152 * f64::from(g) + 0.0722 * f64::from(b)
                }
                other => panic!("expected Color::Rgb, got {other:?}"),
            }
        }
        let sidebar = rgb_luma(BG_SIDEBAR);
        let canvas = rgb_luma(BG_CANVAS);
        let divider = rgb_luma(BG_DIVIDER);
        let card = rgb_luma(BG_CARD);
        let inner = rgb_luma(BG_CARD_INNER);
        assert!(
            sidebar < canvas,
            "BG_SIDEBAR ({sidebar}) < BG_CANVAS ({canvas})"
        );
        assert!(
            canvas < divider,
            "BG_CANVAS ({canvas}) < BG_DIVIDER ({divider})"
        );
        assert!(divider < card, "BG_DIVIDER ({divider}) < BG_CARD ({card})");
        assert!(card < inner, "BG_CARD ({card}) < BG_CARD_INNER ({inner})");
        assert!(
            card - canvas >= 12.0,
            "BG_CARD must pop clearly above BG_CANVAS (delta = {})",
            card - canvas
        );
    }
}
