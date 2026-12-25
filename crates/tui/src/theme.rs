//! 统一语义配色与指标格式化工具（适配深色与浅色终端）。

use cordtui_domain::LogLevel;
use ratatui::style::{Color, Modifier, Style};

/// 顶栏背景与基础强调色。
pub const ACCENT: Color = Color::Cyan;
pub const ACCENT_ALT: Color = Color::Blue;
pub const SUCCESS: Color = Color::Green;
pub const WARNING: Color = Color::Yellow;
pub const DANGER: Color = Color::Red;
pub const MUTED: Color = Color::DarkGray;
pub const SURFACE_TEXT: Color = Color::White;

pub fn title_style() -> Style {
    Style::default().fg(ACCENT).add_modifier(Modifier::BOLD)
}

pub fn active_tab_style() -> Style {
    Style::default()
        .fg(Color::Black)
        .bg(ACCENT)
        .add_modifier(Modifier::BOLD)
}

pub fn inactive_tab_style() -> Style {
    Style::default().fg(Color::Gray)
}

pub fn badge_style(bg: Color) -> Style {
    Style::default()
        .fg(Color::Black)
        .bg(bg)
        .add_modifier(Modifier::BOLD)
}

pub fn focused_border_style() -> Style {
    Style::default().fg(ACCENT)
}

pub fn unfocused_border_style() -> Style {
    Style::default().fg(MUTED)
}

pub fn selected_row_style(focused: bool) -> Style {
    if focused {
        Style::default()
            .fg(Color::Black)
            .bg(ACCENT)
            .add_modifier(Modifier::BOLD)
    } else {
        Style::default()
            .fg(SURFACE_TEXT)
            .bg(Color::DarkGray)
            .add_modifier(Modifier::BOLD)
    }
}

pub fn muted_style() -> Style {
    Style::default().fg(MUTED)
}

pub fn status_error_style() -> Style {
    Style::default().fg(DANGER).add_modifier(Modifier::BOLD)
}

pub fn status_warn_style() -> Style {
    Style::default().fg(WARNING).add_modifier(Modifier::BOLD)
}

pub fn status_ok_style() -> Style {
    Style::default().fg(SUCCESS)
}

/// 延迟分级配色：<150ms 绿，150..=400ms 黄，>400ms 或超时红。
pub fn delay_style(delay_ms: Option<u32>, alive: bool) -> Style {
    if !alive {
        return Style::default().fg(DANGER);
    }
    match delay_ms {
        None | Some(0) => Style::default().fg(MUTED),
        Some(ms) if ms < 150 => Style::default().fg(SUCCESS),
        Some(ms) if ms <= 400 => Style::default().fg(WARNING),
        Some(_) => Style::default().fg(DANGER),
    }
}

pub fn log_level_style(level: LogLevel) -> Style {
    match level {
        LogLevel::Debug => Style::default().fg(MUTED),
        LogLevel::Info => Style::default().fg(ACCENT),
        LogLevel::Warning => Style::default().fg(WARNING),
        LogLevel::Error => Style::default().fg(DANGER).add_modifier(Modifier::BOLD),
        LogLevel::Silent => Style::default().fg(MUTED),
    }
}

/// 将字节数格式化为人类可读单位（B / KiB / MiB / GiB / TiB）。
pub fn format_bytes(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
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

pub fn format_delay(delay_ms: Option<u32>, alive: bool) -> String {
    if !alive {
        return "timeout".into();
    }
    match delay_ms {
        Some(ms) if ms > 0 => format!("{ms}ms"),
        _ => "--".into(),
    }
}
