//! 页面 3：配置与订阅管理（Profiles — FlClash 1:1 极简 3 列横向无框配置卡片）。
//! 3 列自适应 2/1 列，每卡 3 行干净排版：配置名 + 到期日期胶囊 + 配额与快捷按钮 + 底部细进度条。

use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Paragraph};

use crate::hit_map::{HitMap, MouseTarget, ScrollRegion};
use crate::i18n::t;
use crate::state::AppState;
use crate::theme::{self, icons};

const PROFILE_CARD_HEIGHT: u16 = 3;

pub fn render(frame: &mut Frame<'_>, area: Rect, state: &mut AppState, hit_map: &mut HitMap) {
    let lang = state.language;
    if !state.profiles.store_available {
        let block = theme::card_block();
        let inner = block.inner(area);
        frame.render_widget(block, area);
        let text = vec![
            Line::from(Span::styled(
                t(lang, "配置管理（只读模式）", "Profiles (Read-Only)"),
                theme::heading_style(),
            )),
            Line::from(""),
            Line::from(Span::styled(
                t(
                    lang,
                    "未配置本地 ProfileStore（仅控制器只读模式）。",
                    "No local ProfileStore is configured (Read-Only mode).",
                ),
                Style::default()
                    .fg(theme::WARNING)
                    .add_modifier(Modifier::BOLD),
            )),
            Line::from(Span::styled(
                t(
                    lang,
                    "在配置文件中启用本地配置目录后即可导入与切换多订阅。",
                    "Configure local profile storage to import and manage subscriptions.",
                ),
                theme::muted_style(),
            )),
        ];
        frame.render_widget(Paragraph::new(text).style(theme::card_style()), inner);
        return;
    }

    let show_search = state.profiles.searching || !state.profiles.search_query.is_empty();
    let show_toolbar = area.height >= 6 && !state.profiles.entries.is_empty();
    let (toolbar_area, rest_after_toolbar) = if show_toolbar {
        let chunks = Layout::default()
            .direction(Direction::Vertical)
            .constraints([Constraint::Length(1), Constraint::Min(3)])
            .split(area);
        (Some(chunks[0]), chunks[1])
    } else {
        (None, area)
    };
    let (search_area, grid_area) = if show_search {
        let chunks = Layout::default()
            .direction(Direction::Vertical)
            .spacing(1)
            .constraints([Constraint::Length(1), Constraint::Min(3)])
            .split(rest_after_toolbar);
        (Some(chunks[0]), chunks[1])
    } else {
        (None, rest_after_toolbar)
    };

    if let Some(bar) = toolbar_area {
        let actions = [
            (
                format!("[ E {} ]", t(lang, "扩展", "Extend")),
                MouseTarget::ProfileExtensionButton,
            ),
            (
                format!("[ S {} ]", t(lang, "分享", "Share")),
                MouseTarget::ProfileLinksButton,
            ),
            (
                format!("[ e {} ]", t(lang, "编辑", "Edit")),
                MouseTarget::ProfileEditButton,
            ),
            (
                format!("[ p {} ]", t(lang, "预览", "Preview")),
                MouseTarget::ProfilePreviewButton,
            ),
            (
                format!("[ x {} ]", t(lang, "导出", "Export")),
                MouseTarget::ProfileExportButton,
            ),
            (
                format!("[ K {} ]", t(lang, "上移", "Up")),
                MouseTarget::ProfileMoveUpButton,
            ),
            (
                format!("[ J {} ]", t(lang, "下移", "Down")),
                MouseTarget::ProfileMoveDownButton,
            ),
        ];
        let mut bx = bar.x;
        let max_bx = bar.x.saturating_add(bar.width);
        for (lbl, target) in actions {
            let w = (theme::display_width(&lbl) as u16).min(max_bx.saturating_sub(bx));
            if w == 0 {
                break;
            }
            let rect = Rect::new(bx, bar.y, w, 1);
            frame.render_widget(
                Paragraph::new(Span::styled(lbl, theme::pill_subtle_style())),
                rect,
            );
            hit_map.register(rect, target);
            bx = bx.saturating_add(w).saturating_add(1);
        }
    }

    if let Some(bar) = search_area {
        let label = if state.profiles.searching {
            format!(" / {}_", state.profiles.search_query)
        } else {
            format!(" / {}", state.profiles.search_query)
        };
        frame.render_widget(
            Paragraph::new(Span::styled(label, Style::default().fg(theme::ACCENT))),
            bar,
        );
    }

    hit_map.register(grid_area, MouseTarget::ScrollArea(ScrollRegion::Profiles));

    let entries: Vec<_> = state
        .profiles
        .filtered_entries()
        .into_iter()
        .cloned()
        .collect();
    if entries.is_empty() {
        let block = theme::card_block();
        let inner = block.inner(grid_area);
        frame.render_widget(block, grid_area);
        frame.render_widget(
            Paragraph::new(Span::styled(
                t(
                    lang,
                    "暂无配置，按 'a' 或点击右上 [ + 导入链接 ] 添加订阅或本地 YAML。",
                    "No profiles yet. Press 'a' or click [ + Import URL ] to add a profile.",
                ),
                theme::muted_style(),
            ))
            .style(theme::card_style()),
            inner,
        );
        return;
    }

    // 3 列自适应 2/1 列
    let cols: usize = if grid_area.width >= 108 {
        3
    } else if grid_area.width >= 68 {
        2
    } else {
        1
    };
    state.profiles.grid_columns = cols;

    let selected = state.profiles.selected.min(entries.len() - 1);
    let selected_row = selected / cols;
    let total_rows = entries.len().div_ceil(cols);

    let card_h = PROFILE_CARD_HEIGHT.min(grid_area.height).max(2);
    let stride = card_h.saturating_add(if grid_area.height > card_h { 1 } else { 0 });
    let visible_rows = usize::from(grid_area.height.saturating_add(1) / stride.max(1)).max(1);

    let max_scroll = total_rows.saturating_sub(visible_rows);
    let mut row_scroll = state.profiles.scroll.min(max_scroll);
    if selected_row < row_scroll {
        row_scroll = selected_row;
    } else if selected_row >= row_scroll + visible_rows {
        row_scroll = selected_row + 1 - visible_rows;
    }
    state.profiles.scroll = row_scroll;

    let gap_x: u16 = if grid_area.width >= 110 { 2 } else { 1 };
    let total_gap = gap_x.saturating_mul((cols.saturating_sub(1)) as u16);
    let col_w = grid_area.width.saturating_sub(total_gap) / (cols as u16);
    if col_w < 12 {
        return;
    }

    for vis_r in 0..visible_rows {
        let abs_r = row_scroll + vis_r;
        if abs_r >= total_rows {
            break;
        }
        let y = grid_area
            .y
            .saturating_add((vis_r as u16).saturating_mul(stride));
        if y >= grid_area.y.saturating_add(grid_area.height) {
            break;
        }
        let actual_h = card_h.min(grid_area.y.saturating_add(grid_area.height) - y);

        for c in 0..cols {
            let abs_idx = abs_r * cols + c;
            let Some(entry) = entries.get(abs_idx) else {
                break;
            };
            let x = grid_area
                .x
                .saturating_add((c as u16).saturating_mul(col_w.saturating_add(gap_x)));
            let card_rect = Rect::new(x, y, col_w, actual_h);

            let is_selected = abs_idx == selected;
            let is_active = entry.active;
            let bg = if is_active {
                theme::BG_ACTIVE_TINT
            } else if is_selected {
                theme::BG_CARD_INNER
            } else {
                theme::BG_CARD
            };
            let bg_style = Style::default().fg(theme::TEXT_PRIMARY).bg(bg);
            frame.render_widget(Block::default().style(bg_style), card_rect);
            hit_map.register(card_rect, MouseTarget::ProfileRow(abs_idx));

            if is_active || is_selected {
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
            if inner.width < 8 || inner.height == 0 {
                continue;
            }
            let w = usize::from(inner.width);

            // 行 1：配置名 + 到期日期胶囊（或 本地） + 自动更新/私钥小标 + 更新日期 + 生效 ✓
            let mut flags = String::new();
            if entry.auto_update == Some(true) {
                flags.push('A');
            } else if entry.auto_update == Some(false) {
                flags.push('M');
            }
            if entry.has_age_key {
                flags.push('K');
            }
            let flag_tag = if flags.is_empty() {
                String::new()
            } else {
                format!("[{flags}] ")
            };
            let expire_tag =
                if let Some(exp) = entry.subscription_info.as_ref().and_then(|i| i.expire_unix) {
                    format!(" {} ", theme::format_unix_date(exp))
                } else if entry.source_url.is_none() {
                    format!(" {} ", t(lang, "本地", "Local"))
                } else {
                    String::new()
                };
            let updated_short = entry
                .updated_at_rfc3339
                .as_deref()
                .map(|s| s.chars().take(10).collect::<String>())
                .unwrap_or_default();
            let check_str = if is_active {
                format!(" {}", icons::CHECK)
            } else {
                String::new()
            };

            let right_meta = format!("{flag_tag}{updated_short}{check_str}");
            let right_w = theme::display_width(&right_meta);
            let expire_w = theme::display_width(&expire_tag);
            let name_budget = w.saturating_sub(expire_w + right_w + 2);
            let short_name = theme::truncate_display(&entry.name, name_budget);
            let used_left = theme::display_width(&short_name)
                + if expire_tag.is_empty() {
                    0
                } else {
                    1 + expire_w
                };
            let gap1 = w.saturating_sub(used_left + right_w);

            let mut line1 = vec![Span::styled(
                short_name,
                Style::default()
                    .fg(if is_active {
                        theme::ACCENT
                    } else {
                        theme::TEXT_PRIMARY
                    })
                    .bg(bg)
                    .add_modifier(Modifier::BOLD),
            )];
            if !expire_tag.is_empty() {
                line1.push(Span::styled(" ", bg_style));
                line1.push(Span::styled(expire_tag, theme::pill_subtle_style()));
            }
            line1.push(Span::styled(" ".repeat(gap1), bg_style));
            if !flag_tag.is_empty() {
                line1.push(Span::styled(
                    flag_tag,
                    Style::default().fg(theme::INFO).bg(bg),
                ));
            }
            if !updated_short.is_empty() {
                line1.push(Span::styled(
                    updated_short,
                    Style::default().fg(theme::TEXT_MUTED).bg(bg),
                ));
            }
            if is_active {
                line1.push(Span::styled(
                    check_str,
                    Style::default()
                        .fg(theme::ACCENT)
                        .bg(bg)
                        .add_modifier(Modifier::BOLD),
                ));
            }
            frame.render_widget(
                Paragraph::new(Line::from(line1)).style(bg_style),
                Rect::new(inner.x, inner.y, inner.width, 1),
            );

            // 行 2：配额（或脱敏来源） + 右侧紧凑快捷按钮 [ 更新 ] [ 校验 ] [ 删 ]
            let (ratio, left_meta) = if let Some(info) = &entry.subscription_info {
                let used = info.used_bytes();
                let ratio = if info.total_bytes > 0 {
                    (used as f64 / info.total_bytes as f64).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                (
                    ratio,
                    format!(
                        "{} / {}",
                        theme::format_bytes_compact(used),
                        theme::format_bytes_compact(info.total_bytes)
                    ),
                )
            } else {
                let src = entry
                    .source_url
                    .as_deref()
                    .map(theme::redact_source_url)
                    .unwrap_or_else(|| t(lang, "本地 YAML", "Local YAML").to_owned());
                (0.0, src)
            };

            if inner.height >= 2 {
                let row2_y = inner.y + 1;
                let is_remote = entry.source_url.is_some();
                let upd_lbl = format!("[{}]", t(lang, "更新", "Upd"));
                let val_lbl = format!("[{}]", t(lang, "校验", "Val"));
                let del_lbl = format!("[{}]", t(lang, "删", "Del"));
                let uw = if is_remote {
                    theme::display_width(&upd_lbl) as u16
                } else {
                    0
                };
                let vw = theme::display_width(&val_lbl) as u16;
                let dw = theme::display_width(&del_lbl) as u16;
                let btns_w = if is_remote {
                    uw + vw + dw + 2
                } else {
                    vw + dw + 1
                };

                let left_w = if inner.width > btns_w + 4 {
                    let mut bx = inner.x + inner.width - btns_w;
                    if is_remote {
                        let r_upd = Rect::new(bx, row2_y, uw, 1);
                        frame.render_widget(
                            Paragraph::new(Span::styled(upd_lbl, theme::pill_subtle_style())),
                            r_upd,
                        );
                        hit_map.register(r_upd, MouseTarget::ProfileCardUpdate(abs_idx));
                        bx += uw + 1;
                    }
                    let r_val = Rect::new(bx, row2_y, vw, 1);
                    let r_del = Rect::new(bx + vw + 1, row2_y, dw, 1);
                    frame.render_widget(
                        Paragraph::new(Span::styled(val_lbl, theme::pill_subtle_style())),
                        r_val,
                    );
                    frame.render_widget(
                        Paragraph::new(Span::styled(
                            del_lbl,
                            theme::pill_badge_style(theme::DANGER, theme::BG_CARD_INNER),
                        )),
                        r_del,
                    );
                    hit_map.register(r_val, MouseTarget::ProfileCardValidate(abs_idx));
                    hit_map.register(r_del, MouseTarget::ProfileCardDelete(abs_idx));
                    inner.width.saturating_sub(btns_w + 1)
                } else {
                    inner.width
                };

                frame.render_widget(
                    Paragraph::new(Span::styled(
                        theme::truncate_display(&left_meta, usize::from(left_w)),
                        Style::default().fg(theme::TEXT_SECONDARY).bg(bg),
                    ))
                    .style(bg_style),
                    Rect::new(inner.x, row2_y, left_w, 1),
                );
            }

            // 行 3：底部细进度条
            if inner.height >= 3 {
                let bar = theme::progress_bar_line(ratio, w, theme::ACCENT);
                frame.render_widget(
                    Paragraph::new(bar).style(bg_style),
                    Rect::new(inner.x, inner.y + 2, inner.width, 1),
                );
            }
        }
    }
}
