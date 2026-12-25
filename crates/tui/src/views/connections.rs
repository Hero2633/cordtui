//! 页面 4：实时连接列表（Connections）。
//! 展示活跃连接、实时速率、排序/过滤/暂停状态，支持点击选中与单条/全量断开。

use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Paragraph};

use crate::hit_map::{HitMap, MouseTarget, ScrollRegion};
use crate::state::AppState;
use crate::theme;
use crate::views::compute_scroll_offset;

pub fn render(frame: &mut Frame<'_>, area: Rect, state: &mut AppState, hit_map: &mut HitMap) {
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(1), Constraint::Min(3)])
        .split(area);

    render_summary_bar(frame, chunks[0], state);

    let rows = state.connections.visible_rows();
    let total = rows.len();
    let block = Block::default()
        .title(format!(" Connections ({total}) "))
        .borders(Borders::ALL)
        .border_style(theme::focused_border_style());
    let inner = block.inner(chunks[1]);
    frame.render_widget(block, chunks[1]);
    hit_map.register(inner, MouseTarget::ScrollArea(ScrollRegion::Connections));

    if inner.height < 2 {
        return;
    }

    let header_rect = Rect::new(inner.x, inner.y, inner.width, 1);
    let header = format!(
        " {:<28} {:<5} {:<16} {:<18} {:>9} {:>9} {:>10} {}",
        "HOST", "NET", "RULE", "CHAIN", "DOWN", "UP", "RATE", "PROCESS"
    );
    frame.render_widget(
        Paragraph::new(Span::styled(header, theme::muted_style())),
        header_rect,
    );

    let body_area = Rect::new(inner.x, inner.y + 1, inner.width, inner.height - 1);
    let height = usize::from(body_area.height);
    if rows.is_empty() {
        frame.render_widget(
            Paragraph::new(Span::styled(" No active connections", theme::muted_style())),
            body_area,
        );
        return;
    }

    let selected = state.connections.selected.min(total - 1);
    let scroll = compute_scroll_offset(selected, state.connections.scroll, height, total);
    let rendered_rows: Vec<(usize, String)> = rows
        .into_iter()
        .enumerate()
        .skip(scroll)
        .take(height)
        .map(|(abs_idx, conn)| {
            let target = if conn.host.is_empty() {
                format!("{}:{}", conn.destination_ip, conn.destination_port)
            } else if conn.destination_port.is_empty() {
                conn.host.clone()
            } else {
                format!("{}:{}", conn.host, conn.destination_port)
            };
            let chain = conn.chains.first().map(String::as_str).unwrap_or("-");
            let rate = state.connections.rates.get(&conn.id).copied().unwrap_or(0);
            let proc_name = conn.process.as_deref().unwrap_or("-");
            let text = format!(
                " {:<28} {:<5} {:<16} {:<18} {:>9} {:>9} {:>10} {}",
                truncate(&target, 28),
                truncate(&conn.network, 5),
                truncate(&conn.rule, 16),
                truncate(chain, 18),
                theme::format_bytes(conn.download_bytes),
                theme::format_bytes(conn.upload_bytes),
                theme::format_rate(rate),
                proc_name
            );
            (abs_idx, text)
        })
        .collect();
    state.connections.scroll = scroll;

    for (row_idx, (abs_idx, text)) in rendered_rows.into_iter().enumerate() {
        let row_rect = Rect::new(
            body_area.x,
            body_area.y + row_idx as u16,
            body_area.width,
            1,
        );
        let style = if abs_idx == selected {
            theme::selected_row_style(true)
        } else {
            Style::default()
        };
        frame.render_widget(Paragraph::new(Span::styled(text, style)), row_rect);
        hit_map.register(row_rect, MouseTarget::ConnectionRow(abs_idx));
    }
}

fn render_summary_bar(frame: &mut Frame<'_>, area: Rect, state: &AppState) {
    let mut spans = vec![
        Span::styled(" Total Down: ", theme::muted_style()),
        Span::raw(theme::format_bytes(
            state.connections.snapshot.download_total,
        )),
        Span::styled("  Total Up: ", theme::muted_style()),
        Span::raw(theme::format_bytes(state.connections.snapshot.upload_total)),
        Span::styled("  Sort: ", theme::muted_style()),
        Span::styled(
            format!("{:?}", state.connections.sort),
            Style::default().fg(theme::ACCENT),
        ),
    ];
    if state.connections.paused {
        spans.push(Span::styled("  [PAUSED]", theme::status_warn_style()));
    }
    if state.connections.searching {
        spans.push(Span::styled(
            format!("  Filter: /{}_", state.connections.search_query),
            Style::default()
                .fg(theme::ACCENT)
                .add_modifier(Modifier::BOLD),
        ));
    } else if !state.connections.search_query.is_empty() {
        spans.push(Span::styled(
            format!("  Filter: /{}", state.connections.search_query),
            Style::default().fg(theme::WARNING),
        ));
    }
    frame.render_widget(Paragraph::new(Line::from(spans)), area);
}

fn truncate(s: &str, max_chars: usize) -> String {
    let count = s.chars().count();
    if count <= max_chars {
        s.to_owned()
    } else if max_chars > 1 {
        let prefix: String = s.chars().take(max_chars - 1).collect();
        format!("{prefix}…")
    } else {
        s.chars().take(max_chars).collect()
    }
}
