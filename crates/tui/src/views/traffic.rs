//! 页面 5：流量统计大屏（Traffic — 日/周/月 + 双色堆叠柱状图 + 应用/域名/节点三榜）。
//! 由 `cordd` 守护进程持久化 24h 流量账本驱动。

use cordtui_domain::{
    TrafficBucket, TrafficRange, TrafficRankItem, TrafficStatsReport, UiLanguage,
};
use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Paragraph};

use crate::action::TrafficRankDimension;
use crate::hit_map::{HitMap, MouseTarget};
use crate::i18n::t;
use crate::state::AppState;
use crate::theme::{self, icons};

pub fn render(frame: &mut Frame<'_>, area: Rect, state: &mut AppState, hit_map: &mut HitMap) {
    if area.height < 6 || area.width < 16 {
        return;
    }

    let report = state.active_traffic_report();

    let rows = Layout::default()
        .direction(Direction::Vertical)
        .spacing(u16::from(!state.preferences.density.compact()))
        .constraints([
            Constraint::Length((area.height / 2).clamp(5, 15)),
            Constraint::Min(1),
        ])
        .split(area);

    render_top_overview_and_chart(frame, rows[0], state, &report, hit_map);
    render_bottom_rankings(frame, rows[1], state, &report, hit_map);
}

/// 上半区：左侧周期总览 + 代理/直连占比微卡（28%）| 右侧双色堆叠柱状图（72%）
fn render_top_overview_and_chart(
    frame: &mut Frame<'_>,
    area: Rect,
    state: &AppState,
    report: &TrafficStatsReport,
    hit_map: &mut HitMap,
) {
    let block = theme::card_block();
    let inner = block.inner(area);
    frame.render_widget(block, area);
    if inner.height < 3 || inner.width < 16 {
        return;
    }

    let cols = if inner.width >= 56 {
        Layout::default()
            .direction(Direction::Horizontal)
            .spacing(2)
            .constraints([Constraint::Percentage(28), Constraint::Percentage(72)])
            .split(inner)
    } else {
        Layout::default()
            .direction(Direction::Horizontal)
            .spacing(1)
            .constraints([Constraint::Percentage(40), Constraint::Percentage(60)])
            .split(inner)
    };

    render_period_summary(frame, cols[0], state, report);
    render_stacked_bar_chart(frame, cols[1], state, &report.buckets, hit_map);
}

fn render_period_summary(
    frame: &mut Frame<'_>,
    area: Rect,
    state: &AppState,
    report: &TrafficStatsReport,
) {
    let lang = state.language;
    let w = usize::from(area.width);
    if w == 0 || area.height == 0 {
        return;
    }

    // 行 1：周期标题（如 2026年12月 / 今日 / 本周）
    let period_display = format_period_heading(
        report.range,
        state.traffic_view.period_offset,
        &report.period_label,
        lang,
    );
    frame.render_widget(
        Paragraph::new(Span::styled(
            theme::truncate_display(&period_display, w),
            theme::secondary_text_style(),
        ))
        .style(theme::card_style()),
        Rect::new(area.x, area.y, area.width, 1),
    );

    // 行 2：超大加粗总流量
    if area.height >= 2 {
        frame.render_widget(
            Paragraph::new(Span::styled(
                theme::format_bytes(report.total_bytes),
                Style::default()
                    .fg(theme::colors().text_primary)
                    .add_modifier(Modifier::BOLD),
            ))
            .style(theme::card_style()),
            Rect::new(area.x, area.y + 1, area.width, 1),
        );
    }

    // 行 3：DN xx  UP xx
    if area.height >= 3 {
        let line = Line::from(vec![
            Span::styled("DN ", Style::default().fg(theme::colors().success)),
            Span::styled(
                format!("{}  ", theme::format_bytes_compact(report.download_bytes)),
                theme::secondary_text_style(),
            ),
            Span::styled("UP ", Style::default().fg(theme::colors().accent)),
            Span::styled(
                theme::format_bytes_compact(report.upload_bytes),
                theme::secondary_text_style(),
            ),
        ]);
        frame.render_widget(
            Paragraph::new(line).style(theme::card_style()),
            Rect::new(area.x, area.y + 2, area.width, 1),
        );
    }

    // 行 4~5：代理占比文字 + 双色比例条
    if area.height >= 5 {
        let ratio_txt = format!(
            "{}% {}",
            report.proxy_ratio_percent,
            t(lang, "代理", "Proxy")
        );
        frame.render_widget(
            Paragraph::new(Span::styled(
                ratio_txt,
                Style::default()
                    .fg(theme::colors().accent)
                    .add_modifier(Modifier::BOLD),
            ))
            .style(theme::card_style()),
            Rect::new(area.x, area.y + 3, area.width, 1),
        );
        let split_total = report.proxy_bytes.saturating_add(report.direct_bytes);
        let (rp, rd) = if split_total > 0 {
            (
                report.proxy_bytes as f64 / split_total as f64,
                report.direct_bytes as f64 / split_total as f64,
            )
        } else {
            (0.0, 0.0)
        };
        let bar =
            theme::dual_progress_bar_line(rp, rd, w, theme::colors().accent, theme::colors().info);
        frame.render_widget(
            Paragraph::new(bar).style(theme::card_style()),
            Rect::new(area.x, area.y + 4, area.width, 1),
        );
    }

    // 底部并排 2 张微卡：▪ 代理 xx  |  ▪ 直连 xx
    if area.height >= 7 {
        let card_h = 2u16.min(area.height - 5);
        let card_y = area.y + area.height - card_h;
        let pair = Layout::default()
            .direction(Direction::Horizontal)
            .spacing(1)
            .constraints([Constraint::Ratio(1, 2), Constraint::Ratio(1, 2)])
            .split(Rect::new(area.x, card_y, area.width, card_h));

        render_split_micro_card(
            frame,
            pair[0],
            t(lang, "代理", "Proxy"),
            &theme::format_bytes_compact(report.proxy_bytes),
            theme::colors().accent,
        );
        render_split_micro_card(
            frame,
            pair[1],
            t(lang, "直连", "Direct"),
            &theme::format_bytes_compact(report.direct_bytes),
            theme::colors().info,
        );
    }
}

fn render_split_micro_card(
    frame: &mut Frame<'_>,
    rect: Rect,
    label: &str,
    value: &str,
    color: Color,
) {
    frame.render_widget(Block::default().style(theme::inner_card_style()), rect);
    let inner = Rect::new(
        rect.x + 1,
        rect.y,
        rect.width.saturating_sub(2),
        rect.height,
    );
    if inner.width == 0 || inner.height == 0 {
        return;
    }
    let w = usize::from(inner.width);
    let line1 = if theme::display_width(label) + 2 > w {
        Line::from(Span::styled(
            theme::truncate_display(label, usize::from(rect.width)),
            Style::default().fg(color),
        ))
    } else {
        Line::from(vec![
            Span::styled(
                format!("{} ", icons::DOT_SOLID),
                Style::default().fg(color).bg(theme::colors().bg_card_inner),
            ),
            Span::styled(
                theme::truncate_display(label, w.saturating_sub(2)),
                Style::default()
                    .fg(theme::colors().text_secondary)
                    .bg(theme::colors().bg_card_inner),
            ),
        ])
    };
    frame.render_widget(
        Paragraph::new(line1)
            .style(theme::inner_card_style())
            .centered(),
        Rect::new(rect.x, inner.y, rect.width, 1),
    );
    if inner.height >= 2 {
        frame.render_widget(
            Paragraph::new(Span::styled(
                theme::truncate_display(value, w),
                Style::default()
                    .fg(theme::colors().text_primary)
                    .bg(theme::colors().bg_card_inner)
                    .add_modifier(Modifier::BOLD),
            ))
            .style(theme::inner_card_style()),
            Rect::new(inner.x, inner.y + 1, inner.width, 1),
        );
    }
}

/// 右侧真实字符画双色堆叠柱状图（使用纯 ASCII 空格配合背景色堆叠，零模糊宽字符）。
fn render_stacked_bar_chart(
    frame: &mut Frame<'_>,
    area: Rect,
    state: &AppState,
    buckets: &[TrafficBucket],
    hit_map: &mut HitMap,
) {
    let lang = state.language;
    if area.height < 3 || area.width < 8 {
        return;
    }

    let max_bucket = buckets
        .iter()
        .map(TrafficBucket::total_bytes)
        .max()
        .unwrap_or(0);

    // 顶部最大刻度 + 图例
    let scale_label = format!(
        "{} {}",
        t(lang, "峰值刻度", "Max"),
        theme::format_bytes(max_bucket)
    );
    let legend_proxy = format!("{} {}  ", icons::DOT_SOLID, t(lang, "代理", "Proxy"));
    let legend_direct = format!("{} {}", icons::DOT_SOLID, t(lang, "直连", "Direct"));
    let legend_w = theme::display_width(&legend_proxy) + theme::display_width(&legend_direct);
    let scale_w = theme::display_width(&scale_label);
    let w = usize::from(area.width);
    let gap = w.saturating_sub(scale_w + legend_w);

    let header = Line::from(vec![
        Span::styled(scale_label, theme::muted_style()),
        Span::raw(" ".repeat(gap)),
        Span::styled(
            format!("{} ", icons::DOT_SOLID),
            Style::default().fg(theme::colors().accent),
        ),
        Span::styled(
            format!("{}  ", t(lang, "代理", "Proxy")),
            theme::secondary_text_style(),
        ),
        Span::styled(
            format!("{} ", icons::DOT_SOLID),
            Style::default().fg(theme::colors().info),
        ),
        Span::styled(t(lang, "直连", "Direct"), theme::secondary_text_style()),
    ]);
    frame.render_widget(
        Paragraph::new(header).style(theme::card_style()),
        Rect::new(area.x, area.y, area.width, 1),
    );

    let plot_h = area.height.saturating_sub(2);
    let plot_y = area.y + 1;
    let axis_y = area.y + area.height - 1;

    if buckets.is_empty() || plot_h == 0 {
        frame.render_widget(
            Paragraph::new(t(lang, "本期暂无分时记录", "No interval samples yet"))
                .style(theme::muted_style())
                .centered(),
            super::row(area, area.height / 2),
        );
        return;
    }

    let count = buckets.len();
    let avail_w = usize::from(area.width);
    // 用累计比例分配余数，避免月视图右边空出近半图表。
    let visible_buckets = avail_w.min(count);
    let edge = |i: usize| (i * avail_w) / visible_buckets;
    for i in 0..visible_buckets {
        hit_map.register(
            Rect::new(
                area.x + edge(i) as u16,
                plot_y,
                (edge(i + 1) - edge(i)) as u16,
                plot_h + 1,
            ),
            MouseTarget::TrafficBucketBar(i),
        );
    }
    if let Some(bucket) = state
        .traffic_view
        .selected_bucket
        .and_then(|i| buckets.get(i))
    {
        let rect = Rect::new(area.x, area.y, area.width, 1);
        frame.render_widget(ratatui::widgets::Clear, rect);
        frame.render_widget(
            Paragraph::new(format!(
                "[ x ] {}  {}",
                bucket.label,
                theme::format_bytes(bucket.total_bytes())
            ))
            .style(theme::pill_accent_style()),
            rect,
        );
        hit_map.register(rect, MouseTarget::TrafficClearBucketButton);
    }
    for row in 0..plot_h {
        // 自底向上高度索引：bottom=1 .. top=plot_h
        let level_from_bottom = usize::from(plot_h - row);
        let mut spans: Vec<Span<'static>> = Vec::with_capacity(visible_buckets * 2);

        for (i, bucket) in buckets.iter().take(visible_buckets).enumerate() {
            let slot_w = edge(i + 1) - edge(i);
            let bar_w = slot_w.saturating_sub(1).max(1);
            let total = bucket.total_bytes();
            let (total_rows, direct_rows) = if max_bucket == 0 || total == 0 {
                (0usize, 0usize)
            } else {
                let h_tot = ((total as f64 / max_bucket as f64) * f64::from(plot_h))
                    .ceil()
                    .clamp(1.0, f64::from(plot_h)) as usize;
                let h_dir = if bucket.direct_bytes == 0 {
                    0
                } else {
                    ((bucket.direct_bytes as f64 / total as f64) * h_tot as f64)
                        .round()
                        .clamp(0.0, h_tot as f64) as usize
                };
                (h_tot, h_dir)
            };

            let cell_bg = if state.traffic_view.selected_bucket == Some(i) && level_from_bottom == 1
            {
                theme::colors().success
            } else if level_from_bottom <= direct_rows {
                theme::colors().info
            } else if level_from_bottom <= total_rows {
                theme::colors().accent
            } else if level_from_bottom == 1 {
                theme::colors().bg_card_inner
            } else {
                theme::colors().bg_card
            };

            spans.push(Span::styled(
                " ".repeat(bar_w),
                Style::default().bg(cell_bg),
            ));
            let pad = slot_w.saturating_sub(bar_w);
            if pad > 0 {
                spans.push(Span::styled(
                    " ".repeat(pad),
                    Style::default().bg(theme::colors().bg_card),
                ));
            }
        }
        frame.render_widget(
            Paragraph::new(Line::from(spans)).style(theme::card_style()),
            Rect::new(area.x, plot_y + row, area.width, 1),
        );
    }

    // 底部时间刻度行：按槽位精准对齐稀疏刻度（如日 00/06/12/18/23，月 01/06/11/16/21/26/31）
    let mut axis_chars = vec![' '; avail_w];
    let step = match visible_buckets {
        0..=8 => 1,
        9..=16 => 3,
        17..=24 => 6,
        _ => 5,
    };
    for (idx, bucket) in buckets.iter().enumerate().take(visible_buckets) {
        let is_tick = idx % step == 0 || idx + 1 == visible_buckets;
        if !is_tick {
            continue;
        }
        let pos = edge(idx);
        let lbl = &bucket.label;
        if pos + lbl.len() <= avail_w {
            // 避免相邻刻度文字粘连
            let can_place = pos == 0 || axis_chars[pos.saturating_sub(1)] == ' ';
            if can_place {
                for (i, ch) in lbl.chars().enumerate() {
                    if pos + i < avail_w {
                        axis_chars[pos + i] = ch;
                    }
                }
            }
        }
    }
    let axis_str: String = axis_chars.into_iter().collect();
    frame.render_widget(
        Paragraph::new(Span::styled(axis_str, theme::muted_style())).style(theme::card_style()),
        Rect::new(area.x, axis_y, area.width, 1),
    );
}

/// 下半区：3 等分无框排行榜卡片（应用 / 域名 / 节点）
fn render_bottom_rankings(
    frame: &mut Frame<'_>,
    area: Rect,
    state: &AppState,
    report: &TrafficStatsReport,
    hit_map: &mut HitMap,
) {
    let lang = state.language;
    let rank_gap = if area.width >= 110 {
        state.preferences.density.columns()
    } else {
        1
    };
    let cols = Layout::default()
        .direction(Direction::Horizontal)
        .spacing(rank_gap)
        .constraints([
            Constraint::Ratio(1, 3),
            Constraint::Ratio(1, 3),
            Constraint::Ratio(1, 3),
        ])
        .split(area);

    render_rank_card(
        frame,
        cols[0],
        TrafficRankDimension::Apps,
        t(lang, "应用", "Apps"),
        &report.top_apps,
        report.total_app_count,
        t(lang, "全部应用", "All apps"),
        true,
        theme::colors().accent,
        lang,
        hit_map,
    );
    render_rank_card(
        frame,
        cols[1],
        TrafficRankDimension::Domains,
        t(lang, "域名", "Domains"),
        &report.top_domains,
        report.total_domain_count,
        t(lang, "全部域名", "All domains"),
        false,
        theme::colors().info,
        lang,
        hit_map,
    );
    render_rank_card(
        frame,
        cols[2],
        TrafficRankDimension::Nodes,
        t(lang, "节点", "Nodes"),
        &report.top_nodes,
        report.total_node_count,
        t(lang, "全部节点", "All nodes"),
        false,
        theme::colors().success,
        lang,
        hit_map,
    );
}

#[allow(clippy::too_many_arguments)]
fn render_rank_card(
    frame: &mut Frame<'_>,
    area: Rect,
    dimension: TrafficRankDimension,
    title: &str,
    items: &[TrafficRankItem],
    total_count: usize,
    footer_prefix: &str,
    with_initial_badge: bool,
    bar_color: Color,
    lang: crate::UiLanguage,
    hit_map: &mut HitMap,
) {
    let block = theme::card_block();
    let inner = block.inner(area);
    frame.render_widget(block, area);
    if inner.height < 2 || inner.width < 8 {
        return;
    }

    let w = usize::from(inner.width);
    frame.render_widget(
        Paragraph::new(Span::styled(title, theme::heading_style())).style(theme::card_style()),
        Rect::new(inner.x, inner.y, inner.width, 1),
    );

    // 底部汇总行：[ 全部应用 N › ] 注册真实 HitMap 点击弹出明细弹窗
    let has_footer = inner.height >= 4;
    let list_h = if has_footer {
        inner.height.saturating_sub(2)
    } else {
        inner.height.saturating_sub(1)
    };

    if items.is_empty() {
        frame.render_widget(
            Paragraph::new(Span::styled(
                t(lang, "暂无排行样本", "No samples"),
                theme::muted_style(),
            ))
            .style(theme::card_style()),
            Rect::new(inner.x, inner.y + 1, inner.width, 1),
        );
    } else {
        let max_bytes = items.first().map(|i| i.total_bytes).unwrap_or(1).max(1);
        let item_h: u16 = if list_h >= 4 { 2 } else { 1 };
        let max_items = usize::from(list_h / item_h).max(1);

        for (idx, item) in items.iter().take(max_items).enumerate() {
            let y = inner.y + 1 + (idx as u16) * item_h;
            if y >= inner.y + 1 + list_h {
                break;
            }
            hit_map.register(
                Rect::new(inner.x, y, inner.width, item_h),
                MouseTarget::TrafficRankItemRow {
                    dimension,
                    name: item.name.clone(),
                },
            );
            let val = theme::format_bytes_compact(item.total_bytes);
            let vw = theme::display_width(&val);

            let line1 = if with_initial_badge {
                let initial = item
                    .name
                    .chars()
                    .next()
                    .unwrap_or('A')
                    .to_uppercase()
                    .to_string();
                let badge = format!(" {initial} ");
                let bw = theme::display_width(&badge);
                let name_budget = w.saturating_sub(bw + vw + 2);
                let name = theme::truncate_display(&item.name, name_budget);
                let gap = w.saturating_sub(bw + 1 + theme::display_width(&name) + vw);
                Line::from(vec![
                    Span::styled(badge, theme::pill_soft_accent_style()),
                    Span::raw(" "),
                    Span::styled(name, theme::primary_text_style()),
                    Span::raw(" ".repeat(gap)),
                    Span::styled(val, theme::secondary_text_style()),
                ])
            } else {
                let name_budget = w.saturating_sub(vw + 1);
                let name = theme::truncate_display(&item.name, name_budget);
                let gap = w.saturating_sub(theme::display_width(&name) + vw);
                Line::from(vec![
                    Span::styled(name, theme::primary_text_style()),
                    Span::raw(" ".repeat(gap)),
                    Span::styled(val, theme::secondary_text_style()),
                ])
            };
            frame.render_widget(
                Paragraph::new(line1).style(theme::card_style()),
                Rect::new(inner.x, y, inner.width, 1),
            );

            if item_h >= 2 && y + 1 < inner.y + 1 + list_h {
                let ratio = item.total_bytes as f64 / max_bytes as f64;
                let bar = theme::progress_bar_line(ratio, w, bar_color);
                frame.render_widget(
                    Paragraph::new(bar).style(theme::card_style()),
                    Rect::new(inner.x, y + 1, inner.width, 1),
                );
            }
        }
    }

    if has_footer {
        let foot_y = inner.y + inner.height - 1;
        let footer = format!("{footer_prefix} {total_count} {}", icons::CHEVRON_RIGHT);
        let foot_rect = Rect::new(inner.x, foot_y, inner.width, 1);
        frame.render_widget(
            Paragraph::new(Span::styled(
                theme::truncate_display(&footer, w),
                Style::default()
                    .fg(theme::colors().text_secondary)
                    .bg(theme::colors().bg_card),
            ))
            .style(theme::card_style()),
            foot_rect,
        );
        hit_map.register(foot_rect, MouseTarget::TrafficRankDetailButton(dimension));
    }
}

fn format_period_heading(
    range: TrafficRange,
    period_offset: i32,
    raw_label: &str,
    lang: UiLanguage,
) -> String {
    match (range, lang) {
        (TrafficRange::Day, UiLanguage::ZhCn) if period_offset == 0 => {
            format!("今日 {raw_label}")
        }
        (TrafficRange::Day, UiLanguage::EnUs) if period_offset == 0 => {
            format!("Today {raw_label}")
        }
        (TrafficRange::Week, UiLanguage::ZhCn) if period_offset == 0 => {
            format!("本周 {raw_label}")
        }
        (TrafficRange::Week, UiLanguage::EnUs) if period_offset == 0 => {
            format!("This Week {raw_label}")
        }
        (TrafficRange::Month, UiLanguage::ZhCn) => {
            if let Some((year, month)) = raw_label.split_once('-') {
                format!("{year}年{month}月")
            } else {
                raw_label.to_owned()
            }
        }
        _ => raw_label.to_owned(),
    }
}
