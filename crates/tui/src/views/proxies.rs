//! 页面 2：代理策略组与节点管理（Proxies）。
//! 支持 `Tab` 单组胶囊视图（溢出下拉速选）与 `List` 多组折叠列表视图、
//! 布局密度（Tight/Standard/Loose）、卡片尺寸（Compact/Standard/Loose）、隐藏超时节点、
//! 单击节点卡片切换 / 单击延迟数字单独测速，以及 `queued` 排队态与 `testing` 测速中态区分。

use cordtui_domain::ProxyMemberView;
use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Paragraph};

use crate::action::{ProxiesLayout, ProxiesViewMode, ProxyCardSize};
use crate::hit_map::{HitMap, MouseTarget, ScrollRegion};
use crate::i18n::{self, t};
use crate::state::AppState;
use crate::theme::{self, icons};

const CARD_GAP_Y: u16 = 1;

pub fn render(frame: &mut Frame<'_>, area: Rect, state: &mut AppState, hit_map: &mut HitMap) {
    if area.height < 3 || area.width < 10 {
        return;
    }

    // 隐藏超时打开时，后台测速也可能减少当前可选择的节点数量。
    state.proxies.clamp_selection();
    match state.proxies.view_mode {
        ProxiesViewMode::Tab => {
            let density = state.preferences.density;
            let tab_gap = u16::from(area.height >= 22 && density.comfortable());
            let sub_gap = u16::from(area.height >= 22 && !density.compact());
            let sections = Layout::default()
                .direction(Direction::Vertical)
                .constraints([
                    Constraint::Length(1), // 横向策略组胶囊 Tabs（溢出时右侧出现下拉速选按钮）
                    Constraint::Length(tab_gap), // 留白隔离
                    Constraint::Length(1), // 副信息条 + 视图控制胶囊
                    Constraint::Length(sub_gap), // 留白隔离
                    Constraint::Min(1),    // 高密度自适应多列节点卡片网格
                ])
                .split(area);

            render_group_tabs(frame, sections[0], state, hit_map);
            render_sub_info_bar(frame, sections[2], state, hit_map);
            render_node_grid(frame, sections[4], state, hit_map);
        }
        ProxiesViewMode::List => {
            let sub_gap = u16::from(area.height >= 10 && !state.preferences.density.compact());
            let sections = Layout::default()
                .direction(Direction::Vertical)
                .constraints([
                    Constraint::Length(1),       // 副信息条 + 视图控制胶囊
                    Constraint::Length(sub_gap), // 留白隔离
                    Constraint::Min(1),          // 多策略组并列折叠/展开列表
                ])
                .split(area);

            render_sub_info_bar(frame, sections[0], state, hit_map);
            render_list_view(frame, sections[2], state, hit_map);
        }
    }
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
    let width = |i: usize| {
        let g = &groups[i];
        (theme::display_width(&g.name) + 5 + g.members.len().max(1).ilog10() as usize + 1)
            .min(usize::from(u16::MAX)) as u16
    };
    let total_needed = (0..groups.len()).map(width).try_fold(0_u16, |used, w| {
        let next = used.saturating_add(w).saturating_add(1);
        (next <= area.width.saturating_add(1)).then_some(next)
    });
    let picker_label = format!(" v {} ", groups.len());
    let picker_w = theme::display_width(&picker_label) as u16;
    let overflows = total_needed.is_none() || state.proxies.group_scroll > 0;
    let show_picker = overflows && area.width > picker_w.saturating_add(4);
    let tabs_width = if show_picker {
        area.width.saturating_sub(picker_w.saturating_add(1))
    } else {
        area.width
    };

    let mut scroll = selected;
    let mut remaining = tabs_width.saturating_sub(width(selected));
    while scroll > state.proxies.group_scroll {
        let next = width(scroll - 1).saturating_add(1);
        let margin = if scroll > 1 { 2 } else { 0 };
        if next.saturating_add(margin) > remaining {
            break;
        }
        remaining -= next;
        scroll -= 1;
    }
    state.proxies.group_scroll = scroll;

    let mut x = area.x;
    let tabs_right_edge = area.x.saturating_add(tabs_width);

    if scroll > 0 && x + 2 <= tabs_right_edge {
        let left_rect = Rect::new(x, area.y, 2, 1);
        frame.render_widget(
            Paragraph::new(Span::styled(
                format!("{} ", icons::CHEVRON_LEFT),
                theme::muted_style(),
            )),
            left_rect,
        );
        // 点击左侧溢出指示符同样呼出下拉速选菜单，避免横向滚动时难以定位隐藏分组。
        hit_map.register(left_rect, MouseTarget::ProxiesGroupPickerButton);
        x += 2;
    }

    for (idx, g) in groups.iter().enumerate().skip(scroll) {
        if x >= tabs_right_edge {
            break;
        }
        let avail = tabs_right_edge - x;
        let clipped_w = width(idx).min(avail);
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
        let label = format!(" {} ({}) ", g.name, g.members.len());
        let display = theme::truncate_display(&label, usize::from(clipped_w));
        frame.render_widget(Paragraph::new(Span::styled(display, style)), rect);
        hit_map.register(rect, MouseTarget::ProxyGroupRow(idx));
        x = x.saturating_add(clipped_w).saturating_add(1);
    }

    if show_picker {
        let picker_rect = Rect::new(
            area.x.saturating_add(area.width).saturating_sub(picker_w),
            area.y,
            picker_w,
            1,
        );
        frame.render_widget(
            Paragraph::new(Span::styled(picker_label, theme::pill_active_tint_style())),
            picker_rect,
        );
        hit_map.register(picker_rect, MouseTarget::ProxiesGroupPickerButton);
    }
}

fn render_sub_info_bar(frame: &mut Frame<'_>, area: Rect, state: &AppState, hit_map: &mut HitMap) {
    let lang = state.language;

    // 右侧视图控制胶囊（视图模式 / 布局密度 / 卡片尺寸 / 隐藏超时）
    let mode_label = format!(
        " {} ",
        i18n::proxies_view_mode_label(state.proxies.view_mode, lang)
    );
    let layout_label = format!(
        " {} {} ",
        t(lang, "密度", "Grid"),
        i18n::proxies_layout_label(state.proxies.layout, lang)
    );
    let card_label = format!(
        " {} {} ",
        t(lang, "卡", "Card"),
        i18n::proxies_card_size_label(state.proxies.card_size, lang)
    );
    let hide_to_label = format!(
        " {}{} ",
        if state.proxies.hide_timeout_proxies {
            "✓ "
        } else {
            ""
        },
        t(lang, "隐超时", "HideTO")
    );

    let controls: Vec<(String, Style, MouseTarget)> = vec![
        (
            mode_label,
            if state.proxies.view_mode == ProxiesViewMode::List {
                theme::pill_active_tint_style()
            } else {
                theme::pill_subtle_style()
            },
            MouseTarget::ProxiesViewModeButton,
        ),
        (
            layout_label,
            theme::pill_subtle_style(),
            MouseTarget::ProxiesLayoutButton,
        ),
        (
            card_label,
            theme::pill_subtle_style(),
            MouseTarget::ProxiesCardSizeButton,
        ),
        (
            hide_to_label,
            if state.proxies.hide_timeout_proxies {
                theme::pill_accent_style()
            } else {
                theme::pill_subtle_style()
            },
            MouseTarget::ProxiesHideTimeoutButton,
        ),
    ];

    let mut right_x = area.x.saturating_add(area.width);
    let mut rendered_controls = Vec::new();
    for (label, style, target) in controls.into_iter().rev() {
        let w = theme::display_width(&label) as u16;
        if right_x.saturating_sub(area.x) < w.saturating_add(1) {
            break;
        }
        right_x = right_x.saturating_sub(w);
        let rect = Rect::new(right_x, area.y, w, 1);
        rendered_controls.push((rect, label, style, target));
        right_x = right_x.saturating_sub(1);
    }

    let left_width = right_x.saturating_sub(area.x);
    if left_width > 0 {
        let mut left_text = String::new();
        if let Some(group) = state
            .proxies
            .catalog
            .groups
            .get(state.proxies.selected_group)
        {
            let now = group.now.as_deref().unwrap_or("-");
            left_text.push_str(&format!(
                "{} {} {} {now}",
                group.group_type,
                icons::PIPE,
                t(lang, "当前", "Current")
            ));
            if let Some(fixed) = &group.fixed {
                left_text.push_str(&format!(
                    "  {} {} {fixed}",
                    icons::STAR,
                    t(lang, "已固定", "Fixed")
                ));
            }
        }
        if let Some(testing) = &state.proxies.testing_group {
            left_text.push_str(&match lang {
                cordtui_domain::UiLanguage::ZhCn => format!("  [正在测速 {testing}...]"),
                cordtui_domain::UiLanguage::EnUs => format!("  [Testing {testing}...]"),
            });
        }
        if state.proxies.searching {
            left_text.clear();
            left_text.push_str(&format!("  /{}_", state.proxies.search_query));
        } else if !state.proxies.search_query.is_empty() {
            left_text.push_str(&format!("  /{}", state.proxies.search_query));
        }

        let display = theme::truncate_display(&left_text, usize::from(left_width));
        frame.render_widget(
            Paragraph::new(Span::styled(display, theme::secondary_text_style())),
            Rect::new(area.x, area.y, left_width, 1),
        );
    }

    for (rect, label, style, target) in rendered_controls {
        frame.render_widget(Paragraph::new(Span::styled(label, style)), rect);
        hit_map.register(rect, target);
    }
}

fn grid_metrics(
    area_width: u16,
    layout: ProxiesLayout,
    card_size: ProxyCardSize,
) -> (usize, u16, u16, u16) {
    // 120 列减去侧栏与页边距后仍可容纳三张标准卡。
    let cols: usize = match layout {
        ProxiesLayout::Tight => {
            if area_width >= 112 {
                5
            } else if area_width >= 88 {
                4
            } else if area_width >= 64 {
                3
            } else if area_width >= 44 {
                2
            } else {
                1
            }
        }
        ProxiesLayout::Standard => {
            if area_width >= 132 {
                4
            } else if area_width >= 94 {
                3
            } else if area_width >= 64 {
                2
            } else {
                1
            }
        }
        ProxiesLayout::Loose => {
            if area_width >= 152 {
                3
            } else if area_width >= 100 {
                2
            } else {
                1
            }
        }
    };
    let card_gap_x: u16 = match layout {
        ProxiesLayout::Tight => 1,
        ProxiesLayout::Standard => {
            if area_width >= 110 {
                2
            } else {
                1
            }
        }
        ProxiesLayout::Loose => {
            if area_width >= 100 {
                3
            } else {
                2
            }
        }
    };
    let card_h: u16 = match card_size {
        ProxyCardSize::Compact => 2,
        ProxyCardSize::Standard => 3,
        ProxyCardSize::Loose => 4,
    };
    (cols, card_gap_x, card_h, CARD_GAP_Y)
}

fn render_node_grid(frame: &mut Frame<'_>, area: Rect, state: &mut AppState, hit_map: &mut HitMap) {
    let lang = state.language;
    hit_map.register(area, MouseTarget::ScrollArea(ScrollRegion::ProxyNodes));

    let group_index = state.proxies.selected_group;
    let index = state.proxies.rows();
    let count = index.len(&state.proxies.catalog, group_index);
    if count == 0 {
        let block = theme::card_block();
        let inner = block.inner(area);
        frame.render_widget(block, area);
        let msg = if state.proxies.hide_timeout_proxies {
            t(
                lang,
                "没有匹配的可用节点（已隐藏超时）",
                "No matching alive nodes (timeouts hidden)",
            )
        } else {
            t(
                lang,
                "无匹配节点，Esc 清除搜索",
                "No matches. Esc clears search.",
            )
        };
        frame.render_widget(
            Paragraph::new(Span::styled(msg, theme::muted_style())).style(theme::card_style()),
            inner,
        );
        return;
    }

    let (cols, card_gap_x, raw_card_h, gap_y) =
        grid_metrics(area.width, state.proxies.layout, state.proxies.card_size);
    state.proxies.grid_columns = cols;

    let selected = state.proxies.selected_node.min(count - 1);
    let selected_row = selected / cols;
    let total_rows = count.div_ceil(cols);

    let card_h = raw_card_h.min(area.height).max(1);
    let row_stride = card_h.saturating_add(if area.height > card_h { gap_y } else { 0 });
    let visible_rows = usize::from(area.height.saturating_add(gap_y) / row_stride.max(1)).max(1);

    let max_row_scroll = total_rows.saturating_sub(visible_rows);
    let mut row_scroll = state.proxies.node_scroll.min(max_row_scroll);
    if selected_row < row_scroll {
        row_scroll = selected_row;
    } else if selected_row >= row_scroll + visible_rows {
        row_scroll = selected_row + 1 - visible_rows;
    }
    state.proxies.node_scroll = row_scroll;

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
            let Some(member) = index.at(&state.proxies.catalog, group_index, abs_idx) else {
                break;
            };
            let x = area
                .x
                .saturating_add((c as u16).saturating_mul(col_w.saturating_add(card_gap_x)));
            let card_rect = Rect::new(x, y, col_w, actual_h);
            render_node_card(
                frame,
                card_rect,
                &member,
                abs_idx == selected,
                group_index,
                abs_idx,
                false,
                state,
                hit_map,
            );
        }
    }
}

fn render_list_view(frame: &mut Frame<'_>, area: Rect, state: &mut AppState, hit_map: &mut HitMap) {
    let lang = state.language;
    hit_map.register(area, MouseTarget::ScrollArea(ScrollRegion::ProxyNodes));

    if state.proxies.catalog.groups.is_empty() {
        frame.render_widget(
            Paragraph::new(Span::styled(
                t(lang, "暂无策略组", "No proxy groups loaded"),
                theme::muted_style(),
            )),
            area,
        );
        return;
    }

    let (cols, card_gap_x, card_h, gap_y) =
        grid_metrics(area.width, state.proxies.layout, state.proxies.card_size);
    state.proxies.grid_columns = cols;
    let total_gap_x = card_gap_x.saturating_mul((cols.saturating_sub(1)) as u16);
    let col_w = area.width.saturating_sub(total_gap_x) / (cols as u16);
    if col_w < 8 {
        return;
    }

    // 只记录各组的起始行和条数，折叠组不创建节点视图。
    let viewport_h = usize::from(area.height);
    let stride = usize::from(card_h + gap_y);
    let index = state.proxies.rows();
    let catalog = &state.proxies.catalog;
    let mut groups = Vec::with_capacity(catalog.groups.len());
    let mut total_lines = 0;
    for (i, group) in catalog.groups.iter().enumerate() {
        let collapsed = state.proxies.collapsed_groups.contains(&group.name);
        let count = if collapsed { 0 } else { state.proxies.count(i) };
        if state.proxies.reveal_group && i == state.proxies.selected_group {
            let cursor = state.proxies.selected_node.min(count.saturating_sub(1));
            let top = total_lines + usize::from(count > 0) + cursor / cols * stride;
            let bottom = top + if count == 0 { 1 } else { usize::from(card_h) };
            state.proxies.list_scroll = state
                .proxies
                .list_scroll
                .min(top)
                .max(bottom.saturating_sub(viewport_h));
            state.proxies.reveal_group = false;
        }
        groups.push((total_lines, collapsed, count));
        total_lines += 2;
        if !collapsed {
            total_lines += (count.div_ceil(cols) * stride).max(1);
        }
    }
    let scroll = state
        .proxies
        .list_scroll
        .min(total_lines.saturating_sub(viewport_h));
    state.proxies.list_scroll = scroll;
    let end = scroll + viewport_h;
    let first = groups
        .partition_point(|(top, ..)| *top <= scroll)
        .saturating_sub(1);

    for (i, &(top, collapsed, count)) in groups.iter().enumerate().skip(first) {
        if top >= end {
            break;
        }
        let group = &catalog.groups[i];
        let virt_y = top;
        // 1) 渲染折叠组头（仅当落在视口内时绘制并注册 HitMap）
        if virt_y >= scroll && virt_y < scroll + viewport_h {
            let y = area.y + (virt_y - scroll) as u16;
            let header_rect = Rect::new(area.x, y, area.width, 1);
            let is_selected_group = i == state.proxies.selected_group;
            let bg = if is_selected_group {
                theme::colors().bg_active_tint
            } else {
                theme::colors().bg_card_inner
            };
            let style = Style::default().fg(theme::colors().text_primary).bg(bg);
            frame.render_widget(Block::default().style(style), header_rect);
            hit_map.register(header_rect, MouseTarget::ProxyGroupHeaderToggle(i));

            let locate_lbl = format!("[ {} ]", t(lang, "定位", "Locate"));
            let test_lbl = format!("[ {} ]", t(lang, "测速", "Test"));
            let locate_w = theme::display_width(&locate_lbl) as u16;
            let test_w = theme::display_width(&test_lbl) as u16;
            let right_reserve = if area.width > locate_w + test_w + 8 {
                locate_w + test_w + 3
            } else {
                0
            };

            let fold_icon = if collapsed { icons::ARROW_RIGHT } else { "v" };
            let count_text =
                if state.proxies.hide_timeout_proxies || !state.proxies.search_query.is_empty() {
                    format!("{}/{}", state.proxies.count(i), group.members.len())
                } else {
                    group.members.len().to_string()
                };
            let title_text = format!(
                " {fold_icon} {} ({count_text})  {}  {} {}",
                group.name,
                group.group_type,
                icons::PIPE,
                group.now.as_deref().unwrap_or("-")
            );
            let left_w = area.width.saturating_sub(right_reserve);
            frame.render_widget(
                Paragraph::new(Span::styled(
                    theme::truncate_display(&title_text, usize::from(left_w)),
                    style.add_modifier(Modifier::BOLD),
                )),
                Rect::new(area.x, y, left_w, 1),
            );

            if right_reserve > 0 {
                let test_x = area.x + area.width - test_w - 1;
                let locate_x = test_x - locate_w - 1;
                let locate_rect = Rect::new(locate_x, y, locate_w, 1);
                let test_rect = Rect::new(test_x, y, test_w, 1);
                frame.render_widget(
                    Paragraph::new(Span::styled(locate_lbl, theme::pill_subtle_style())),
                    locate_rect,
                );
                frame.render_widget(
                    Paragraph::new(Span::styled(test_lbl, theme::pill_accent_style())),
                    test_rect,
                );
                // 后注册按钮以优先于组头折叠命中。
                hit_map.register(locate_rect, MouseTarget::ProxyGroupLocate(i));
                hit_map.register(test_rect, MouseTarget::ProxyGroupTest(i));
            }
        }
        if collapsed {
            continue;
        }
        let start = top + 1;
        if count == 0 {
            if (scroll..end).contains(&start) {
                let y = area.y + (start - scroll) as u16;
                frame.render_widget(
                    Paragraph::new(Span::styled(
                        format!("   {}", t(lang, "无匹配节点", "No matching nodes")),
                        theme::muted_style(),
                    )),
                    Rect::new(area.x, y, area.width, 1),
                );
            }
            continue;
        }
        let first_row = scroll.saturating_sub(start) / stride;
        let last_row = end
            .saturating_sub(start)
            .div_ceil(stride)
            .min(count.div_ceil(cols));
        for r in first_row..last_row {
            let row_top = start + r * stride;
            let visible_top = row_top.max(scroll);
            let visible_bottom = (row_top + usize::from(card_h)).min(end);
            if visible_top >= visible_bottom {
                continue;
            }
            let y = area.y + (visible_top - scroll) as u16;
            for c in 0..cols {
                let node_idx = r * cols + c;
                let Some(member) = index.at(catalog, i, node_idx) else {
                    break;
                };
                let x = area.x + c as u16 * (col_w + card_gap_x);
                let is_cursor =
                    i == state.proxies.selected_group && node_idx == state.proxies.selected_node;
                render_node_card(
                    frame,
                    Rect::new(x, y, col_w, (visible_bottom - visible_top) as u16),
                    &member,
                    is_cursor,
                    i,
                    node_idx,
                    true,
                    state,
                    hit_map,
                );
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn render_node_card(
    frame: &mut Frame<'_>,
    card_rect: Rect,
    member: &ProxyMemberView,
    is_cursor: bool,
    group_index: usize,
    node_index: usize,
    list_mode: bool,
    state: &AppState,
    hit_map: &mut HitMap,
) {
    let lang = state.language;
    hit_map.bind_proxy(
        group_index,
        node_index,
        &state.proxies.catalog.groups[group_index].name,
        &member.name,
    );
    let is_active = member.selected;
    let testing = !member.upstream_missing && state.proxies.testing_proxies.contains(&member.name);
    let queued =
        !member.upstream_missing && !testing && state.proxies.queued_proxies.contains(&member.name);

    let card_bg = if is_cursor {
        theme::colors().bg_active_tint
    } else if is_active {
        theme::colors().bg_card_inner
    } else {
        theme::colors().bg_card
    };
    let card_style = Style::default()
        .fg(theme::colors().text_primary)
        .bg(card_bg);
    frame.render_widget(Block::default().style(card_style), card_rect);
    if list_mode {
        hit_map.register(
            card_rect,
            MouseTarget::ProxyGroupNodeRow {
                group_index,
                node_index,
            },
        );
    } else {
        hit_map.register(card_rect, MouseTarget::ProxyNodeRow(node_index));
    }

    if is_cursor {
        frame.render_widget(
            Paragraph::new(icons::ARROW_RIGHT).style(theme::title_style()),
            super::row(card_rect, 0),
        );
    }
    let inner = Rect::new(
        card_rect.x + 2,
        card_rect.y,
        card_rect.width.saturating_sub(3),
        card_rect.height,
    );
    if inner.width == 0 || inner.height == 0 {
        return;
    }
    let w = usize::from(inner.width);

    // 行 1：节点名 + 右上 ✓ / *
    let right_icon = match (is_active, member.fixed) {
        (true, true) => format!("{} {}", icons::STAR, icons::CHECK),
        (true, false) if w >= 23 => format!("✓ {}", t(lang, "生效", "Active")),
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
                .fg(if is_cursor {
                    theme::colors().accent
                } else {
                    theme::colors().text_primary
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
                    theme::colors().warning
                } else {
                    theme::colors().success
                })
                .bg(card_bg)
                .add_modifier(Modifier::BOLD),
        ));
    }
    frame.render_widget(
        Paragraph::new(Line::from(line1)).style(card_style),
        Rect::new(inner.x, inner.y, inner.width, 1),
    );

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

    let (delay_str, delay_style) = if testing {
        (
            "...".to_owned(),
            Style::default().fg(theme::colors().warning).bg(card_bg),
        )
    } else if queued {
        (
            t(lang, "排队", "queued").to_owned(),
            Style::default().fg(theme::colors().info).bg(card_bg),
        )
    } else {
        (
            theme::format_delay(member.delay_ms, !member.timed_out(), lang),
            theme::delay_style(member.delay_ms, !member.timed_out()).bg(card_bg),
        )
    };

    if inner.height < 2 {
        return;
    }
    let delay_w = theme::display_width(&delay_str).min(w);
    let delay_rect = super::section(
        super::row(inner, 1),
        inner.width - delay_w as u16,
        delay_w as u16,
    );
    frame.render_widget(
        Paragraph::new(Span::styled(delay_str, delay_style)),
        delay_rect,
    );
    register_delay_hit(
        hit_map,
        delay_rect.x,
        delay_rect.y,
        delay_w,
        delay_rect.width,
        group_index,
        node_index,
    );
    let protocol = if inner.height == 2 && member.udp {
        format!("{type_label} UDP")
    } else {
        type_label
    };
    // Paragraph 会给整个矩形应用样式，协议文字不能覆盖右侧测速按钮。
    let protocol_width = w.saturating_sub(delay_w + 1);
    let label = theme::truncate_display(&protocol, protocol_width);
    frame.render_widget(
        Paragraph::new(label).style(theme::muted_style()),
        super::section(super::row(inner, 1), 0, protocol_width as u16),
    );
    if inner.height >= 3 {
        let last = super::row(inner, inner.height - 1);
        if member.udp {
            frame.render_widget(
                Paragraph::new("UDP")
                    .style(theme::muted_style())
                    .right_aligned(),
                last,
            );
        }
        if let Some(ms) = member
            .delay_ms
            .filter(|_| !member.timed_out() && !testing && !queued)
        {
            let width = usize::from(last.width.saturating_sub(5)).min(22);
            let n = (width * ms.min(200) as usize).div_ceil(200);
            frame.render_widget(
                Paragraph::new(Line::from(vec![
                    Span::styled("▬".repeat(n), delay_style),
                    Span::styled(
                        "▬".repeat(width - n),
                        Style::default().fg(theme::colors().border_subtle),
                    ),
                ])),
                Rect::new(last.x, last.y, width as u16, 1),
            );
        }
    }
}

fn register_delay_hit(
    hit_map: &mut HitMap,
    x: u16,
    y: u16,
    text_width: usize,
    max_width: u16,
    group_index: usize,
    node_index: usize,
) {
    let hit_w = (text_width as u16).max(4).min(max_width);
    if hit_w > 0 {
        hit_map.register(
            Rect::new(x, y, hit_w, 1),
            MouseTarget::ProxyNodeDelayButton {
                group_index,
                node_index,
            },
        );
    }
}
