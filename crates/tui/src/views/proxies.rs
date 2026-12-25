//! 页面 2：代理策略组与节点管理（Proxies — FlClash 桌面风格）。
//! 横向策略组胶囊 Tabs + 副信息条 + 3/2/1 列自适应节点卡片网格，支持鼠标单击即刻切换节点！

use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;

use crate::hit_map::{HitMap, MouseTarget, ScrollRegion};
use crate::i18n::t;
use crate::state::AppState;
use crate::theme;

const CARD_HEIGHT: u16 = 4;
const CARD_GAP_X: u16 = 1;
const CARD_GAP_Y: u16 = 1;

pub fn render(frame: &mut Frame<'_>, area: Rect, state: &mut AppState, hit_map: &mut HitMap) {
    if area.height < 3 || area.width < 10 {
        return;
    }

    let sections = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(1), // 横向策略组胶囊 Tabs
            Constraint::Length(1), // 副信息条 & 搜索状态
            Constraint::Min(1),    // 自适应多列节点卡片网格
        ])
        .split(area);

    render_group_tabs(frame, sections[0], state, hit_map);
    render_sub_info_bar(frame, sections[1], state);
    render_node_grid(frame, sections[2], state, hit_map);
}

/// 横向策略组胶囊 Tabs：自动滚动以确保当前选中策略组始终在可见区域内。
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

    // 调整横向滚动起点，确保 selected 完整可见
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
            Paragraph::new(Span::styled("‹ ", theme::muted_style())),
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
            format!("· {} ", t(lang, "当前", "Current")),
            theme::muted_style(),
        ));
        spans.push(Span::styled(now.to_owned(), theme::primary_text_style()));
        if let Some(fixed) = &group.fixed {
            spans.push(Span::styled(
                format!("  ★ {} {fixed}", t(lang, "已固定", "Fixed")),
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
                "  ·  {}",
                t(lang, "单击卡片即刻切换节点", "Click any card to switch")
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
        let block = theme::card_block(false);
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

    // 响应式列数：内容区 >= 96 显示 3 列，>= 62 显示 2 列，否则 1 列
    let cols: usize = if area.width >= 96 {
        3
    } else if area.width >= 62 {
        2
    } else {
        1
    };
    state.proxies.grid_columns = cols;

    let selected = state.proxies.selected_node.min(members.len() - 1);
    let selected_row = selected / cols;
    let total_rows = members.len().div_ceil(cols);

    // 矮屏自适应卡片高度（常规 4 行，极矮屏降为 3 行）
    let card_h = if area.height >= CARD_HEIGHT {
        CARD_HEIGHT
    } else {
        area.height.max(1)
    };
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

    let total_gap_x = CARD_GAP_X.saturating_mul((cols.saturating_sub(1)) as u16);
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
                .saturating_add((c as u16).saturating_mul(col_w.saturating_add(CARD_GAP_X)));
            let card_rect = Rect::new(x, y, col_w, actual_h);

            let is_cursor = abs_idx == selected;
            let is_active = member.selected;
            let testing = state.proxies.testing_proxies.contains(&member.name);

            let card_bg = if is_active {
                theme::BG_ACTIVE_TINT
            } else {
                theme::BG_CARD
            };
            let card_style = Style::default().fg(theme::TEXT_PRIMARY).bg(card_bg);
            let block = theme::inner_card_block(is_active, is_cursor).style(card_style);
            let inner = block.inner(card_rect);
            frame.render_widget(block, card_rect);
            hit_map.register(card_rect, MouseTarget::ProxyNodeRow(abs_idx));

            if inner.width == 0 || inner.height == 0 {
                continue;
            }

            // 行 1：左侧 ▌（生效指示） + 节点名 + 右上 ✓ / ★
            let right_icon = match (is_active, member.fixed) {
                (true, true) => "★ ✓",
                (true, false) => "✓",
                (false, true) => "★",
                (false, false) => "",
            };
            let prefix = if is_active { "▌ " } else { "" };
            let prefix_w = theme::display_width(prefix);
            let right_w = theme::display_width(right_icon);
            let name_budget = usize::from(inner.width).saturating_sub(prefix_w + right_w + 1);
            let short_name = theme::truncate_display(&member.name, name_budget);
            let gap = usize::from(inner.width)
                .saturating_sub(prefix_w + theme::display_width(&short_name) + right_w);

            let mut top_spans = Vec::new();
            if is_active {
                top_spans.push(Span::styled(
                    prefix,
                    Style::default().fg(theme::ACCENT).bg(card_bg),
                ));
            }
            top_spans.push(Span::styled(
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
            ));
            top_spans.push(Span::styled(" ".repeat(gap), card_style));
            if !right_icon.is_empty() {
                top_spans.push(Span::styled(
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
                Paragraph::new(Line::from(top_spans)).style(card_style),
                Rect::new(inner.x, inner.y, inner.width, 1),
            );

            // 行 2：左下协议 & UDP 标签 + 右下延迟毫秒数
            if inner.height >= 2 {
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
                let meta_left = if member.udp {
                    format!("{} · UDP", member.node_type)
                } else {
                    member.node_type.clone()
                };
                let delay_w = theme::display_width(&delay_str);
                let meta_budget = usize::from(inner.width).saturating_sub(delay_w + 1);
                let short_meta = theme::truncate_display(&meta_left, meta_budget);
                let gap2 = usize::from(inner.width)
                    .saturating_sub(theme::display_width(&short_meta) + delay_w);

                let bottom_line = Line::from(vec![
                    Span::styled(
                        short_meta,
                        Style::default().fg(theme::TEXT_MUTED).bg(card_bg),
                    ),
                    Span::styled(" ".repeat(gap2), card_style),
                    Span::styled(delay_str, delay_style),
                ]);
                frame.render_widget(
                    Paragraph::new(bottom_line).style(card_style),
                    Rect::new(inner.x, inner.y + 1, inner.width, 1),
                );
            }
        }
    }
}
