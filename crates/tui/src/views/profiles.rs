//! 配置列表与订阅管理。
use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Paragraph};

use crate::hit_map::{HitMap, MouseTarget, ScrollRegion};
use crate::i18n::t;
use crate::state::AppState;
use crate::theme::{self, icons};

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
                    .fg(theme::colors().warning)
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
                format!("E {}", t(lang, "扩展", "Extend")),
                MouseTarget::ProfileExtensionButton,
            ),
            (
                format!("S {}", t(lang, "分享", "Share")),
                MouseTarget::ProfileLinksButton,
            ),
            (
                format!("e {}", t(lang, "编辑", "Edit")),
                MouseTarget::ProfileEditButton,
            ),
            (
                format!("p {}", t(lang, "预览", "Preview")),
                MouseTarget::ProfilePreviewButton,
            ),
            (
                format!("x {}", t(lang, "导出", "Export")),
                MouseTarget::ProfileExportButton,
            ),
            (
                format!("K {}", t(lang, "上移", "Up")),
                MouseTarget::ProfileMoveUpButton,
            ),
            (
                format!("J {}", t(lang, "下移", "Down")),
                MouseTarget::ProfileMoveDownButton,
            ),
        ];
        let mut bx = bar.x;
        let max_bx = bar.x.saturating_add(bar.width);
        for (lbl, target) in actions {
            let lbl = if bar.width < 72 {
                lbl.split_once(' ')
                    .map_or_else(|| lbl.clone(), |(_, name)| name.into())
            } else {
                lbl
            };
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
            Paragraph::new(Span::styled(
                label,
                Style::default().fg(theme::colors().accent),
            )),
            bar,
        );
    }

    hit_map.register(grid_area, MouseTarget::ScrollArea(ScrollRegion::Profiles));

    state.profiles.grid_columns = 1;
    let total = state.profiles.matching_count();
    if total == 0 {
        let block = theme::card_block();
        let inner = block.inner(grid_area);
        frame.render_widget(block, grid_area);
        frame.render_widget(
            Paragraph::new(Span::styled(
                if state.profiles.load_error.is_some() && state.profiles.entries.is_empty() {
                    t(
                        lang,
                        "配置加载失败，按 r 重试",
                        "Profiles unavailable. Press r to retry.",
                    )
                } else if !state.profiles.loaded && state.profiles.entries.is_empty() {
                    t(lang, "正在读取配置…", "Loading profiles…")
                } else if show_search {
                    t(
                        lang,
                        "无匹配配置，Esc 清除过滤",
                        "No results. Esc clears the filter.",
                    )
                } else {
                    t(
                        lang,
                        "按 a 导入订阅，或点击上方导入文件。",
                        "Press a to import a URL or choose Import File.",
                    )
                },
                theme::muted_style(),
            ))
            .style(theme::card_style()),
            inner,
        );
        return;
    }

    let selected = state.profiles.selected.min(total - 1);
    let density = state.preferences.density;
    let stride = if density.compact() {
        3
    } else if grid_area.height >= 20 && density.comfortable() {
        5
    } else {
        4
    };
    let inset = u16::from(stride > 3);
    let visible = (grid_area.height / stride).max(1) as usize;
    let scroll = super::compute_scroll_offset(selected, state.profiles.scroll, visible, total);

    for (abs_idx, entry) in state
        .profiles
        .filtered_entries()
        .enumerate()
        .skip(scroll)
        .take(visible)
    {
        let y = grid_area.y + (abs_idx - scroll) as u16 * stride;
        let card_rect =
            Rect::new(grid_area.x, y + inset, grid_area.width, 3).intersection(grid_area);
        if card_rect.is_empty() {
            break;
        }
        let is_selected = abs_idx == selected;
        let is_active = entry.active;
        let bg = if is_selected {
            theme::colors().bg_active_tint
        } else if is_active {
            theme::colors().bg_card_inner
        } else {
            theme::colors().bg_card
        };
        let bg_style = Style::default().fg(theme::colors().text_primary).bg(bg);
        frame.render_widget(Block::default().style(bg_style), card_rect);
        hit_map.register(card_rect, MouseTarget::ProfileRow(abs_idx));

        if is_selected {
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
            format!(" ✓ {}", t(lang, "生效", "Active"))
        } else {
            format!(" {} › ", t(lang, "启用", "Activate"))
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
                    theme::colors().accent
                } else {
                    theme::colors().text_primary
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
                Style::default().fg(theme::colors().info).bg(bg),
            ));
        }
        if !updated_short.is_empty() {
            line1.push(Span::styled(
                updated_short,
                Style::default().fg(theme::colors().text_muted).bg(bg),
            ));
        }
        if is_active {
            line1.push(Span::styled(
                check_str,
                Style::default()
                    .fg(theme::colors().accent)
                    .bg(bg)
                    .add_modifier(Modifier::BOLD),
            ));
        } else {
            let size = theme::display_width(&check_str) as u16;
            if inner.width >= size {
                hit_map.register(
                    Rect::new(inner.right() - size, inner.y, size, 1),
                    MouseTarget::ProfileActivate(abs_idx),
                );
            }
            line1.push(Span::styled(check_str, theme::pill_active_tint_style()));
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
            let (upd_lbl, target) = if is_remote {
                (
                    t(lang, " 更新 ", " Update "),
                    MouseTarget::ProfileCardUpdate(abs_idx),
                )
            } else {
                (
                    t(lang, " n 节点同步 ", " n Node sync "),
                    MouseTarget::ProfileNodeSync(abs_idx),
                )
            };
            let val_lbl = format!(" {} ", t(lang, "校验", "Validate"));
            let del_lbl = format!(" {} ", t(lang, "删除", "Delete"));
            let uw = theme::display_width(upd_lbl) as u16;
            let vw = theme::display_width(&val_lbl) as u16;
            let dw = theme::display_width(&del_lbl) as u16;
            let btns_w = uw + vw + dw + 2;

            let left_w = if inner.width > btns_w + 4 {
                let mut bx = inner.x + inner.width - btns_w;
                let r_upd = Rect::new(bx, row2_y, uw, 1);
                frame.render_widget(
                    Paragraph::new(Span::styled(upd_lbl, theme::pill_subtle_style())),
                    r_upd,
                );
                hit_map.register(r_upd, target);
                bx += uw + 1;
                let r_val = Rect::new(bx, row2_y, vw, 1);
                let r_del = Rect::new(bx + vw + 1, row2_y, dw, 1);
                frame.render_widget(
                    Paragraph::new(Span::styled(val_lbl, theme::pill_subtle_style())),
                    r_val,
                );
                frame.render_widget(
                    Paragraph::new(Span::styled(
                        del_lbl,
                        theme::pill_badge_style(
                            theme::colors().danger,
                            theme::colors().bg_card_inner,
                        ),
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
                    Style::default().fg(theme::colors().text_secondary).bg(bg),
                ))
                .style(bg_style),
                Rect::new(inner.x, row2_y, left_w, 1),
            );
        }

        // 行 3：底部细进度条
        if inner.height >= 3 {
            let line = super::row(inner, 2);
            let schedule = if entry.source_url.is_none() {
                t(lang, "本地配置，不自动下载", "Local profile, no downloads").to_owned()
            } else {
                let name = t(lang, "自动更新", "Updates");
                let value = match (entry.auto_update, entry.auto_update_interval_minutes) {
                    (Some(false), _) => t(lang, "关闭", "Off").to_owned(),
                    (_, Some(minutes)) => format!("{minutes} min"),
                    _ => t(lang, "跟随全局", "Global").to_owned(),
                };
                format!("{name}  {value}")
            };
            let schedule_w = theme::display_width(&schedule).min(w);
            if entry.subscription_info.is_some() && w > schedule_w + 8 {
                let bar = theme::progress_bar_line(
                    ratio,
                    (w - schedule_w - 3).min(60),
                    theme::colors().download,
                );
                frame.render_widget(Paragraph::new(bar).style(bg_style), line);
            }
            frame.render_widget(
                Paragraph::new(schedule)
                    .right_aligned()
                    .style(theme::muted_style().bg(bg)),
                super::section(line, (w - schedule_w) as u16, schedule_w as u16),
            );
        }
    }
    state.profiles.scroll = scroll;
}
