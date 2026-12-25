//! 页面 3：多配置与订阅管理（Profiles）。
//! 由 `Option<Arc<dyn ProfileStore>>` 驱动；未注入存储时友好提示只读模式。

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
    if !state.profiles.store_available {
        let block = Block::default()
            .title(" Profiles (Read-Only) ")
            .borders(Borders::ALL)
            .border_style(theme::unfocused_border_style());
        let text = vec![
            Line::from(""),
            Line::from(Span::styled(
                "  No local ProfileStore is configured.",
                Style::default()
                    .fg(theme::WARNING)
                    .add_modifier(Modifier::BOLD),
            )),
            Line::from(Span::styled(
                "  Running in controller-only read-only mode. Configure local profile storage to manage subscriptions.",
                theme::muted_style(),
            )),
        ];
        frame.render_widget(Paragraph::new(text).block(block), area);
        return;
    }

    let show_search = state.profiles.searching || !state.profiles.search_query.is_empty();
    let (search_area, list_area) = if show_search {
        let chunks = Layout::default()
            .direction(Direction::Vertical)
            .constraints([Constraint::Length(1), Constraint::Min(3)])
            .split(area);
        (Some(chunks[0]), chunks[1])
    } else {
        (None, area)
    };

    if let Some(bar) = search_area {
        let prefix = if state.profiles.searching {
            format!(" Filter: /{}_", state.profiles.search_query)
        } else {
            format!(" Filter: /{}", state.profiles.search_query)
        };
        frame.render_widget(
            Paragraph::new(Span::styled(prefix, Style::default().fg(theme::ACCENT))),
            bar,
        );
    }

    let entries = state.profiles.filtered_entries();
    let block = Block::default()
        .title(format!(" Profiles ({}) ", entries.len()))
        .borders(Borders::ALL)
        .border_style(theme::focused_border_style());
    let inner = block.inner(list_area);
    frame.render_widget(block, list_area);
    hit_map.register(inner, MouseTarget::ScrollArea(ScrollRegion::Profiles));

    if inner.height < 2 {
        return;
    }

    let header_rect = Rect::new(inner.x, inner.y, inner.width, 1);
    let header = format!(
        "  {:<22} {:<8} {:<22} {:<24} {}",
        "NAME", "SOURCE", "UPDATED", "QUOTA", "URL"
    );
    frame.render_widget(
        Paragraph::new(Span::styled(header, theme::muted_style())),
        header_rect,
    );

    let rows_area = Rect::new(inner.x, inner.y + 1, inner.width, inner.height - 1);
    let height = usize::from(rows_area.height);
    if entries.is_empty() {
        frame.render_widget(
            Paragraph::new(Span::styled(
                "  No profiles yet. Press 'a' to import a subscription URL or local YAML file.",
                theme::muted_style(),
            )),
            rows_area,
        );
        return;
    }

    let total = entries.len();
    let selected = state.profiles.selected.min(total - 1);
    let scroll = compute_scroll_offset(selected, state.profiles.scroll, height, total);
    let rows_data: Vec<_> = entries
        .into_iter()
        .enumerate()
        .skip(scroll)
        .take(height)
        .map(|(abs_idx, entry)| {
            let active_mark = if entry.active { "★" } else { " " };
            let source_kind = if entry.source_url.is_some() {
                "Remote"
            } else {
                "Local"
            };
            let updated = entry.updated_at_rfc3339.as_deref().unwrap_or("-");
            let quota = entry
                .subscription_info
                .as_ref()
                .map(|info| {
                    format!(
                        "{} / {}",
                        theme::format_bytes(info.used_bytes()),
                        theme::format_bytes(info.total_bytes)
                    )
                })
                .unwrap_or_else(|| "-".into());
            let url = entry.source_url.as_deref().unwrap_or("local file");
            (
                abs_idx,
                entry.active,
                format!(
                    "{active_mark} {:<22} {:<8} {:<22} {:<24} {url}",
                    entry.name, source_kind, updated, quota
                ),
            )
        })
        .collect();
    state.profiles.scroll = scroll;

    for (row_idx, (abs_idx, is_active, line_text)) in rows_data.into_iter().enumerate() {
        let row_rect = Rect::new(
            rows_area.x,
            rows_area.y + row_idx as u16,
            rows_area.width,
            1,
        );
        let style = if abs_idx == selected {
            theme::selected_row_style(true)
        } else if is_active {
            Style::default()
                .fg(theme::SUCCESS)
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default()
        };
        frame.render_widget(Paragraph::new(Span::styled(line_text, style)), row_rect);
        hit_map.register(row_rect, MouseTarget::ProfileRow(abs_idx));
    }
}
