//! 页面 4：实时连接列表（Connections — 无竖线现代暗卡表格）。
//! 保持严格按需订阅（进入开、切离立即取消），支持单击选中、过滤、排序、暂停与单条/全量断开。

use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;

use crate::hit_map::{HitMap, MouseTarget, ScrollRegion};
use crate::i18n::{self, t};
use crate::state::AppState;
use crate::theme;
use crate::views::compute_scroll_offset;

pub fn render(frame: &mut Frame<'_>, area: Rect, state: &mut AppState, hit_map: &mut HitMap) {
    if area.height < 3 || area.width < 10 {
        return;
    }

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(1), Constraint::Min(2)])
        .split(area);

    render_summary_bar(frame, chunks[0], state);

    let lang = state.language;
    let rows = state.connections.visible_rows();
    let total = rows.len();

    let block = theme::card_block(false);
    let inner = block.inner(chunks[1]);
    frame.render_widget(block, chunks[1]);
    hit_map.register(inner, MouseTarget::ScrollArea(ScrollRegion::Connections));

    if inner.height < 2 || inner.width < 8 {
        return;
    }

    // 无竖线清爽列头（按终端显示宽度补齐，确保中英文表头与数据列严丝合缝）
    let header_rect = Rect::new(inner.x, inner.y, inner.width, 1);
    let header = format!(
        "  {} {} {} {} {} {} {} {}",
        theme::pad_left_display(t(lang, "目标地址", "HOST"), 28),
        theme::pad_left_display(t(lang, "协议", "NET"), 5),
        theme::pad_left_display(t(lang, "命中规则", "RULE"), 15),
        theme::pad_left_display(t(lang, "出口链", "CHAIN"), 16),
        theme::pad_right_display(t(lang, "下载", "DOWN"), 9),
        theme::pad_right_display(t(lang, "上传", "UP"), 9),
        theme::pad_right_display(t(lang, "速率", "RATE"), 10),
        t(lang, "进程", "PROCESS")
    );
    frame.render_widget(
        Paragraph::new(Span::styled(
            theme::truncate_display(&header, usize::from(inner.width)),
            theme::muted_style(),
        ))
        .style(theme::card_style()),
        header_rect,
    );

    let body_area = Rect::new(inner.x, inner.y + 1, inner.width, inner.height - 1);
    let height = usize::from(body_area.height);
    if rows.is_empty() {
        frame.render_widget(
            Paragraph::new(Span::styled(
                t(lang, "  当前暂无活跃连接", "  No active connections"),
                theme::muted_style(),
            ))
            .style(theme::card_style()),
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
                "{} {} {} {} {} {} {} {}",
                theme::pad_left_display(&target, 28),
                theme::pad_left_display(&conn.network.to_ascii_uppercase(), 5),
                theme::pad_left_display(&conn.rule, 15),
                theme::pad_left_display(chain, 16),
                theme::pad_right_display(&theme::format_bytes(conn.download_bytes), 9),
                theme::pad_right_display(&theme::format_bytes(conn.upload_bytes), 9),
                theme::pad_right_display(&theme::format_rate(rate), 10),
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
        let is_sel = abs_idx == selected;
        let line = if is_sel {
            Line::from(vec![
                Span::styled(
                    "▌ ",
                    Style::default().fg(theme::ACCENT).bg(theme::BG_ACTIVE_TINT),
                ),
                Span::styled(
                    theme::truncate_display(&text, usize::from(body_area.width.saturating_sub(2))),
                    theme::selected_row_style(true),
                ),
            ])
        } else {
            Line::from(Span::styled(
                format!(
                    "  {}",
                    theme::truncate_display(&text, usize::from(body_area.width.saturating_sub(2)))
                ),
                theme::primary_text_style(),
            ))
        };
        let row_bg = if is_sel {
            theme::active_tint_style()
        } else {
            theme::card_style()
        };
        frame.render_widget(Paragraph::new(line).style(row_bg), row_rect);
        hit_map.register(row_rect, MouseTarget::ConnectionRow(abs_idx));
    }
}

fn render_summary_bar(frame: &mut Frame<'_>, area: Rect, state: &AppState) {
    let lang = state.language;
    let conns = &state.connections.snapshot.connections;
    let tcp_count = conns
        .iter()
        .filter(|c| c.network.eq_ignore_ascii_case("tcp"))
        .count();
    let udp_count = conns
        .iter()
        .filter(|c| c.network.eq_ignore_ascii_case("udp"))
        .count();

    let mut spans = vec![
        Span::styled(
            format!(" TCP {tcp_count} "),
            theme::pill_active_tint_style(),
        ),
        Span::raw(" "),
        Span::styled(format!(" UDP {udp_count} "), theme::pill_subtle_style()),
        Span::styled(
            format!(
                "  ↓ {} ",
                theme::format_bytes(state.connections.snapshot.download_total)
            ),
            Style::default().fg(theme::SUCCESS),
        ),
        Span::styled(
            format!(
                " ↑ {} ",
                theme::format_bytes(state.connections.snapshot.upload_total)
            ),
            Style::default().fg(theme::ACCENT),
        ),
        Span::styled(
            format!(
                " · {}: {}",
                t(lang, "排序", "Sort"),
                i18n::conn_sort_label(state.connections.sort, lang)
            ),
            theme::secondary_text_style(),
        ),
    ];

    if state.connections.paused {
        spans.push(Span::styled(
            format!("  [{}]", t(lang, "已暂停", "PAUSED")),
            theme::status_warn_style(),
        ));
    }
    if state.connections.searching {
        spans.push(Span::styled(
            format!("  /{}_", state.connections.search_query),
            Style::default()
                .fg(theme::ACCENT)
                .add_modifier(Modifier::BOLD),
        ));
    } else if !state.connections.search_query.is_empty() {
        spans.push(Span::styled(
            format!("  /{}", state.connections.search_query),
            Style::default().fg(theme::WARNING),
        ));
    }
    frame.render_widget(Paragraph::new(Line::from(spans)), area);
}
