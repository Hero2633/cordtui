//! 页面 1：概览仪表盘（Overview）。
//! 展示实时上下行速率 Sparkline、累计流量、内存占用与 Mode / TUN 快捷切换。

use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Paragraph, Sparkline};

use crate::hit_map::{HitMap, MouseTarget};
use crate::state::AppState;
use crate::theme;

pub fn render(frame: &mut Frame<'_>, area: Rect, state: &mut AppState, hit_map: &mut HitMap) {
    let rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(9), Constraint::Min(6)])
        .split(area);

    let top_cols = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(50), Constraint::Percentage(50)])
        .split(rows[0]);

    render_control_card(frame, top_cols[0], state, hit_map);
    render_metrics_card(frame, top_cols[1], state);

    let spark_cols = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(50), Constraint::Percentage(50)])
        .split(rows[1]);

    render_sparkline(
        frame,
        spark_cols[0],
        &format!(
            " Download Rate ({}) ",
            theme::format_rate(state.overview.current_traffic.down_bytes_per_sec)
        ),
        &state.overview.down_series(),
        theme::SUCCESS,
    );
    render_sparkline(
        frame,
        spark_cols[1],
        &format!(
            " Upload Rate ({}) ",
            theme::format_rate(state.overview.current_traffic.up_bytes_per_sec)
        ),
        &state.overview.up_series(),
        theme::ACCENT,
    );
}

fn render_control_card(frame: &mut Frame<'_>, area: Rect, state: &AppState, hit_map: &mut HitMap) {
    let block = Block::default()
        .title(" Core & Quick Controls ")
        .borders(Borders::ALL)
        .border_style(theme::focused_border_style());
    let inner = block.inner(area);
    frame.render_widget(block, area);

    if inner.height == 0 || inner.width == 0 {
        return;
    }

    let active_profile = state
        .profiles
        .entries
        .iter()
        .find(|p| p.active)
        .map(|p| p.name.as_str())
        .unwrap_or("none");

    let lines = vec![
        Line::from(vec![
            Span::styled("Core:     ", theme::muted_style()),
            Span::raw(if state.core_version.version.is_empty() {
                "disconnected".to_owned()
            } else {
                format!(
                    "{}{}",
                    state.core_version.version,
                    if state.core_version.meta {
                        " (meta)"
                    } else {
                        ""
                    }
                )
            }),
        ]),
        Line::from(vec![
            Span::styled("Profile:  ", theme::muted_style()),
            Span::raw(active_profile),
        ]),
        Line::from(vec![
            Span::styled("Ports:    ", theme::muted_style()),
            Span::raw(format!(
                "mixed={}  allow-lan={}  ipv6={}",
                state.general.mixed_port, state.general.allow_lan, state.general.ipv6
            )),
        ]),
        Line::from(vec![
            Span::styled("Groups:   ", theme::muted_style()),
            Span::raw(format!(
                "{} groups / {} nodes",
                state.proxies.catalog.groups.len(),
                state.proxies.catalog.nodes.len()
            )),
        ]),
    ];

    let body_rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Min(3), Constraint::Length(1)])
        .split(inner);

    frame.render_widget(Paragraph::new(lines), body_rows[0]);

    // 快捷按钮行：支持点击切换 Mode 与 TUN
    let btn_row = body_rows[1];
    let mode_text = format!(" [m] Mode: {} ", state.general.mode.as_str().to_uppercase());
    let tun_text = format!(
        " [T] TUN: {} ",
        if state.general.tun.enable {
            "ON"
        } else {
            "OFF"
        }
    );
    let mode_w = (mode_text.chars().count() as u16).min(btn_row.width);
    let mode_rect = Rect::new(btn_row.x, btn_row.y, mode_w, 1);
    frame.render_widget(
        Paragraph::new(Span::styled(mode_text, theme::badge_style(theme::ACCENT))),
        mode_rect,
    );
    hit_map.register(mode_rect, MouseTarget::OverviewModeToggle);

    let tun_x = btn_row.x.saturating_add(mode_w).saturating_add(1);
    if tun_x < btn_row.x.saturating_add(btn_row.width) {
        let avail = btn_row.x.saturating_add(btn_row.width) - tun_x;
        let tun_w = (tun_text.chars().count() as u16).min(avail);
        let tun_rect = Rect::new(tun_x, btn_row.y, tun_w, 1);
        let bg = if state.general.tun.enable {
            theme::SUCCESS
        } else {
            Color::DarkGray
        };
        frame.render_widget(
            Paragraph::new(Span::styled(tun_text, theme::badge_style(bg))),
            tun_rect,
        );
        hit_map.register(tun_rect, MouseTarget::OverviewTunToggle);
    }
}

fn render_metrics_card(frame: &mut Frame<'_>, area: Rect, state: &AppState) {
    let block = Block::default()
        .title(" Traffic & Memory ")
        .borders(Borders::ALL)
        .border_style(theme::unfocused_border_style());
    let inner = block.inner(area);
    frame.render_widget(block, area);

    let total_down = state
        .connections
        .snapshot
        .download_total
        .max(state.overview.session_download_total);
    let total_up = state
        .connections
        .snapshot
        .upload_total
        .max(state.overview.session_upload_total);

    let mem_used = theme::format_bytes(state.overview.current_memory.in_use_bytes);
    let mem_limit = if state.overview.current_memory.os_limit_bytes > 0 {
        format!(
            " / {}",
            theme::format_bytes(state.overview.current_memory.os_limit_bytes)
        )
    } else {
        String::new()
    };

    let lines = vec![
        Line::from(vec![
            Span::styled("Down Speed:  ", theme::muted_style()),
            Span::styled(
                theme::format_rate(state.overview.current_traffic.down_bytes_per_sec),
                Style::default()
                    .fg(theme::SUCCESS)
                    .add_modifier(Modifier::BOLD),
            ),
        ]),
        Line::from(vec![
            Span::styled("Up Speed:    ", theme::muted_style()),
            Span::styled(
                theme::format_rate(state.overview.current_traffic.up_bytes_per_sec),
                Style::default()
                    .fg(theme::ACCENT)
                    .add_modifier(Modifier::BOLD),
            ),
        ]),
        Line::from(vec![
            Span::styled("Total Down:  ", theme::muted_style()),
            Span::raw(theme::format_bytes(total_down)),
        ]),
        Line::from(vec![
            Span::styled("Total Up:    ", theme::muted_style()),
            Span::raw(theme::format_bytes(total_up)),
        ]),
        Line::from(vec![
            Span::styled("Memory:      ", theme::muted_style()),
            Span::raw(format!("{mem_used}{mem_limit}")),
        ]),
        Line::from(vec![
            Span::styled("Connections: ", theme::muted_style()),
            Span::raw(state.connections.snapshot.connections.len().to_string()),
        ]),
    ];

    frame.render_widget(Paragraph::new(lines), inner);
}

fn render_sparkline(frame: &mut Frame<'_>, area: Rect, title: &str, data: &[u64], color: Color) {
    let block = Block::default()
        .title(title)
        .borders(Borders::ALL)
        .border_style(theme::unfocused_border_style());
    let sparkline = Sparkline::default()
        .block(block)
        .data(data)
        .style(Style::default().fg(color));
    frame.render_widget(sparkline, area);
}
