//! 仪表盘（Dashboard）详情弹窗：`MemoryDetailSheet`、`ProfileDetailSheet` 与 `ServiceStatusSheet`。
//! 拆分为独立模块以降低与 `views/modals.rs` 的合并冲突，复用 `centered_rect` 与 `render_modal_shell`。

use std::time::{SystemTime, UNIX_EPOCH};

use cordtui_domain::UiLanguage;
use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;

use crate::hit_map::{HitMap, MouseTarget};
use crate::i18n::t;
use crate::state::AppState;
use crate::theme::{self, icons};
use crate::views::modals::{centered_rect, render_modal_shell};

/// 渲染 `MemoryDetailSheet`：展示 `core.stats(view: "detail")` 实报字段与 `[ 释放内存 ]` 按钮。
pub fn render_memory_detail_modal(
    frame: &mut Frame<'_>,
    full_area: Rect,
    state: &AppState,
    scroll: usize,
    hit_map: &mut HitMap,
) {
    let lang = state.language;
    let popup = centered_rect(full_area, 72, 22);
    let inner = render_modal_shell(
        frame,
        popup,
        t(
            lang,
            "内存详情 (core.stats detail)",
            "Memory Details (core.stats detail)",
        ),
        theme::colors().accent,
        hit_map,
    );
    if inner.height < 4 || inner.width < 16 {
        return;
    }

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .spacing(1)
        .constraints([Constraint::Min(1), Constraint::Length(1)])
        .split(inner);

    let list_area = chunks[0];
    hit_map.register(list_area, MouseTarget::ModalScrollable);

    let mut rows: Vec<(String, String, Style)> = Vec::new();
    let core_bytes = state.overview.current_memory.in_use_bytes;
    let app_bytes = state.overview.app_memory_bytes;
    rows.push((
        t(lang, "核心内存 (RSS)", "Core Memory (RSS)").to_owned(),
        theme::format_bytes(core_bytes),
        theme::primary_text_style().add_modifier(Modifier::BOLD),
    ));
    rows.push((
        t(lang, "客户端内存 (TUI)", "App Memory (TUI)").to_owned(),
        theme::format_bytes(app_bytes),
        Style::default()
            .fg(theme::colors().info)
            .bg(theme::colors().bg_modal),
    ));

    if state.overview.memory_detail_loading {
        rows.push((
            t(lang, "详情状态", "Detail Status").to_owned(),
            t(lang, "加载中...", "Loading...").to_owned(),
            Style::default()
                .fg(theme::colors().warning)
                .bg(theme::colors().bg_modal),
        ));
    } else if let Some(err) = &state.overview.memory_detail_error {
        rows.push((
            t(lang, "详情获取失败", "Detail Fetch Error").to_owned(),
            err.clone(),
            Style::default()
                .fg(theme::colors().danger)
                .bg(theme::colors().bg_modal),
        ));
    } else if let Some(detail) = &state.overview.memory_detail {
        fn push_bytes(rows: &mut Vec<(String, String, Style)>, label: &str, value: Option<u64>) {
            if let Some(bytes) = value {
                rows.push((
                    label.to_owned(),
                    theme::format_bytes(bytes),
                    theme::secondary_text_style(),
                ));
            }
        }
        fn push_count(rows: &mut Vec<(String, String, Style)>, label: &str, value: Option<u64>) {
            if let Some(n) = value {
                rows.push((
                    label.to_owned(),
                    n.to_string(),
                    theme::secondary_text_style(),
                ));
            }
        }
        fn push_budget(
            rows: &mut Vec<(String, String, Style)>,
            label: &str,
            budget: Option<cordtui_domain::MemoryBudget>,
        ) {
            if let Some(b) = budget {
                rows.push((
                    label.to_owned(),
                    format!(
                        "{} / {}",
                        theme::format_bytes_compact(b.used),
                        theme::format_bytes_compact(b.limit)
                    ),
                    theme::secondary_text_style(),
                ));
            }
        }

        rows.push((
            t(lang, "详情快照 RSS", "Detail Snapshot RSS").to_owned(),
            theme::format_bytes(detail.rss_bytes),
            theme::primary_text_style(),
        ));
        push_bytes(
            &mut rows,
            t(lang, "匿名页 RSS (anon)", "RSS Anon"),
            detail.rss_anon_bytes,
        );
        push_bytes(
            &mut rows,
            t(lang, "文件页 RSS (file)", "RSS File"),
            detail.rss_file_bytes,
        );
        push_bytes(
            &mut rows,
            t(lang, "共享页 RSS (shmem)", "RSS Shmem"),
            detail.rss_shmem_bytes,
        );
        push_bytes(
            &mut rows,
            t(lang, "物理占用 (footprint)", "Physical Footprint"),
            detail.physical_footprint_bytes,
        );
        push_bytes(
            &mut rows,
            t(lang, "私有提交 (commit)", "Private Commit"),
            detail.private_commit_bytes,
        );
        push_bytes(
            &mut rows,
            t(lang, "原生堆在用 (native heap)", "Native Heap In-Use"),
            detail.native_heap_in_use_bytes,
        );
        push_bytes(
            &mut rows,
            t(lang, "原生堆保留 (reserved)", "Native Heap Reserved"),
            detail.native_heap_reserved_bytes,
        );
        push_bytes(
            &mut rows,
            t(lang, "共享空闲缓冲 (shared idle)", "Shared Idle Buffers"),
            detail.shared_idle_bytes,
        );
        push_budget(
            &mut rows,
            t(lang, "MITM 抓包缓冲 (capture)", "MITM Capture Buffer"),
            detail.mitm_capture,
        );
        push_budget(
            &mut rows,
            t(lang, "MITM 正文缓冲 (body)", "MITM Body Buffer"),
            detail.mitm_body,
        );
        push_count(
            &mut rows,
            t(lang, "MITM 缓存叶证书数", "MITM Cached Leaves"),
            detail.mitm_cached_leaf_count,
        );
        push_bytes(
            &mut rows,
            t(lang, "MITM 叶证书 DER 字节", "MITM Leaf DER Bytes"),
            detail.mitm_cached_leaf_der_bytes,
        );
        push_count(
            &mut rows,
            t(lang, "活跃连接数", "Open Connections"),
            detail.connections_open,
        );
        push_count(
            &mut rows,
            t(lang, "UDP 流数量", "UDP Flows"),
            detail.udp_flows,
        );
        push_count(
            &mut rows,
            t(lang, "NAT 槽位", "NAT Slots"),
            detail.nat_slots,
        );
        push_bytes(
            &mut rows,
            t(lang, "连接记录估算", "Connection Records (est.)"),
            detail.connection_record_estimated_bytes,
        );
        push_bytes(
            &mut rows,
            t(lang, "UDP 状态估算", "UDP State (est.)"),
            detail.udp_state_estimated_bytes,
        );
        push_budget(
            &mut rows,
            t(lang, "DNS 主缓存预算", "DNS Main Cache Budget"),
            detail.dns_main_cache,
        );
        push_count(
            &mut rows,
            t(lang, "DNS 缓存条目", "DNS Cache Entries"),
            detail.dns_cache_entries,
        );
        push_bytes(
            &mut rows,
            t(lang, "DNS 缓存估算", "DNS Cache Storage (est.)"),
            detail.dns_cache_storage_estimated_bytes,
        );
        push_budget(
            &mut rows,
            t(lang, "Fake-IP v4 预算", "Fake-IP v4 Budget"),
            detail.dns_fake_ip_v4,
        );
        push_budget(
            &mut rows,
            t(lang, "Fake-IP v6 预算", "Fake-IP v6 Budget"),
            detail.dns_fake_ip_v6,
        );
        push_bytes(
            &mut rows,
            t(lang, "Fake-IP 存储估算", "Fake-IP Storage (est.)"),
            detail.dns_fake_ip_storage_estimated_bytes,
        );
        push_bytes(
            &mut rows,
            t(lang, "规则主表内存", "Rules Main Table"),
            detail.rules_main_table_bytes,
        );
        push_count(
            &mut rows,
            t(lang, "主规则数量", "Main Rules Count"),
            detail.rules_main_count,
        );
        push_bytes(
            &mut rows,
            t(lang, "规则程序估算", "Rules Program (est.)"),
            detail.rules_program_estimated_bytes,
        );
        push_bytes(
            &mut rows,
            t(lang, "规则集估算", "Rule Providers (est.)"),
            detail.rules_provider_estimated_bytes,
        );
        push_count(
            &mut rows,
            t(lang, "规则集数量", "Rule Providers Count"),
            detail.rules_provider_count,
        );
        push_bytes(
            &mut rows,
            t(lang, "Tailscale Go 内存", "Tailscale Go Heap"),
            detail.tailscale_go_bytes,
        );
        push_count(
            &mut rows,
            t(lang, "运行时工作线程", "Runtime Workers"),
            detail.runtime_workers,
        );
        push_count(
            &mut rows,
            t(lang, "运行时活跃任务", "Runtime Alive Tasks"),
            detail.runtime_alive_tasks,
        );
        push_count(
            &mut rows,
            t(lang, "全局队列深度", "Runtime Queue Depth"),
            detail.runtime_global_queue_depth,
        );
    } else {
        rows.push((
            t(lang, "提示", "Note").to_owned(),
            t(
                lang,
                "内核未返回分项内存详情，请点击刷新重试",
                "No detailed breakdown returned; click Refresh",
            )
            .to_owned(),
            theme::muted_style(),
        ));
    }

    render_kv_rows(frame, list_area, &rows, scroll);

    // 底栏操作按钮：[ 释放内存 ] [ 刷新 ] [ 关闭 (Esc) ]
    render_action_bar(
        frame,
        chunks[1],
        &[
            (
                if state.overview.releasing_memory {
                    format!("[ {} ]", t(lang, "释放中...", "Releasing..."))
                } else {
                    format!("[ {} ]", t(lang, "释放内存", "Release Memory"))
                },
                theme::pill_accent_style(),
                MouseTarget::OverviewReleaseMemoryButton,
            ),
            (
                format!("[ {} ]", t(lang, "刷新", "Refresh")),
                theme::pill_subtle_style(),
                MouseTarget::OverviewRefreshMemoryDetailButton,
            ),
            (
                format!("[ {} (Esc) ]", t(lang, "关闭", "Close")),
                theme::pill_subtle_style(),
                MouseTarget::ModalCancel,
            ),
        ],
        hit_map,
    );
}

/// 渲染 `ProfileDetailSheet`：展示激活配置的订阅详情、配额/到期警示与统计摘要。
pub fn render_profile_detail_modal(
    frame: &mut Frame<'_>,
    full_area: Rect,
    state: &AppState,
    scroll: usize,
    hit_map: &mut HitMap,
) {
    let lang = state.language;
    let popup = centered_rect(full_area, 72, 20);
    let inner = render_modal_shell(
        frame,
        popup,
        t(lang, "配置详情", "Profile Details"),
        theme::colors().accent,
        hit_map,
    );
    if inner.height < 4 || inner.width < 16 {
        return;
    }

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .spacing(1)
        .constraints([Constraint::Min(1), Constraint::Length(1)])
        .split(inner);

    let list_area = chunks[0];
    hit_map.register(list_area, MouseTarget::ModalScrollable);

    let active = state
        .profiles
        .entries
        .iter()
        .find(|p| p.active)
        .or_else(|| state.profiles.entries.first());

    let mut rows: Vec<(String, String, Style)> = Vec::new();
    if let Some(profile) = active {
        rows.push((
            t(lang, "配置名称", "Name").to_owned(),
            profile.name.clone(),
            theme::primary_text_style().add_modifier(Modifier::BOLD),
        ));
        rows.push((
            t(lang, "配置 ID", "ID").to_owned(),
            profile.id.clone(),
            theme::secondary_text_style(),
        ));
        let source_type = if profile.source_url.is_some() {
            t(lang, "远程订阅", "Remote Subscription")
        } else {
            t(lang, "本地文件", "Local File")
        };
        rows.push((
            t(lang, "来源类型", "Source Type").to_owned(),
            source_type.to_owned(),
            theme::secondary_text_style(),
        ));
        if let Some(url) = &profile.source_url {
            rows.push((
                t(lang, "订阅地址 (已脱敏)", "Source URL (redacted)").to_owned(),
                theme::redact_source_url(url),
                theme::muted_style(),
            ));
        }
        rows.push((
            t(lang, "最近更新", "Updated At").to_owned(),
            profile
                .updated_at_rfc3339
                .clone()
                .unwrap_or_else(|| "-".to_owned()),
            theme::secondary_text_style(),
        ));

        if let Some(info) = &profile.subscription_info {
            let used = info.used_bytes();
            if info.total_bytes > 0 {
                let ratio = (used as f64 / info.total_bytes as f64).clamp(0.0, 1.0);
                let pct = (ratio * 100.0).round() as u32;
                let quota_style = if ratio >= 0.90 {
                    Style::default()
                        .fg(theme::colors().danger)
                        .bg(theme::colors().bg_modal)
                        .add_modifier(Modifier::BOLD)
                } else {
                    theme::primary_text_style()
                };
                let warn_suffix = if ratio >= 0.90 {
                    t(lang, "  [高用量告警 >=90%]", "  [High Usage >=90%]")
                } else {
                    ""
                };
                rows.push((
                    t(lang, "流量配额", "Traffic Quota").to_owned(),
                    format!(
                        "{pct}% ({} / {}){warn_suffix}",
                        theme::format_bytes_compact(used),
                        theme::format_bytes_compact(info.total_bytes)
                    ),
                    quota_style,
                ));
            }
            rows.push((
                t(lang, "上传 / 下载", "Upload / Download").to_owned(),
                format!(
                    "{} / {}",
                    theme::format_bytes_compact(info.upload_bytes),
                    theme::format_bytes_compact(info.download_bytes)
                ),
                theme::secondary_text_style(),
            ));
            if let Some(exp) = info.expire_unix {
                let (label, color) = expire_status(exp, lang);
                rows.push((
                    t(lang, "到期状态", "Expiration").to_owned(),
                    label,
                    Style::default()
                        .fg(color)
                        .bg(theme::colors().bg_modal)
                        .add_modifier(Modifier::BOLD),
                ));
            }
        } else {
            rows.push((
                t(lang, "流量配额", "Traffic Quota").to_owned(),
                t(lang, "无配额元数据", "No quota metadata").to_owned(),
                theme::muted_style(),
            ));
        }

        // 统计摘要：策略组 / 节点 / 规则
        rows.push((
            t(lang, "策略组数量", "Proxy Groups").to_owned(),
            state.proxies.catalog.groups.len().to_string(),
            theme::secondary_text_style(),
        ));
        rows.push((
            t(lang, "节点数量", "Proxy Nodes").to_owned(),
            state.proxies.catalog.nodes.len().to_string(),
            theme::secondary_text_style(),
        ));
        rows.push((
            t(lang, "规则数量", "Rules").to_owned(),
            state.tools.rules.len().to_string(),
            theme::secondary_text_style(),
        ));
    } else {
        rows.push((
            t(lang, "状态", "Status").to_owned(),
            t(lang, "尚未导入任何配置", "No profile imported yet").to_owned(),
            Style::default()
                .fg(theme::colors().warning)
                .bg(theme::colors().bg_modal),
        ));
    }

    render_kv_rows(frame, list_area, &rows, scroll);

    let mut buttons = Vec::new();
    if active.is_some_and(|p| p.source_url.is_some()) {
        buttons.push((
            format!("[ {} ]", t(lang, "更新", "Update")),
            theme::pill_accent_style(),
            MouseTarget::OverviewUpdateActiveProfile,
        ));
    }
    buttons.push((
        format!("[ {} ]", t(lang, "打开配置页", "Open Profiles")),
        theme::pill_subtle_style(),
        MouseTarget::Tab(crate::action::Tab::Profiles),
    ));
    buttons.push((
        format!("[ {} (Esc) ]", t(lang, "关闭", "Close")),
        theme::pill_subtle_style(),
        MouseTarget::ModalCancel,
    ));
    render_action_bar(frame, chunks[1], &buttons, hit_map);
}

/// 渲染 `ServiceStatusSheet`：展示全量服务探测结果与单条复测按钮（未提供字段如实标注）。
pub fn render_service_status_modal(
    frame: &mut Frame<'_>,
    full_area: Rect,
    state: &AppState,
    scroll: usize,
    hit_map: &mut HitMap,
) {
    let lang = state.language;
    let popup = centered_rect(full_area, 80, 22);
    let inner = render_modal_shell(
        frame,
        popup,
        t(lang, "服务状态详情", "Service Status Details"),
        theme::colors().accent,
        hit_map,
    );
    if inner.height < 4 || inner.width < 20 {
        return;
    }

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .spacing(1)
        .constraints([
            Constraint::Length(1),
            Constraint::Min(1),
            Constraint::Length(1),
        ])
        .split(inner);

    frame.render_widget(
        Paragraph::new(Span::styled(
            t(
                lang,
                "说明：当前探针模型仅采集可达性与延迟，出口 IP / 地区 / 回退节点为「未提供」",
                "Note: Current probe reports reachability & latency only; Exit IP / Region / Fallback are N/A",
            ),
            theme::muted_style(),
        ))
        .style(theme::modal_style()),
        chunks[0],
    );

    let list_area = chunks[1];
    hit_map.register(list_area, MouseTarget::ModalScrollable);
    let probes = &state.overview.service_probes;

    if probes.is_empty() {
        frame.render_widget(
            Paragraph::new(Span::styled(
                t(lang, "未配置服务探测目标", "No service probe targets"),
                theme::muted_style(),
            ))
            .style(theme::modal_style()),
            list_area,
        );
    } else {
        // 每项服务占 2 行（第 1 行状态/延迟/复测按钮，第 2 行 URL 与未提供元信息）
        let stride: u16 = 2;
        let visible_items = usize::from(list_area.height / stride).max(1);
        let start = scroll.min(probes.len().saturating_sub(visible_items));

        for (slot, (idx, item)) in probes
            .iter()
            .enumerate()
            .skip(start)
            .take(visible_items)
            .enumerate()
        {
            let y = list_area.y + (slot as u16) * stride;
            if y >= list_area.y + list_area.height {
                break;
            }
            let (dot_color, val_text) = if state.overview.service_probing && item.delay_ms.is_none()
            {
                (
                    theme::colors().warning,
                    t(lang, "测速中", "Probing").to_owned(),
                )
            } else if item.ok {
                let ms = item.delay_ms.unwrap_or(0);
                let col = if ms < 150 {
                    theme::colors().success
                } else if ms <= 400 {
                    theme::colors().warning
                } else {
                    theme::colors().danger
                };
                (col, format!("{ms}ms"))
            } else {
                (
                    theme::colors().danger,
                    t(lang, "超时/失败", "Timeout").to_owned(),
                )
            };

            let retest_label = format!("[ {} ]", t(lang, "复测", "Retest"));
            let retest_w = theme::display_width(&retest_label) as u16;
            let val_w = theme::display_width(&val_text) as u16;
            let left_w = list_area
                .width
                .saturating_sub(retest_w.saturating_add(val_w).saturating_add(4));

            let name_disp =
                theme::truncate_display(&item.name, usize::from(left_w.saturating_sub(2)));
            let line1_rect = Rect::new(list_area.x, y, left_w, 1);
            frame.render_widget(
                Paragraph::new(Line::from(vec![
                    Span::styled(
                        format!("{} ", icons::DOT_SOLID),
                        Style::default().fg(dot_color).bg(theme::colors().bg_modal),
                    ),
                    Span::styled(
                        name_disp,
                        theme::primary_text_style().add_modifier(Modifier::BOLD),
                    ),
                ]))
                .style(theme::modal_style()),
                line1_rect,
            );

            let val_x = list_area.x + list_area.width - retest_w - val_w - 2;
            frame.render_widget(
                Paragraph::new(Span::styled(
                    val_text,
                    Style::default()
                        .fg(dot_color)
                        .bg(theme::colors().bg_modal)
                        .add_modifier(Modifier::BOLD),
                )),
                Rect::new(val_x, y, val_w, 1),
            );

            let retest_rect = Rect::new(list_area.x + list_area.width - retest_w, y, retest_w, 1);
            frame.render_widget(
                Paragraph::new(Span::styled(retest_label, theme::pill_subtle_style())),
                retest_rect,
            );
            hit_map.register(retest_rect, MouseTarget::OverviewRetestService(idx));

            if y + 1 < list_area.y + list_area.height {
                let meta = format!(
                    "  {}  {}  {}: {}  {}: {}  {}: {}",
                    theme::truncate_display(&item.url, 32),
                    icons::PIPE,
                    t(lang, "出口", "Exit"),
                    t(lang, "未提供", "N/A"),
                    t(lang, "地区", "Region"),
                    t(lang, "未提供", "N/A"),
                    t(lang, "回退", "Fallback"),
                    t(lang, "未提供", "N/A"),
                );
                frame.render_widget(
                    Paragraph::new(Span::styled(
                        theme::truncate_display(&meta, usize::from(list_area.width)),
                        theme::muted_style(),
                    ))
                    .style(theme::modal_style()),
                    Rect::new(list_area.x, y + 1, list_area.width, 1),
                );
            }
        }
    }

    render_action_bar(
        frame,
        chunks[2],
        &[
            (
                format!("[ {} ]", t(lang, "全部测速", "Test All")),
                theme::pill_accent_style(),
                MouseTarget::OverviewRefreshProbes,
            ),
            (
                format!("[ {} (Esc) ]", t(lang, "关闭", "Close")),
                theme::pill_subtle_style(),
                MouseTarget::ModalCancel,
            ),
        ],
        hit_map,
    );
}

pub(crate) fn expire_status(expire_unix: u64, lang: UiLanguage) -> (String, ratatui::style::Color) {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    if expire_unix <= now {
        return (
            t(lang, "已到期", "Expired").to_owned(),
            theme::colors().danger,
        );
    }
    let days = (expire_unix - now) / 86_400;
    let label = match lang {
        UiLanguage::ZhCn => format!("剩余 {days} 天"),
        UiLanguage::EnUs => format!("{days}d left"),
    };
    let color = if days <= 7 {
        theme::colors().warning
    } else {
        theme::colors().text_muted
    };
    (label, color)
}

fn render_kv_rows(
    frame: &mut Frame<'_>,
    area: Rect,
    rows: &[(String, String, Style)],
    scroll: usize,
) {
    let visible = usize::from(area.height);
    let start = scroll.min(rows.len().saturating_sub(visible));
    let w = usize::from(area.width);
    for (idx, (key, val, val_style)) in rows.iter().skip(start).take(visible).enumerate() {
        let row_rect = Rect::new(area.x, area.y + idx as u16, area.width, 1);
        let key_budget = (w / 2).min(28);
        let key_txt = theme::truncate_display(key, key_budget);
        let key_w = theme::display_width(&key_txt);
        let val_budget = w.saturating_sub(key_w + 2);
        let val_txt = theme::truncate_display(val, val_budget);
        let val_w = theme::display_width(&val_txt);
        let gap = w.saturating_sub(key_w + val_w);
        let line = Line::from(vec![
            Span::styled(key_txt, theme::muted_style()),
            Span::raw(" ".repeat(gap)),
            Span::styled(val_txt, *val_style),
        ]);
        frame.render_widget(Paragraph::new(line).style(theme::modal_style()), row_rect);
    }
}

fn render_action_bar(
    frame: &mut Frame<'_>,
    area: Rect,
    buttons: &[(String, Style, MouseTarget)],
    hit_map: &mut HitMap,
) {
    let mut x = area.x.saturating_add(area.width);
    for (label, style, target) in buttons.iter().rev() {
        let w = (theme::display_width(label) as u16).min(x.saturating_sub(area.x));
        if w == 0 {
            break;
        }
        x = x.saturating_sub(w);
        let rect = Rect::new(x, area.y, w, 1);
        frame.render_widget(Paragraph::new(Span::styled(label.clone(), *style)), rect);
        hit_map.register(rect, target.clone());
        x = x.saturating_sub(1);
    }
}
