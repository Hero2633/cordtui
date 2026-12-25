//! 页面 5：实时彩色日志流（Logs — 按需订阅 + 固定容量环形缓冲）。
//! 顶部级别过滤胶囊（Debug / Info / Warn / Error 均可点击直选）+ 暗色圆角日志卡片。

use cordtui_domain::LogLevel;
use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;

use crate::hit_map::{HitMap, MouseTarget, ScrollRegion};
use crate::i18n::{self, t};
use crate::state::AppState;
use crate::theme;

const FILTER_LEVELS: [LogLevel; 4] = [
    LogLevel::Debug,
    LogLevel::Info,
    LogLevel::Warning,
    LogLevel::Error,
];

pub fn render(frame: &mut Frame<'_>, area: Rect, state: &mut AppState, hit_map: &mut HitMap) {
    if area.height < 3 || area.width < 10 {
        return;
    }

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(1), Constraint::Min(2)])
        .split(area);

    render_level_toolbar(frame, chunks[0], state, hit_map);

    let lang = state.language;
    let filtered = state.logs.filtered_entries();
    let total = filtered.len();

    let block = theme::card_block(false);
    let inner = block.inner(chunks[1]);
    frame.render_widget(block, chunks[1]);
    hit_map.register(inner, MouseTarget::ScrollArea(ScrollRegion::Logs));

    let height = usize::from(inner.height);
    if height == 0 || inner.width == 0 {
        return;
    }

    if total == 0 {
        frame.render_widget(
            Paragraph::new(Span::styled(
                t(lang, "等待内核日志事件...", "Waiting for log entries..."),
                theme::muted_style(),
            ))
            .style(theme::card_style()),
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
            let mut spans = Vec::with_capacity(4);
            if let Some(ts) = &entry.timestamp_rfc3339 {
                let short_ts = ts.chars().take(19).collect::<String>();
                spans.push(Span::styled(format!("{short_ts} "), theme::muted_style()));
            }
            let lvl_style = theme::log_level_style(entry.level).bg(theme::BG_CARD_INNER);
            spans.push(Span::styled(
                format!(" {:>5} ", i18n::log_level_label(entry.level)),
                lvl_style,
            ));
            spans.push(Span::raw(" "));
            spans.push(Span::styled(
                entry.message.clone(),
                theme::primary_text_style(),
            ));
            Line::from(spans)
        })
        .collect();
    state.logs.scroll = start;

    frame.render_widget(Paragraph::new(lines).style(theme::card_style()), inner);
}

fn render_level_toolbar(frame: &mut Frame<'_>, area: Rect, state: &AppState, hit_map: &mut HitMap) {
    let lang = state.language;
    let mut x = area.x;
    let right_edge = area.x.saturating_add(area.width);

    for level in FILTER_LEVELS {
        let label = format!(" {} ", i18n::log_level_label(level));
        let w = (theme::display_width(&label) as u16).min(right_edge.saturating_sub(x));
        if w == 0 {
            break;
        }
        let rect = Rect::new(x, area.y, w, 1);
        let active = state.logs.min_level == level;
        let style = if active {
            theme::pill_accent_style()
        } else {
            theme::pill_subtle_style()
        };
        frame.render_widget(Paragraph::new(Span::styled(label, style)), rect);
        hit_map.register(rect, MouseTarget::LogLevelFilter(level));
        x = x.saturating_add(w).saturating_add(1);
    }

    if x >= right_edge {
        return;
    }

    let mut info_spans = vec![Span::styled(
        format!(
            "  {}: {}/{}",
            t(lang, "缓冲", "Buffer"),
            state.logs.buffer.len(),
            state.logs.capacity
        ),
        theme::muted_style(),
    )];
    if state.logs.paused {
        info_spans.push(Span::styled(
            format!("  [{}]", t(lang, "已暂停", "PAUSED")),
            theme::status_warn_style(),
        ));
    }
    if state.logs.searching {
        info_spans.push(Span::styled(
            format!("  /{}_", state.logs.search_query),
            Style::default()
                .fg(theme::ACCENT)
                .add_modifier(Modifier::BOLD),
        ));
    } else if !state.logs.search_query.is_empty() {
        info_spans.push(Span::styled(
            format!("  /{}", state.logs.search_query),
            Style::default().fg(theme::WARNING),
        ));
    }
    frame.render_widget(
        Paragraph::new(Line::from(info_spans)),
        Rect::new(x, area.y, right_edge - x, 1),
    );
}
