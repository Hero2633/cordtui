//! FlClash 桌面暗色版（暖碳黑 + 琥珀橙）TrueColor 分层主题与终端排版/格式化工具。

use cordtui_domain::{LogLevel, UiLanguage};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Borders, Padding};

/// 侧边栏深底 `#161514`
pub const BG_SIDEBAR: Color = Color::Rgb(22, 21, 20);
/// 主画布底色 `#1C1B1A`
pub const BG_CANVAS: Color = Color::Rgb(28, 27, 26);
/// 浮起卡片底 `#252321`
pub const BG_CARD: Color = Color::Rgb(37, 35, 33);
/// 内嵌微卡底 `#2D2A27`
pub const BG_CARD_INNER: Color = Color::Rgb(45, 42, 39);
/// 选中/高亮暖橙底 `#32271C`
pub const BG_ACTIVE_TINT: Color = Color::Rgb(50, 39, 28);
/// 悬浮弹窗底 `#2A2724`
pub const BG_MODAL: Color = Color::Rgb(42, 39, 36);

/// 极低对比度柔和圆角细边框 `#3A3531`
pub const BORDER_SUBTLE: Color = Color::Rgb(58, 53, 49);
/// 焦点柔和暖橙边框
pub const BORDER_FOCUS: Color = Color::Rgb(165, 110, 52);

/// 主强调色：暖琥珀橙 `#F09A3E`
pub const ACCENT: Color = Color::Rgb(240, 154, 62);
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
pub const TEXT_SECONDARY: Color = Color::Rgb(168, 162, 155);
pub const TEXT_MUTED: Color = Color::Rgb(120, 114, 108);
pub const TEXT_ON_ACCENT: Color = Color::Rgb(22, 21, 20);

pub fn canvas_style() -> Style {
    Style::default().fg(TEXT_PRIMARY).bg(BG_CANVAS)
}

pub fn sidebar_style() -> Style {
    Style::default().fg(TEXT_PRIMARY).bg(BG_SIDEBAR)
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

pub fn focused_border_style() -> Style {
    Style::default().fg(BORDER_FOCUS)
}

pub fn unfocused_border_style() -> Style {
    Style::default().fg(BORDER_SUBTLE)
}

/// 标准浮起圆角卡片容器（带水平内边距与低对比度圆角细边框）。
pub fn card_block(focused: bool) -> Block<'static> {
    Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(if focused {
            focused_border_style()
        } else {
            unfocused_border_style()
        })
        .style(card_style())
        .padding(Padding::horizontal(1))
}

/// 带标题的圆角卡片容器。
pub fn titled_card_block(title: impl Into<String>, focused: bool) -> Block<'static> {
    card_block(focused).title(Span::styled(
        format!(" {} ", title.into()),
        Style::default()
            .fg(if focused { ACCENT } else { TEXT_SECONDARY })
            .add_modifier(Modifier::BOLD),
    ))
}

/// 内嵌微卡片容器（用于 2x2 服务探针、策略组快捷卡、节点卡片等）。
pub fn inner_card_block(active: bool, focused: bool) -> Block<'static> {
    let bg = if active {
        BG_ACTIVE_TINT
    } else {
        BG_CARD_INNER
    };
    let border = if focused {
        ACCENT
    } else if active {
        BORDER_FOCUS
    } else {
        BORDER_SUBTLE
    };
    Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(border))
        .style(Style::default().fg(TEXT_PRIMARY).bg(bg))
        .padding(Padding::horizontal(1))
}

/// 悬浮弹窗圆角容器。
pub fn modal_block(title: impl Into<String>, border_color: Color) -> Block<'static> {
    Block::default()
        .title(Span::styled(
            format!(" {} ", title.into()),
            Style::default()
                .fg(border_color)
                .add_modifier(Modifier::BOLD),
        ))
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(border_color))
        .style(modal_style())
        .padding(Padding::horizontal(1))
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

/// 选中列表行（暖橙底色，配合行首 `▌` 暖琥珀橙指示条使用）。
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

/// 生成 FlClash 风格精致开关胶囊。
pub fn toggle_pill_span(enabled: bool) -> Span<'static> {
    if enabled {
        Span::styled(" ON ● ", pill_accent_style())
    } else {
        Span::styled(" ● OFF ", Style::default().fg(TEXT_MUTED).bg(BG_CARD_INNER))
    }
}

/// 单色细进度条（使用 Unicode `━` 呈现流畅暗轨道）。
pub fn progress_bar_line(ratio: f64, width: usize, fill_color: Color) -> Line<'static> {
    if width == 0 {
        return Line::default();
    }
    let clamped = ratio.clamp(0.0, 1.0);
    let filled = ((clamped * width as f64).round() as usize).min(width);
    let empty = width.saturating_sub(filled);
    Line::from(vec![
        Span::styled("━".repeat(filled), Style::default().fg(fill_color)),
        Span::styled("━".repeat(empty), Style::default().fg(BORDER_SUBTLE)),
    ])
}

/// 双色细进度条（用于内存信息卡区分内核内存与应用内存）。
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
        Span::styled("━".repeat(fill_a), Style::default().fg(color_a)),
        Span::styled("━".repeat(fill_b), Style::default().fg(color_b)),
        Span::styled("━".repeat(empty), Style::default().fg(BORDER_SUBTLE)),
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

/// 紧凑字节格式化（无空格单字母单位，如 `512B` / `9.0M` / `37.4M` / `1.2G`），
/// 适用于卡片窄列与双色图例等空间受限位置，避免数字和单位被截断。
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
        Some(ms) if ms > 0 => format!("{ms}ms"),
        _ => "--".into(),
    }
}

pub fn format_duration_hms(total_secs: u64) -> String {
    let hours = total_secs / 3600;
    let mins = (total_secs % 3600) / 60;
    let secs = total_secs % 60;
    format!("{hours:02}:{mins:02}:{secs:02}")
}

/// 计算单字符的终端近似显示列宽（兼顾中文 CJK 全角字符与 Emoji 宽字符，零外部依赖）。
pub fn char_display_width(ch: char) -> usize {
    let cp = ch as u32;
    if ch.is_ascii() {
        return if cp < 0x20 || cp == 0x7F { 0 } else { 1 };
    }
    // 组合音标、零宽连接符与变体选择符
    if matches!(
        cp,
        0x0300..=0x036F | 0x1AB0..=0x1AFF | 0x1DC0..=0x1DFF | 0x200B..=0x200F | 0xFE00..=0xFE0F
    ) {
        return 0;
    }
    // CJK 统一表意文字、全角标点、假名、韩文与常见 Emoji 区块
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

/// 按终端显示列宽安全截断字符串并附加省略号 `…`，避免宽字符越界破坏圆角卡片边框。
pub fn truncate_display(text: &str, max_cols: usize) -> String {
    if max_cols == 0 {
        return String::new();
    }
    if display_width(text) <= max_cols {
        return text.to_owned();
    }
    if max_cols == 1 {
        return "…".into();
    }
    let budget = max_cols - 1;
    let mut out = String::new();
    let mut used = 0usize;
    for ch in text.chars() {
        let w = char_display_width(ch);
        if used + w > budget {
            break;
        }
        out.push(ch);
        used += w;
    }
    out.push('…');
    out
}

/// 按终端显示列宽左对齐填充空格，避免中文全角字符按 `char` 计数导致表头/列偏移。
pub fn pad_left_display(text: &str, width: usize) -> String {
    let clipped = truncate_display(text, width);
    let pad = width.saturating_sub(display_width(&clipped));
    if pad == 0 {
        clipped
    } else {
        format!("{clipped}{}", " ".repeat(pad))
    }
}

/// 按终端显示列宽右对齐填充空格（适用于速率/流量/数字列）。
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
            return format!("{scheme}://{host}/…");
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
        // Linux 常见页大小 4096 字节（无 unsafe、无 libc 依赖的近似估算）。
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
    fn display_width_and_truncate_handle_cjk_and_flags() {
        assert_eq!(display_width("仪表盘"), 6);
        assert_eq!(display_width("Dashboard"), 9);
        assert_eq!(display_width("🇰🇷 203.0.113.42"), 15);
        assert_eq!(truncate_display("仪表盘测试名称", 7), "仪表盘…");
        assert_eq!(truncate_display("short", 10), "short");
        assert_eq!(display_width(&pad_left_display("目标地址", 28)), 28);
        assert_eq!(display_width(&pad_right_display("下载", 9)), 9);
        assert_eq!(display_width(&pad_left_display("HOST", 28)), 28);
    }

    #[test]
    fn redact_source_url_strips_secret_query_and_path() {
        assert_eq!(
            redact_source_url("https://sub.example.com/api/v1/client?token=secret123"),
            "https://sub.example.com/…"
        );
    }

    #[test]
    fn format_duration_hms_formats_correctly() {
        assert_eq!(format_duration_hms(0), "00:00:00");
        assert_eq!(format_duration_hms(3661), "01:01:01");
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
}
