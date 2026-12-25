//! 页面 2：代理策略组与节点管理（Proxies — FlClash 1:1 高密度 4/3/2/1 列无框节点卡片网格）。
//! 支持鼠标左键单击即刻切换节点、嵌套策略组展示 `GroupType(now)` 以及 `[ 定位 ]` 一键滚动聚焦当前节点。

use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Paragraph};

use crate::hit_map::{HitMap, MouseTarget, ScrollRegion};
use crate::i18n::t;
use crate::state::AppState;
use crate::theme::{self, icons};

const CARD_HEIGHT: u16 = 3;
const CARD_GAP_Y: u16 = 1;

pub fn render(frame: &mut Frame<'_>, area: Rect, state: &mut AppState, hit_map: &mut HitMap) {
    if area.height < 3 || area.width < 10 {
        return;
    }

    let (tab_gap, sub_gap) = if area.height >= 12 { (1, 1) } else { (0, 0) };
    let sections = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(1),       // 横向策略组胶囊 Tabs
            Constraint::Length(tab_gap), // 留白隔离
            Constraint::Length(1),       // 副信息条 & 搜索状态
            Constraint::Length(sub_gap), // 留白隔离
            Constraint::Min(1),          // 高密度自适应多列节点卡片网格
        ])
        .split(area);

    render_group_tabs(frame, sections[0], state, hit_map);
    render_sub_info_bar(frame, sections[2], state);
    render_node_grid(frame, sections[4], state, hit_map);
}

fn render_group_tabs(
    frame: &mut Frame<'_>,
    area: Rect,
    state: &mut AppState,
    hit_map: &mut HitMap,
) {
    let lang = state.language;
    hit_map.register(area, MouseTarget::ScrollArea(ScrollRegion::ProxyGroups));

    let groups = &state.proxies.catalog.groups;
    if groups.is_empty() {
        frame.render_widget(
            Paragraph::new(Span::styled(
                t(lang, "暂无策略组", "No proxy groups loaded"),
                theme::muted_style(),
            )),
            area,
        );
        return;
    }

    let selected = state.proxies.selected_group.min(groups.len() - 1);
    let labels: Vec<String> = groups
        .iter()
        .map(|g| format!(" {} ({}) ", g.name, g.members.len()))
        .collect();
    let widths: Vec<u16> = labels
        .iter()
        .map(|s| theme::display_width(s) as u16)
        .collect();

    let mut scroll = state.proxies.group_scroll.min(groups.len() - 1);
    if selected < scroll {
        scroll = selected;
    } else {
        loop {
            let mut sum = 0u16;
            for w in &widths[scroll..=selected] {
                sum = sum.saturating_add(*w).saturating_add(1);
            }
            if sum <= area.width.saturating_add(1) || scroll == selected {
                break;
            }
            scroll += 1;
        }
    }
    state.proxies.group_scroll = scroll;

    let mut x = area.x;
    let right_edge = area.x.saturating_add(area.width);

    if scroll > 0 && x + 2 <= right_edge {
        frame.render_widget(
            Paragraph::new(Span::styled(
                format!("{} ", icons::CHEVRON_LEFT),
                theme::muted_style(),
            )),
            Rect::new(x, area.y, 2, 1),
        );
        x += 2;
    }

    for (idx, (label, &w)) in labels.iter().zip(widths.iter()).enumerate().skip(scroll) {
        if x >= right_edge {
            break;
        }
        let avail = right_edge - x;
        let clipped_w = w.min(avail);
        if clipped_w == 0 {
            break;
        }
        let rect = Rect::new(x, area.y, clipped_w, 1);
        let is_selected = idx == selected;
        let style = if is_selected {
            theme::pill_accent_style()
        } else {
            theme::pill_subtle_style()
        };
        let display = theme::truncate_display(label, usize::from(clipped_w));
        frame.render_widget(Paragraph::new(Span::styled(display, style)), rect);
        hit_map.register(rect, MouseTarget::ProxyGroupRow(idx));
        x = x.saturating_add(clipped_w).saturating_add(1);
    }
}

fn render_sub_info_bar(frame: &mut Frame<'_>, area: Rect, state: &AppState) {
    let lang = state.language;
    let mut spans = Vec::new();
    if let Some(group) = state
        .proxies
        .catalog
        .groups
        .get(state.proxies.selected_group)
    {
        spans.push(Span::styled(
            format!("{} ", group.group_type),
            Style::default()
                .fg(theme::ACCENT)
                .add_modifier(Modifier::BOLD),
        ));
        let now = group.now.as_deref().unwrap_or("-");
        spans.push(Span::styled(
            format!("{} {} ", icons::PIPE, t(lang, "当前", "Current")),
            theme::muted_style(),
        ));
        spans.push(Span::styled(now.to_owned(), theme::primary_text_style()));
        if let Some(fixed) = &group.fixed {
            spans.push(Span::styled(
                format!("  {} {} {fixed}", icons::STAR, t(lang, "已固定", "Fixed")),
                Style::default().fg(theme::WARNING),
            ));
        }
    }

    if let Some(testing) = &state.proxies.testing_group {
        spans.push(Span::styled(
            match lang {
                crate::UiLanguage::ZhCn => format!("  [正在测速 {testing}...]"),
                crate::UiLanguage::EnUs => format!("  [Testing {testing}...]"),
            },
            theme::status_warn_style(),
        ));
    }

    if state.proxies.searching {
        spans.push(Span::styled(
            format!("  /{}_", state.proxies.search_query),
            Style::default()
                .fg(theme::ACCENT)
                .add_modifier(Modifier::BOLD),
        ));
    } else if !state.proxies.search_query.is_empty() {
        spans.push(Span::styled(
            format!("  /{}", state.proxies.search_query),
            Style::default().fg(theme::WARNING),
        ));
    } else {
        spans.push(Span::styled(
            format!(
                "  {}  {}",
                icons::PIPE,
                t(lang, "单击节点卡片直接切换", "Click any card to switch")
            ),
            theme::muted_style(),
        ));
    }

    frame.render_widget(Paragraph::new(Line::from(spans)), area);
}

fn render_node_grid(frame: &mut Frame<'_>, area: Rect, state: &mut AppState, hit_map: &mut HitMap) {
    let lang = state.language;
    hit_map.register(area, MouseTarget::ScrollArea(ScrollRegion::ProxyNodes));

    let members = state.proxies.current_members();
    if members.is_empty() {
        let block = theme::card_block();
        let inner = block.inner(area);
        frame.render_widget(block, area);
        frame.render_widget(
            Paragraph::new(Span::styled(
                t(lang, "没有匹配的代理节点", "No matching proxy nodes"),
                theme::muted_style(),
            ))
            .style(theme::card_style()),
            inner,
        );
        return;
    }

    // 高密度响应式列数：>=132 -> 4 列，>=96 -> 3 列，>=64 -> 2 列，否则 1 列
    let cols: usize = if area.width >= 132 {
        4
    } else if area.width >= 96 {
        3
    } else if area.width >= 64 {
        2
    } else {
        1
    };
    state.proxies.grid_columns = cols;

    let selected = state.proxies.selected_node.min(members.len() - 1);
    let selected_row = selected / cols;
    let total_rows = members.len().div_ceil(cols);

    let card_h = CARD_HEIGHT.min(area.height).max(1);
    let row_stride = card_h.saturating_add(if area.height > card_h { CARD_GAP_Y } else { 0 });
    let visible_rows =
        usize::from(area.height.saturating_add(CARD_GAP_Y) / row_stride.max(1)).max(1);

    let max_row_scroll = total_rows.saturating_sub(visible_rows);
    let mut row_scroll = state.proxies.node_scroll.min(max_row_scroll);
    if selected_row < row_scroll {
        row_scroll = selected_row;
    } else if selected_row >= row_scroll + visible_rows {
        row_scroll = selected_row + 1 - visible_rows;
    }
    state.proxies.node_scroll = row_scroll;

    let card_gap_x: u16 = if area.width >= 110 { 2 } else { 1 };
    let total_gap_x = card_gap_x.saturating_mul((cols.saturating_sub(1)) as u16);
    let col_w = area.width.saturating_sub(total_gap_x) / (cols as u16);
    if col_w < 8 {
        return;
    }

    for vis_row in 0..visible_rows {
        let abs_row = row_scroll + vis_row;
        if abs_row >= total_rows {
            break;
        }
        let y = area
            .y
            .saturating_add((vis_row as u16).saturating_mul(row_stride));
        if y >= area.y.saturating_add(area.height) {
            break;
        }
        let actual_h = card_h.min(area.y.saturating_add(area.height) - y);

        for c in 0..cols {
            let abs_idx = abs_row * cols + c;
            let Some(member) = members.get(abs_idx) else {
                break;
            };
            let x = area
                .x
                .saturating_add((c as u16).saturating_mul(col_w.saturating_add(card_gap_x)));
            let card_rect = Rect::new(x, y, col_w, actual_h);

            let is_cursor = abs_idx == selected;
            let is_active = member.selected;
            let testing = state.proxies.testing_proxies.contains(&member.name);

            let card_bg = if is_active {
                theme::BG_ACTIVE_TINT
            } else if is_cursor {
                theme::BG_CARD_INNER
            } else {
                theme::BG_CARD
            };
            let card_style = Style::default().fg(theme::TEXT_PRIMARY).bg(card_bg);
            frame.render_widget(Block::default().style(card_style), card_rect);
            hit_map.register(card_rect, MouseTarget::ProxyNodeRow(abs_idx));

            // 左侧 1 列暖琥珀橙竖条色块（生效节点醒目橙，键盘焦点柔和橙）
            if is_active || is_cursor {
                let bar_color = if is_active {
                    theme::ACCENT
                } else {
                    theme::ACCENT_SOFT
                };
                frame.render_widget(
                    Block::default().style(Style::default().bg(bar_color)),
                    Rect::new(card_rect.x, card_rect.y, 1, card_rect.height),
                );
            }

            let inner = Rect::new(
                card_rect.x + 2,
                card_rect.y,
                card_rect.width.saturating_sub(3),
                card_rect.height,
            );
            if inner.width == 0 || inner.height == 0 {
                continue;
            }
            let w = usize::from(inner.width);

            // 行 1：节点名 + 右上 ✓ / *
            let right_icon = match (is_active, member.fixed) {
                (true, true) => format!("{} {}", icons::STAR, icons::CHECK),
                (true, false) => icons::CHECK.to_owned(),
                (false, true) => icons::STAR.to_owned(),
                (false, false) => String::new(),
            };
            let right_w = theme::display_width(&right_icon);
            let name_budget = w.saturating_sub(right_w + 1);
            let short_name = theme::truncate_display(&member.name, name_budget);
            let gap = w.saturating_sub(theme::display_width(&short_name) + right_w);

            let mut line1 = vec![
                Span::styled(
                    short_name,
                    Style::default()
                        .fg(if is_active {
                            theme::ACCENT
                        } else {
                            theme::TEXT_PRIMARY
                        })
                        .bg(card_bg)
                        .add_modifier(if is_active || is_cursor {
                            Modifier::BOLD
                        } else {
                            Modifier::empty()
                        }),
                ),
                Span::styled(" ".repeat(gap), card_style),
            ];
            if !right_icon.is_empty() {
                line1.push(Span::styled(
                    right_icon,
                    Style::default()
                        .fg(if member.fixed {
                            theme::WARNING
                        } else {
                            theme::ACCENT
                        })
                        .bg(card_bg)
                        .add_modifier(Modifier::BOLD),
                ));
            }
            frame.render_widget(
                Paragraph::new(Line::from(line1)).style(card_style),
                Rect::new(inner.x, inner.y, inner.width, 1),
            );

            // 行 2：协议类型；若是嵌套策略组则显示 `URLTest(当前节点)` / `Selector(当前节点)`
            if inner.height >= 2 {
                let type_label = if member.is_group {
                    if let Some(child) = state.proxies.catalog.group(&member.name) {
                        match &child.now {
                            Some(now) if !now.is_empty() => format!("{}({now})", child.group_type),
                            _ => child.group_type.as_str().to_owned(),
                        }
                    } else {
                        member.node_type.clone()
                    }
                } else {
                    member.node_type.clone()
                };
                frame.render_widget(
                    Paragraph::new(Span::styled(
                        theme::truncate_display(&type_label, w),
                        Style::default().fg(theme::TEXT_MUTED).bg(card_bg),
                    ))
                    .style(card_style),
                    Rect::new(inner.x, inner.y + 1, inner.width, 1),
                );
            }

            // 行 3：延迟毫秒数（绿/黄/红）+ 右侧 UDP 标签
            if inner.height >= 3 {
                let delay_str = if testing {
                    "...".to_owned()
                } else {
                    theme::format_delay(member.delay_ms, member.alive, lang)
                };
                let delay_style = if testing {
                    Style::default().fg(theme::WARNING).bg(card_bg)
                } else {
                    theme::delay_style(member.delay_ms, member.alive).bg(card_bg)
                };
                let right_tag = if member.udp { "UDP" } else { "" };
                let right_w = theme::display_width(right_tag);
                let left_w = theme::display_width(&delay_str);
                let gap3 = w.saturating_sub(left_w + right_w);

                let line3 = Line::from(vec![
                    Span::styled(delay_str, delay_style),
                    Span::styled(" ".repeat(gap3), card_style),
                    Span::styled(
                        right_tag,
                        Style::default().fg(theme::TEXT_MUTED).bg(card_bg),
                    ),
                ]);
                frame.render_widget(
                    Paragraph::new(line3).style(card_style),
                    Rect::new(inner.x, inner.y + 2, inner.width, 1),
                );
            }
        }
    }
}
