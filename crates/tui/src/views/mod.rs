//! 六页共享的响应式导航、上下文操作和弹层。
pub mod backup;
pub mod config_overrides;
mod editor;
pub mod mitm;
pub mod modals;
mod node_sync;
pub mod overview;
pub mod overview_modals;
pub mod profile_modals;
pub mod profiles;
pub mod proxies;
pub mod requests;
pub mod requests_detail;
pub mod tailnet;
pub mod tools;
pub mod traffic;

use cordtui_domain::{TrafficRange, UiLanguage};
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Paragraph};

use crate::action::{Tab, ToolsSubpage};
use crate::hit_map::{HitMap, MouseTarget};
use crate::i18n::{self, t};
use crate::state::{AppState, StatusTone};
use crate::theme::{self, icons};

/// 标题栏右侧可点击胶囊按钮定义。
pub(crate) struct HeaderPill {
    pub label: String,
    pub style: Style,
    pub target: MouseTarget,
}

/// 根据当前列表长度、选中下标与视口高度计算滚动偏移，确保选中项始终可见。
pub(crate) fn compute_scroll_offset(
    selected: usize,
    current_scroll: usize,
    viewport_height: usize,
    total_len: usize,
) -> usize {
    if viewport_height == 0 || total_len <= viewport_height {
        return 0;
    }
    let max_scroll = total_len.saturating_sub(viewport_height);
    let mut scroll = current_scroll.min(max_scroll);
    if selected < scroll {
        scroll = selected;
    } else if selected >= scroll + viewport_height {
        scroll = selected + 1 - viewport_height;
    }
    scroll.min(max_scroll)
}

/// 在指定区域右对齐绘制一组胶囊按钮，并按真实显示列宽注册 `HitMap`。
pub(crate) fn render_pills_right(
    frame: &mut Frame<'_>,
    area: Rect,
    pills: &[HeaderPill],
    hit_map: &mut HitMap,
) -> u16 {
    if area.width == 0 || area.height == 0 {
        return 0;
    }
    let mut right = area.x.saturating_add(area.width);
    let mut used = 0u16;
    for pill in pills.iter().rev() {
        let w = (theme::display_width(&pill.label) as u16).min(area.width);
        if w == 0 || right < area.x.saturating_add(w) {
            break;
        }
        right -= w;
        let rect = Rect::new(right, area.y, w, 1);
        frame.render_widget(
            Paragraph::new(Span::styled(pill.label.as_str(), pill.style)),
            rect,
        );
        hit_map.register(rect, pill.target.clone());
        used = used.saturating_add(w);
        if right > area.x {
            right -= 1;
            used = used.saturating_add(1);
        }
    }
    used
}

/// 顶层渲染入口：每帧先清空 `HitMap`，再按绘制顺序渲染并注册可点击区域。
pub fn render(frame: &mut Frame<'_>, state: &mut AppState, hit_map: &mut HitMap) {
    theme::with_palette(state.preferences.palette, state.modal.is_some(), || {
        render_frame(frame, state, hit_map);
    });
    if hit_map.hover().is_some() {
        theme::with_palette(state.preferences.palette, false, || {
            hit_map.paint_hover(frame.buffer_mut())
        });
    }
}

fn render_frame(frame: &mut Frame<'_>, state: &mut AppState, hit_map: &mut HitMap) {
    hit_map.clear();
    let area = frame.area();
    frame.render_widget(Block::default().style(theme::canvas_style()), area);

    if area.width < 12 || area.height < 5 {
        let msg = Paragraph::new(Span::styled("Terminal too small", theme::muted_style()));
        frame.render_widget(msg, area);
        return;
    }

    let side = area.width >= 100;
    let density = state.preferences.density;
    let width = if side { 16 + density.columns() } else { 0 };
    let pad = if side { density.columns() } else { 1 };
    let nav_h = if side { 0 } else { 1 };
    let margin = u16::from(area.height >= 30 && density.comfortable());
    let gap = u16::from(area.height >= 22 && !density.compact());
    let body = Rect::new(
        area.x + width + pad,
        area.y + nav_h + margin,
        area.width - width - pad * 2,
        area.height - nav_h - margin,
    );
    let header = row(body, 0);
    let bottom_area = row(body, body.height - 1 - margin);
    let content = Rect::new(
        body.x,
        body.y + 1 + gap,
        body.width,
        bottom_area.y.saturating_sub(body.y + 1 + gap * 2),
    );
    let nav = if side {
        Rect::new(area.x, area.y, width, area.height)
    } else {
        row(area, 0)
    };
    render_navigation(frame, nav, state, side, hit_map);
    render_page_header(frame, header, state, hit_map);

    match state.active_tab {
        Tab::Dashboard => overview::render(frame, content, state, hit_map),
        Tab::Proxies => proxies::render(frame, content, state, hit_map),
        Tab::Profiles => profiles::render(frame, content, state, hit_map),
        Tab::Requests => requests::render(frame, content, state, hit_map),
        Tab::Traffic => traffic::render(frame, content, state, hit_map),
        Tab::Tools => tools::render(frame, content, state, hit_map),
    }

    render_bottom_bar(frame, bottom_area, state, hit_map);

    if state.modal.is_some() {
        theme::with_palette(state.preferences.palette, false, || {
            modals::render(frame, area, state, hit_map)
        });
    }
}

pub(super) fn row(area: Rect, y: u16) -> Rect {
    Rect::new(area.x, area.y.saturating_add(y), area.width, 1).intersection(area)
}

pub(super) fn section(area: Rect, x: u16, width: u16) -> Rect {
    Rect::new(area.x.saturating_add(x), area.y, width, area.height).intersection(area)
}

fn render_navigation(
    frame: &mut Frame<'_>,
    area: Rect,
    state: &AppState,
    side: bool,
    hits: &mut HitMap,
) {
    let lang = state.language;
    frame.render_widget(Block::default().style(theme::sidebar_style()), area);
    if side {
        frame.render_widget(
            Paragraph::new("  ◈ cordtui").style(theme::title_style()),
            row(area, 1),
        );
    }
    let step = if area.height >= 21 && !state.preferences.density.compact() {
        2
    } else {
        1
    };
    for (i, tab) in Tab::ALL.into_iter().enumerate() {
        let i = i as u16;
        let r = if side {
            section(row(area, 3 + i * step), 1, area.width - 2)
        } else {
            let x = area.width * i / 6;
            section(area, x, area.width * (i + 1) / 6 - x)
        };
        if r.is_empty() {
            continue;
        }
        let active = tab == state.active_tab;
        let label = i18n::nav_label(tab, lang, !side && area.width < 90);
        let text = if r.width < 9 {
            (i + 1).to_string()
        } else {
            let marker = if active { "▸" } else { " " };
            if theme::display_width(label) + 2 >= usize::from(r.width) {
                format!("{marker}{label}")
            } else {
                format!("{marker} {label}")
            }
        };
        let style = if active {
            theme::pill_active_tint_style()
        } else {
            theme::secondary_text_style()
        };
        let widget = Paragraph::new(text).style(style);
        frame.render_widget(if side { widget } else { widget.centered() }, r);
        hits.register(r, MouseTarget::Tab(tab));
    }
    if !side || area.height < 22 {
        return;
    }
    let y = area.height - 7;
    let profile = state.profiles.entries.iter().find(|e| e.active);
    let name = profile.map_or(t(lang, "管理订阅", "Profiles"), |p| p.name.as_str());
    let button = row(area, y);
    frame.render_widget(
        Paragraph::new(format!("  {} ›", theme::truncate_display(name, 14)))
            .style(theme::title_style()),
        button,
    );
    hits.register(button, MouseTarget::Tab(Tab::Profiles));
    let speed = state.overview.current_traffic;
    for (n, tag, bytes, color) in [
        (2, "DN", speed.down_bytes_per_sec, theme::colors().download),
        (3, "UP", speed.up_bytes_per_sec, theme::colors().upload),
    ] {
        frame.render_widget(
            Paragraph::new(format!("  {tag}  {}", theme::format_rate_compact(bytes)))
                .style(Style::default().fg(color)),
            row(area, y + n),
        );
    }
    let (status, style) = if !state.connected {
        (t(lang, "已断开", "Offline"), theme::status_error_style())
    } else if !state.is_engine_running() {
        (t(lang, "已停止", "Stopped"), theme::status_warn_style())
    } else if state
        .runtime_info
        .as_ref()
        .is_some_and(|r| !r.faults.is_empty())
    {
        (t(lang, "运行异常", "Degraded"), theme::status_warn_style())
    } else {
        (t(lang, "运行中", "Running"), theme::status_ok_style())
    };
    frame.render_widget(
        Paragraph::new(format!("  ▪ {status}")).style(style),
        row(area, y + 5),
    );
}

fn render_page_header(frame: &mut Frame<'_>, area: Rect, state: &AppState, hit_map: &mut HitMap) {
    if area.height == 0 || area.width == 0 {
        return;
    }
    let header_row = Rect::new(area.x, area.y, area.width, 1);
    let lang = state.language;

    let mut pills: Vec<HeaderPill> = match state.active_tab {
        Tab::Dashboard => vec![
            HeaderPill {
                label: format!("[ {} ]", t(lang, "刷新", "Refresh")),
                style: theme::pill_subtle_style(),
                target: MouseTarget::RefreshButton,
            },
            HeaderPill {
                label: match lang {
                    UiLanguage::ZhCn => "[ 中文 / EN ]".into(),
                    UiLanguage::EnUs => "[ EN / 中文 ]".into(),
                },
                style: theme::pill_active_tint_style(),
                target: MouseTarget::ToggleLanguageButton,
            },
        ],
        Tab::Proxies => vec![
            HeaderPill {
                label: format!("[ / {} ]", t(lang, "搜索", "Filter")),
                style: if state.proxies.searching || !state.proxies.search_query.is_empty() {
                    theme::pill_active_tint_style()
                } else {
                    theme::pill_subtle_style()
                },
                target: MouseTarget::ProxiesSearchButton,
            },
            HeaderPill {
                label: format!("[ {} ]", t(lang, "全部测速", "Test All")),
                style: theme::pill_accent_style(),
                target: MouseTarget::ProxiesTestAllButton,
            },
            HeaderPill {
                label: format!("[ {} ]", t(lang, "定位", "Locate")),
                style: theme::pill_subtle_style(),
                target: MouseTarget::ProxiesLocateButton,
            },
            HeaderPill {
                label: format!(
                    "[ {}: {} ]",
                    t(lang, "排序", "Sort"),
                    i18n::proxy_sort_label(state.proxies.sort, lang)
                ),
                style: theme::pill_subtle_style(),
                target: MouseTarget::ProxiesSortButton,
            },
            HeaderPill {
                label: format!("[ {} ]", t(lang, "取消固定", "Unfix")),
                style: theme::pill_subtle_style(),
                target: MouseTarget::ProxiesUnfixButton,
            },
        ],
        Tab::Profiles => vec![
            HeaderPill {
                label: format!("[ {} ]", t(lang, "更新全部", "Update All")),
                style: theme::pill_subtle_style(),
                target: MouseTarget::ProfilesUpdateAllButton,
            },
            HeaderPill {
                label: format!("[ {} ]", t(lang, "校验", "Validate")),
                style: theme::pill_subtle_style(),
                target: MouseTarget::ProfilesValidateButton,
            },
            HeaderPill {
                label: format!("[ {} ]", t(lang, "导入文件", "Import File")),
                style: theme::pill_subtle_style(),
                target: MouseTarget::ProfilesImportFileButton,
            },
            HeaderPill {
                label: format!("[ + {} ]", t(lang, "导入订阅", "Import URL")),
                style: theme::pill_accent_style(),
                target: MouseTarget::ProfilesImportButton,
            },
        ],
        Tab::Requests => vec![
            HeaderPill {
                label: format!("[ / {} ]", t(lang, "过滤", "Filter")),
                style: if state.connections.searching || !state.connections.search_query.is_empty()
                {
                    theme::pill_active_tint_style()
                } else {
                    theme::pill_subtle_style()
                },
                target: MouseTarget::ConnectionsSearchButton,
            },
            HeaderPill {
                label: if state.connections.paused {
                    format!("[ {} ]", t(lang, "恢复", "Resume"))
                } else {
                    format!("[ {} ]", t(lang, "暂停", "Pause"))
                },
                style: if state.connections.paused {
                    theme::pill_active_tint_style()
                } else {
                    theme::pill_subtle_style()
                },
                target: MouseTarget::ConnectionsPauseButton,
            },
            HeaderPill {
                label: format!("[ + {} ]", t(lang, "DNS查询", "DNS Query")),
                style: theme::pill_active_tint_style(),
                target: MouseTarget::RequestsNewDnsQueryButton,
            },
            HeaderPill {
                label: format!("[ {} ]", t(lang, "断开全部", "Close All")),
                style: theme::pill_badge_style(
                    theme::colors().danger,
                    theme::colors().bg_card_inner,
                ),
                target: MouseTarget::ConnectionsCloseAllButton,
            },
        ],
        Tab::Traffic => vec![
            HeaderPill {
                label: format!("[ {} ]", icons::CHEVRON_LEFT),
                style: theme::pill_subtle_style(),
                target: MouseTarget::TrafficPeriodPrev,
            },
            HeaderPill {
                label: format!("[ {} ]", icons::CHEVRON_RIGHT),
                style: if state.traffic_view.period_offset < 0 {
                    theme::pill_subtle_style()
                } else {
                    Style::default()
                        .fg(theme::colors().text_muted)
                        .bg(theme::colors().bg_card)
                },
                target: MouseTarget::TrafficPeriodNext,
            },
            HeaderPill {
                label: format!("[ {} ]", t(lang, "刷新", "Refresh")),
                style: theme::pill_subtle_style(),
                target: MouseTarget::RefreshButton,
            },
        ],
        Tab::Tools => match state.tools.subpage {
            ToolsSubpage::Menu => vec![
                HeaderPill {
                    label: format!("[ {} ]", t(lang, "清理缓存", "Flush Cache")),
                    style: theme::pill_badge_style(
                        theme::colors().warning,
                        theme::colors().bg_card_inner,
                    ),
                    target: MouseTarget::ToolsFlushCacheButton,
                },
                HeaderPill {
                    label: format!("[ {} ]", t(lang, "更新 Geo", "Update Geo")),
                    style: theme::pill_subtle_style(),
                    target: MouseTarget::ToolsUpdateGeoButton,
                },
            ],
            ToolsSubpage::Logs => vec![
                HeaderPill {
                    label: if state.logs.paused {
                        format!("[ {} ]", t(lang, "恢复", "Resume"))
                    } else {
                        format!("[ {} ]", t(lang, "暂停", "Pause"))
                    },
                    style: if state.logs.paused {
                        theme::pill_active_tint_style()
                    } else {
                        theme::pill_subtle_style()
                    },
                    target: MouseTarget::LogsPauseButton,
                },
                HeaderPill {
                    label: format!("[ / {} ]", t(lang, "搜索", "Search")),
                    style: if state.logs.searching || !state.logs.search_query.is_empty() {
                        theme::pill_active_tint_style()
                    } else {
                        theme::pill_subtle_style()
                    },
                    target: MouseTarget::LogsSearchButton,
                },
                HeaderPill {
                    label: format!("[ {} ]", t(lang, "清空", "Clear")),
                    style: theme::pill_subtle_style(),
                    target: MouseTarget::LogsClearButton,
                },
            ],
            ToolsSubpage::Resources => vec![HeaderPill {
                label: format!("[ {} ]", t(lang, "更新 Geo", "Update Geo")),
                style: theme::pill_active_tint_style(),
                target: MouseTarget::ToolsUpdateGeoButton,
            }],
            ToolsSubpage::Dns => vec![
                HeaderPill {
                    label: format!("[ + {} ]", t(lang, "发起 DNS 查询", "DNS Query")),
                    style: theme::pill_accent_style(),
                    target: MouseTarget::RequestsNewDnsQueryButton,
                },
                HeaderPill {
                    label: format!("[ {} ]", t(lang, "清理缓存", "Flush Cache")),
                    style: theme::pill_subtle_style(),
                    target: MouseTarget::ToolsFlushCacheButton,
                },
            ],
            _ => Vec::new(),
        },
    };

    if state.active_tab == Tab::Dashboard && state.profiles.store_available {
        if state.profiles.entries.is_empty() && area.width >= 72 {
            pills.push(HeaderPill {
                label: format!(" {} ", t(lang, "导入文件", "Import file")),
                style: theme::pill_subtle_style(),
                target: MouseTarget::ProfilesImportFileButton,
            });
        }
        pills.push(HeaderPill {
            label: format!(" + {}  a ", t(lang, "导入订阅", "Import")),
            style: theme::pill_active_tint_style(),
            target: MouseTarget::ProfilesImportButton,
        });
    }
    for pill in &mut pills {
        if let Some(label) = pill
            .label
            .strip_prefix('[')
            .and_then(|s| s.strip_suffix(']'))
        {
            pill.label = label.to_owned();
        }
    }
    if header_row.width < 72 {
        for pill in &mut pills {
            pill.label = match pill.target {
                MouseTarget::ProxiesTestAllButton => t(lang, " 全测 ", " Test ").into(),
                MouseTarget::ProxiesSortButton => {
                    format!(" {} ", i18n::proxy_sort_label(state.proxies.sort, lang))
                }
                MouseTarget::ProfilesUpdateAllButton => t(lang, " 全部更新 ", " Update ").into(),
                MouseTarget::ProfilesImportFileButton => t(lang, " 文件 ", " File ").into(),
                MouseTarget::ProfilesImportButton if state.active_tab == Tab::Profiles => {
                    t(lang, " + 订阅 ", " + URL ").into()
                }
                _ => continue,
            };
        }
    }
    if state.active_tab == Tab::Requests && state.connections.showing_closed() {
        pills.retain(|p| p.target != MouseTarget::ConnectionsCloseAllButton);
    }
    let pills_w = render_pills_right(frame, header_row, &pills, hit_map);
    let left_budget = header_row.width.saturating_sub(pills_w + 1);
    if left_budget == 0 {
        return;
    }

    // Traffic 页面在标题旁紧跟 [  日  ] [  周  ] [  月  ] 周期分段胶囊
    if state.active_tab == Tab::Traffic {
        let mut x = header_row.x;
        let max_x = header_row.x.saturating_add(left_budget);
        let title_str = i18n::page_title(Tab::Traffic, lang);
        let tw = (theme::display_width(title_str) as u16).min(max_x.saturating_sub(x));
        frame.render_widget(
            Paragraph::new(Span::styled(title_str, theme::heading_style())),
            Rect::new(x, header_row.y, tw, 1),
        );
        x = x.saturating_add(tw).saturating_add(2);

        for range in [TrafficRange::Day, TrafficRange::Week, TrafficRange::Month] {
            let label = format!(" {} ", i18n::traffic_range_label(range, lang));
            let rw = theme::display_width(&label) as u16;
            if x.saturating_add(rw) > max_x {
                break;
            }
            let rect = Rect::new(x, header_row.y, rw, 1);
            let style = if state.traffic_view.range == range {
                theme::pill_accent_style()
            } else {
                theme::pill_subtle_style()
            };
            frame.render_widget(Paragraph::new(Span::styled(label, style)), rect);
            hit_map.register(rect, MouseTarget::TrafficRangeOption(range));
            x = x.saturating_add(rw).saturating_add(1);
        }

        let (badge, badge_style) = if state.capabilities.supports_persistent_traffic {
            (
                format!(
                    " {} {} ",
                    icons::DOT_SOLID,
                    t(lang, "24h 持久化", "Persistent")
                ),
                Style::default()
                    .fg(theme::colors().success)
                    .bg(theme::colors().bg_card_inner),
            )
        } else {
            (
                format!(
                    " {} {} ",
                    icons::DOT_SOLID,
                    t(lang, "未启用", "Unavailable")
                ),
                theme::muted_style(),
            )
        };
        let bw = theme::display_width(&badge) as u16;
        if x.saturating_add(bw + 1) <= max_x {
            frame.render_widget(
                Paragraph::new(Span::styled(badge, badge_style)),
                Rect::new(x + 1, header_row.y, bw, 1),
            );
        }
        return;
    }

    // Tools 二级子页顶部展示可点击 [ ‹ 返回工具 ] + 子页标题
    if state.active_tab == Tab::Tools && state.tools.subpage != ToolsSubpage::Menu {
        let mut x = header_row.x;
        let max_x = header_row.x.saturating_add(left_budget);
        let back_label = format!(" {} {} ", icons::CHEVRON_LEFT, t(lang, "工具", "Tools"));
        let bw = (theme::display_width(&back_label) as u16).min(max_x.saturating_sub(x));
        if bw > 0 {
            let back_rect = Rect::new(x, header_row.y, bw, 1);
            frame.render_widget(
                Paragraph::new(Span::styled(back_label, theme::pill_subtle_style())),
                back_rect,
            );
            hit_map.register(back_rect, MouseTarget::ToolsBackButton);
            x = x.saturating_add(bw).saturating_add(2);
        }
        if x < max_x {
            let sub_title = state
                .stream_notice()
                .unwrap_or_else(|| i18n::tools_subpage_title(state.tools.subpage, lang));
            frame.render_widget(
                Paragraph::new(Span::styled(
                    theme::truncate_display(sub_title, usize::from(max_x - x)),
                    theme::heading_style(),
                )),
                Rect::new(x, header_row.y, max_x - x, 1),
            );
        }
        return;
    }

    let title_rect = Rect::new(header_row.x, header_row.y, left_budget, 1);
    if state.active_tab == Tab::Dashboard && state.stream_notice().is_none() {
        let profile = state.profiles.entries.iter().find(|p| p.active);
        let title = profile.map_or(
            t(lang, "尚未启用配置", "No active profile").to_owned(),
            |p| format!("{}  {}  ›", t(lang, "当前配置", "Profile"), p.name),
        );
        let mut line = vec![Span::styled(
            theme::truncate_display(&title, left_budget.into()),
            theme::title_style(),
        )];
        if let Some(info) = profile.and_then(|p| p.subscription_info.as_ref()) {
            let usage = format!(
                "    {} / {}",
                theme::format_bytes_compact(info.used_bytes()),
                theme::format_bytes_compact(info.total_bytes)
            );
            if theme::display_width(&title) + theme::display_width(&usage) <= left_budget.into() {
                line.push(Span::styled(usage, theme::muted_style()));
            }
        }
        frame.render_widget(Paragraph::new(Line::from(line)), title_rect);
        hit_map.register(title_rect, MouseTarget::Tab(Tab::Profiles));
        return;
    }
    let mut spans = vec![Span::styled(
        i18n::page_title(state.active_tab, lang),
        theme::heading_style(),
    )];
    if let Some(notice) = state.stream_notice() {
        spans.push(Span::styled(
            format!("  [{}]", theme::truncate_display(notice, 28)),
            theme::status_warn_style(),
        ));
    }
    frame.render_widget(Paragraph::new(Line::from(spans)), title_rect);
}

fn render_bottom_bar(frame: &mut Frame<'_>, area: Rect, state: &AppState, hit_map: &mut HitMap) {
    frame.render_widget(Block::default().style(theme::footer_style()), area);
    let lang = state.language;

    let pills = [
        HeaderPill {
            label: " Ctrl+P ".into(),
            style: theme::pill_subtle_style(),
            target: MouseTarget::CommandPaletteButton,
        },
        HeaderPill {
            label: " ? ".into(),
            style: theme::pill_active_tint_style(),
            target: MouseTarget::HelpButton,
        },
        HeaderPill {
            label: format!(" q {} ", t(lang, "退出", "Quit")),
            style: theme::pill_subtle_style(),
            target: MouseTarget::QuitButton,
        },
    ];

    let right_w = render_pills_right(frame, area, &pills, hit_map);
    let left_w = area.width.saturating_sub(right_w + 1);
    if left_w == 0 {
        return;
    }
    let left_rect = Rect::new(area.x, area.y, left_w, 1);

    let left_line = if let Some(status) = &state.status {
        let style = match status.tone {
            StatusTone::Info => Style::default()
                .fg(theme::colors().accent)
                .bg(theme::colors().bg_sidebar),
            StatusTone::Success => Style::default()
                .fg(theme::colors().success)
                .bg(theme::colors().bg_sidebar),
            StatusTone::Warning => Style::default()
                .fg(theme::colors().warning)
                .bg(theme::colors().bg_sidebar)
                .add_modifier(Modifier::BOLD),
            StatusTone::Error => Style::default()
                .fg(theme::colors().danger)
                .bg(theme::colors().bg_sidebar)
                .add_modifier(Modifier::BOLD),
        };
        let prefix = if theme::monochrome() {
            match status.tone {
                StatusTone::Info => "",
                StatusTone::Success => t(lang, "[成功] ", "[OK] "),
                StatusTone::Warning => t(lang, "[警告] ", "[WARN] "),
                StatusTone::Error => t(lang, "[错误] ", "[ERROR] "),
            }
        } else {
            ""
        };
        let budget =
            usize::from(left_w.saturating_sub(2)).saturating_sub(theme::display_width(prefix));
        let text = theme::truncate_display(&status.text, budget);
        Line::from(Span::styled(format!(" {prefix}{text}"), style))
    } else {
        let hint = if state.active_tab == Tab::Requests && state.connections.showing_closed() {
            t(
                lang,
                "b 切换历史  i 详情  / 过滤  s 排序  Space 暂停",
                "b History  i Details  / Filter  s Sort  Space Pause",
            )
        } else {
            i18n::bottom_hint(state.active_tab, state.tools.subpage, lang)
        };
        let budget = usize::from(left_w.saturating_sub(2));
        let mut shown = String::new();
        for group in hint.split("  ").filter(|g| !g.is_empty()) {
            if theme::display_width(&shown) + 2 + theme::display_width(group) > budget
                && !shown.is_empty()
            {
                break;
            }
            if !shown.is_empty() {
                shown.push_str("  ");
            }
            shown.push_str(group);
        }
        let hint = theme::truncate_display(&shown, budget);
        Line::from(Span::styled(
            format!(" {hint}"),
            Style::default()
                .fg(theme::colors().text_muted)
                .bg(theme::colors().bg_sidebar),
        ))
    };
    frame.render_widget(
        Paragraph::new(left_line).style(theme::footer_style()),
        left_rect,
    );
}
