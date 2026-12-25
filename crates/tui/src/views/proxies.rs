//! 页面 2：代理策略组与节点管理（Proxies）。
//! 左策略组 / 右节点双栏，支持点击、双击切换、分栏滚轮、排序、过滤与并发测速回填展示。

use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Paragraph};

use crate::hit_map::{HitMap, MouseTarget, ScrollRegion};
use crate::state::{AppState, ProxyPaneFocus};
use crate::theme;
use crate::views::compute_scroll_offset;

pub fn render(frame: &mut Frame<'_>, area: Rect, state: &mut AppState, hit_map: &mut HitMap) {
    let show_toolbar = state.proxies.searching
        || !state.proxies.search_query.is_empty()
        || state.proxies.testing_group.is_some();

    let (toolbar_area, main_area) = if show_toolbar {
        let chunks = Layout::default()
            .direction(Direction::Vertical)
            .constraints([Constraint::Length(1), Constraint::Min(3)])
            .split(area);
        (Some(chunks[0]), chunks[1])
    } else {
        (None, area)
    };

    if let Some(bar) = toolbar_area {
        let mut spans = vec![Span::styled(" Filter: ", theme::muted_style())];
        if state.proxies.searching {
            spans.push(Span::styled(
                format!("/{}_", state.proxies.search_query),
                Style::default()
                    .fg(theme::ACCENT)
                    .add_modifier(Modifier::BOLD),
            ));
        } else if !state.proxies.search_query.is_empty() {
            spans.push(Span::styled(
                format!("/{}", state.proxies.search_query),
                Style::default().fg(theme::WARNING),
            ));
        } else {
            spans.push(Span::styled("none", theme::muted_style()));
        }
        spans.push(Span::raw(format!("   Sort: {:?}", state.proxies.sort)));
        if let Some(testing) = &state.proxies.testing_group {
            spans.push(Span::styled(
                format!("   [Testing {testing}...]"),
                theme::status_warn_style(),
            ));
        }
        frame.render_widget(Paragraph::new(Line::from(spans)), bar);
    }

    let panes = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(34), Constraint::Percentage(66)])
        .split(main_area);

    render_groups_pane(frame, panes[0], state, hit_map);
    render_nodes_pane(frame, panes[1], state, hit_map);
}

fn render_groups_pane(
    frame: &mut Frame<'_>,
    area: Rect,
    state: &mut AppState,
    hit_map: &mut HitMap,
) {
    let focused = state.proxies.focus == ProxyPaneFocus::Groups;
    let block = Block::default()
        .title(format!(" Groups ({}) ", state.proxies.catalog.groups.len()))
        .borders(Borders::ALL)
        .border_style(if focused {
            theme::focused_border_style()
        } else {
            theme::unfocused_border_style()
        });
    let inner = block.inner(area);
    frame.render_widget(block, area);
    hit_map.register(inner, MouseTarget::ScrollArea(ScrollRegion::ProxyGroups));

    let height = usize::from(inner.height);
    let total = state.proxies.catalog.groups.len();
    if height == 0 || total == 0 {
        frame.render_widget(
            Paragraph::new(Span::styled(
                " No proxy groups loaded",
                theme::muted_style(),
            )),
            inner,
        );
        return;
    }

    state.proxies.group_scroll = compute_scroll_offset(
        state.proxies.selected_group,
        state.proxies.group_scroll,
        height,
        total,
    );
    let scroll = state.proxies.group_scroll;

    for (row_idx, (abs_idx, group)) in state
        .proxies
        .catalog
        .groups
        .iter()
        .enumerate()
        .skip(scroll)
        .take(height)
        .enumerate()
    {
        let row_rect = Rect::new(inner.x, inner.y + row_idx as u16, inner.width, 1);
        let is_selected = abs_idx == state.proxies.selected_group;
        let now_str = group.now.as_deref().unwrap_or("-");
        let fixed_mark = if group.fixed.is_some() { " [F]" } else { "" };
        let line_text = format!(
            "{} {} ({}) -> {}{}",
            if is_selected { "▶" } else { " " },
            group.name,
            group.group_type,
            now_str,
            fixed_mark
        );
        let style = if is_selected {
            theme::selected_row_style(focused)
        } else {
            Style::default()
        };
        frame.render_widget(Paragraph::new(Span::styled(line_text, style)), row_rect);
        hit_map.register(row_rect, MouseTarget::ProxyGroupRow(abs_idx));
    }
}

fn render_nodes_pane(
    frame: &mut Frame<'_>,
    area: Rect,
    state: &mut AppState,
    hit_map: &mut HitMap,
) {
    let focused = state.proxies.focus == ProxyPaneFocus::Nodes;
    let members = state.proxies.current_members();
    let group_title = state.proxies.current_group_name().unwrap_or("None");
    let block = Block::default()
        .title(format!(
            " Nodes: {group_title} ({}) [Sort: {:?}] ",
            members.len(),
            state.proxies.sort
        ))
        .borders(Borders::ALL)
        .border_style(if focused {
            theme::focused_border_style()
        } else {
            theme::unfocused_border_style()
        });
    let inner = block.inner(area);
    frame.render_widget(block, area);
    hit_map.register(inner, MouseTarget::ScrollArea(ScrollRegion::ProxyNodes));

    let height = usize::from(inner.height);
    if height == 0 || members.is_empty() {
        frame.render_widget(
            Paragraph::new(Span::styled(" No matching nodes", theme::muted_style())),
            inner,
        );
        return;
    }

    state.proxies.node_scroll = compute_scroll_offset(
        state.proxies.selected_node,
        state.proxies.node_scroll,
        height,
        members.len(),
    );
    let scroll = state.proxies.node_scroll;

    for (row_idx, (abs_idx, member)) in members
        .iter()
        .enumerate()
        .skip(scroll)
        .take(height)
        .enumerate()
    {
        let row_rect = Rect::new(inner.x, inner.y + row_idx as u16, inner.width, 1);
        let is_cursor = abs_idx == state.proxies.selected_node;
        let testing = state.proxies.testing_proxies.contains(&member.name);

        let delay_label = if testing {
            "...".to_owned()
        } else {
            theme::format_delay(member.delay_ms, member.alive)
        };
        let active_mark = if member.selected { "●" } else { " " };
        let fixed_mark = if member.fixed { "[F] " } else { "" };
        let udp_mark = if member.udp { "UDP" } else { "   " };

        let line = if is_cursor {
            let full = format!(
                "{active_mark} {fixed_mark}{:<24} {:<12} {udp_mark}  {delay_label}",
                member.name, member.node_type
            );
            Line::from(Span::styled(full, theme::selected_row_style(focused)))
        } else {
            let delay_style = if testing {
                theme::status_warn_style()
            } else {
                theme::delay_style(member.delay_ms, member.alive)
            };
            Line::from(vec![
                Span::styled(
                    format!("{active_mark} "),
                    if member.selected {
                        Style::default()
                            .fg(theme::SUCCESS)
                            .add_modifier(Modifier::BOLD)
                    } else {
                        Style::default()
                    },
                ),
                Span::styled(
                    format!("{fixed_mark}{:<24} ", member.name),
                    Style::default(),
                ),
                Span::styled(format!("{:<12} ", member.node_type), theme::muted_style()),
                Span::styled(format!("{udp_mark}  "), theme::muted_style()),
                Span::styled(delay_label, delay_style),
            ])
        };

        frame.render_widget(Paragraph::new(line), row_rect);
        hit_map.register(row_rect, MouseTarget::ProxyNodeRow(abs_idx));
    }
}
