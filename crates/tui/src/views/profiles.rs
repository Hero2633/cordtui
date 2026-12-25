//! 页面 3：多配置与订阅管理（Profiles — FlClash 2 列订阅卡片网格）。
//! 激活卡片带左侧 `▌` 指示条与暖橙底色，每卡提供独立可点击 `↻` / `✓` / `×` 快捷按钮、流量进度条与到期天数。

use std::time::{SystemTime, UNIX_EPOCH};

use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;

use crate::hit_map::{HitMap, MouseTarget, ScrollRegion};
use crate::i18n::t;
use crate::state::AppState;
use crate::theme;

const PROFILE_CARD_HEIGHT: u16 = 6;

pub fn render(frame: &mut Frame<'_>, area: Rect, state: &mut AppState, hit_map: &mut HitMap) {
    let lang = state.language;
    if !state.profiles.store_available {
        let block =
            theme::titled_card_block(t(lang, "配置管理（只读）", "Profiles (Read-Only)"), false);
        let inner = block.inner(area);
        frame.render_widget(block, area);
        let text = vec![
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
    let (search_area, grid_area) = if show_search {
        let chunks = Layout::default()
            .direction(Direction::Vertical)
            .constraints([Constraint::Length(1), Constraint::Min(3)])
            .split(area);
        (Some(chunks[0]), chunks[1])
    } else {
        (None, area)
    };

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
        let block = theme::card_block(false);
        let inner = block.inner(grid_area);
        frame.render_widget(block, grid_area);
        frame.render_widget(
            Paragraph::new(Span::styled(
                t(
                    lang,
                    "暂无配置，按 'a' 或点击右上「+ 导入订阅」添加远程订阅或本地 YAML。",
                    "No profiles yet. Press 'a' or click '+ Import' to add a subscription or local YAML.",
                ),
                theme::muted_style(),
            ))
            .style(theme::card_style()),
            inner,
        );
        return;
    }

    let cols: usize = if grid_area.width >= 74 { 2 } else { 1 };
    state.profiles.grid_columns = cols;

    let selected = state.profiles.selected.min(entries.len() - 1);
    let selected_row = selected / cols;
    let total_rows = entries.len().div_ceil(cols);

    let card_h = PROFILE_CARD_HEIGHT.min(grid_area.height).max(3);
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

    let col_w = if cols == 2 {
        grid_area.width.saturating_sub(1) / 2
    } else {
        grid_area.width
    };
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
                .saturating_add((c as u16).saturating_mul(col_w + 1));
            let card_rect = Rect::new(x, y, col_w, actual_h);

            let is_selected = abs_idx == selected;
            let is_active = entry.active;
            let bg = if is_active {
                theme::BG_ACTIVE_TINT
            } else {
                theme::BG_CARD
            };
            let bg_style = Style::default().fg(theme::TEXT_PRIMARY).bg(bg);
            let block = theme::inner_card_block(is_active, is_selected).style(bg_style);
            let inner = block.inner(card_rect);
            frame.render_widget(block, card_rect);
            // 先注册整卡，再注册右上快捷按钮（倒序命中优先按钮）
            hit_map.register(card_rect, MouseTarget::ProfileRow(abs_idx));

            if inner.width < 6 || inner.height == 0 {
                continue;
            }

            // 右上独立可点击按钮：[ ↻ ] [ ✓ ] [ × ]
            let btn_w = 3u16;
            let buttons_total = if inner.width >= 20 { 11u16 } else { 0 };
            if buttons_total > 0 {
                let bx = inner.x + inner.width - buttons_total;
                let r_upd = Rect::new(bx, inner.y, btn_w, 1);
                let r_val = Rect::new(bx + 4, inner.y, btn_w, 1);
                let r_del = Rect::new(bx + 8, inner.y, btn_w, 1);
                frame.render_widget(
                    Paragraph::new(Span::styled(" ↻ ", theme::pill_subtle_style())),
                    r_upd,
                );
                frame.render_widget(
                    Paragraph::new(Span::styled(" ✓ ", theme::pill_subtle_style())),
                    r_val,
                );
                frame.render_widget(
                    Paragraph::new(Span::styled(
                        " × ",
                        theme::pill_badge_style(theme::DANGER, theme::BG_CARD_INNER),
                    )),
                    r_del,
                );
                hit_map.register(r_upd, MouseTarget::ProfileCardUpdate(abs_idx));
                hit_map.register(r_val, MouseTarget::ProfileCardValidate(abs_idx));
                hit_map.register(r_del, MouseTarget::ProfileCardDelete(abs_idx));
            }

            // 行 1：▌ + 名称 + 使用中徽章
            let title_w = inner.width.saturating_sub(buttons_total + 1);
            let mut line1 = Vec::new();
            if is_active {
                line1.push(Span::styled(
                    "▌ ",
                    Style::default().fg(theme::ACCENT).bg(bg),
                ));
            }
            let badge_txt = if is_active {
                format!(" ● {} ", t(lang, "使用中", "Active"))
            } else {
                String::new()
            };
            let badge_w = theme::display_width(&badge_txt);
            let name_budget =
                usize::from(title_w).saturating_sub(if is_active { 2 } else { 0 } + badge_w + 1);
            line1.push(Span::styled(
                theme::truncate_display(&entry.name, name_budget),
                Style::default()
                    .fg(if is_active {
                        theme::ACCENT
                    } else {
                        theme::TEXT_PRIMARY
                    })
                    .bg(bg)
                    .add_modifier(Modifier::BOLD),
            ));
            if is_active {
                line1.push(Span::styled(" ", bg_style));
                line1.push(Span::styled(
                    badge_txt,
                    theme::pill_badge_style(theme::TEXT_ON_ACCENT, theme::SUCCESS),
                ));
            }
            frame.render_widget(
                Paragraph::new(Line::from(line1)).style(bg_style),
                Rect::new(inner.x, inner.y, title_w, 1),
            );

            // 行 2：脱敏来源 + 更新时间
            if inner.height >= 2 {
                let source = entry
                    .source_url
                    .as_deref()
                    .map(theme::redact_source_url)
                    .unwrap_or_else(|| t(lang, "本地文件", "Local YAML").to_owned());
                let updated = entry
                    .updated_at_rfc3339
                    .as_deref()
                    .map(|s| s.chars().take(16).collect::<String>())
                    .unwrap_or_else(|| "-".into());
                let meta = format!("{source}  ·  {updated}");
                frame.render_widget(
                    Paragraph::new(Span::styled(
                        theme::truncate_display(&meta, usize::from(inner.width)),
                        Style::default().fg(theme::TEXT_MUTED).bg(bg),
                    ))
                    .style(bg_style),
                    Rect::new(inner.x, inner.y + 1, inner.width, 1),
                );
            }

            // 行 3：配额与到期天数
            let (ratio, quota_line) = if let Some(info) = &entry.subscription_info {
                let used = info.used_bytes();
                let ratio = if info.total_bytes > 0 {
                    (used as f64 / info.total_bytes as f64).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                let pct = (ratio * 100.0).round() as u32;
                let expire = info
                    .expire_unix
                    .map(|ts| format!(" · {}", format_expire(ts, lang)))
                    .unwrap_or_default();
                (
                    ratio,
                    format!(
                        "{pct}%  {} / {}{expire}",
                        theme::format_bytes(used),
                        theme::format_bytes(info.total_bytes)
                    ),
                )
            } else {
                (
                    0.0,
                    t(
                        lang,
                        "无订阅流量信息（双击或 Enter 激活）",
                        "No quota info (Enter to activate)",
                    )
                    .to_owned(),
                )
            };

            if inner.height >= 3 {
                frame.render_widget(
                    Paragraph::new(Span::styled(
                        theme::truncate_display(&quota_line, usize::from(inner.width)),
                        Style::default().fg(theme::TEXT_SECONDARY).bg(bg),
                    ))
                    .style(bg_style),
                    Rect::new(inner.x, inner.y + 2, inner.width, 1),
                );
            }

            // 行 4：暖琥珀橙细进度条
            if inner.height >= 4 {
                let bar = theme::progress_bar_line(ratio, usize::from(inner.width), theme::ACCENT);
                frame.render_widget(
                    Paragraph::new(bar).style(bg_style),
                    Rect::new(inner.x, inner.y + 3, inner.width, 1),
                );
            }
        }
    }
}

fn format_expire(expire_unix: u64, lang: crate::UiLanguage) -> String {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    if expire_unix <= now {
        return t(lang, "已到期", "Expired").to_owned();
    }
    let days = (expire_unix - now) / 86_400;
    match lang {
        crate::UiLanguage::ZhCn => format!("剩 {days} 天"),
        crate::UiLanguage::EnUs => format!("{days}d left"),
    }
}
