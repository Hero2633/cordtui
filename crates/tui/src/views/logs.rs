//! 页面 5：实时彩色日志流（Logs）。
//! 固定容量环形缓冲，支持级别着色、最低级别过滤、暂停、清空与关键字搜索。

use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Paragraph};

use crate::hit_map::{HitMap, MouseTarget, ScrollRegion};
use crate::state::AppState;
use crate::theme;

pub fn render(frame: &mut Frame<'_>, area: Rect, state: &mut AppState, hit_map: &mut HitMap) {
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(1), Constraint::Min(3)])
        .split(area);

    render_toolbar(frame, chunks[0], state);

    let filtered = state.logs.filtered_entries();
    let total = filtered.len();
    let block = Block::default()
        .title(format!(
            " Logs ({total} shown / {}/{}) ",
            state.logs.buffer.len(),
            state.logs.capacity
        ))
        .borders(Borders::ALL)
        .border_style(theme::focused_border_style());
    let inner = block.inner(chunks[1]);
    frame.render_widget(block, chunks[1]);
    hit_map.register(inner, MouseTarget::ScrollArea(ScrollRegion::Logs));

    let height = usize::from(inner.height);
    if height == 0 || total == 0 {
        frame.render_widget(
            Paragraph::new(Span::styled(
                " Waiting for log entries...",
                theme::muted_style(),
            )),
            inner,
        );
        return;
    }

    let max_scroll = total.saturating_sub(height);
    let start = if state.logs.follow_tail && !state.logs.paused {
        max_scroll
    } else {
        state.logs.scroll.min(max_scroll)
    };
    let lines: Vec<Line<'static>> = filtered
        .into_iter()
        .skip(start)
        .take(height)
        .map(|entry| {
            let mut spans = Vec::with_capacity(3);
            if let Some(ts) = &entry.timestamp_rfc3339 {
                spans.push(Span::styled(format!("{ts} "), theme::muted_style()));
            }
            spans.push(Span::styled(
                format!("[{:>7}] ", entry.level.as_str().to_uppercase()),
                theme::log_level_style(entry.level),
            ));
            spans.push(Span::raw(entry.message.clone()));
            Line::from(spans)
        })
        .collect();
    state.logs.scroll = start;

    frame.render_widget(Paragraph::new(lines), inner);
}

fn render_toolbar(frame: &mut Frame<'_>, area: Rect, state: &AppState) {
    let mut spans = vec![
        Span::styled(" Min Level: ", theme::muted_style()),
        Span::styled(
            state.logs.min_level.as_str().to_uppercase(),
            theme::log_level_style(state.logs.min_level),
        ),
        Span::styled("  Buffer: ", theme::muted_style()),
        Span::raw(format!(
            "{}/{}",
            state.logs.buffer.len(),
            state.logs.capacity
        )),
    ];
    if state.logs.paused {
        spans.push(Span::styled("  [PAUSED]", theme::status_warn_style()));
    }
    if state.logs.searching {
        spans.push(Span::styled(
            format!("  Filter: /{}_", state.logs.search_query),
            Style::default()
                .fg(theme::ACCENT)
                .add_modifier(Modifier::BOLD),
        ));
    } else if !state.logs.search_query.is_empty() {
        spans.push(Span::styled(
            format!("  Filter: /{}", state.logs.search_query),
            Style::default().fg(theme::WARNING),
        ));
    }
    frame.render_widget(Paragraph::new(Line::from(spans)), area);
}
