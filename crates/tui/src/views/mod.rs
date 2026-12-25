//! FlClash 桌面级终端视图渲染分发：
//! 左侧固定垂直导航栏（含底部常驻遥测） + 右侧暖碳黑主画布 + 底部极简单行快捷键提示栏 + 弹窗层。

pub mod connections;
pub mod logs;
pub mod modals;
pub mod overview;
pub mod profiles;
pub mod proxies;
pub mod settings;

use cordtui_domain::UiLanguage;
use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Paragraph};

use crate::action::Tab;
use crate::hit_map::{HitMap, MouseTarget};
use crate::i18n::{self, t};
use crate::state::{AppState, StatusTone};
use crate::theme;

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
    hit_map.clear();
    let area = frame.area();
    // 全屏先铺暖碳黑画布底色，避免终端默认背景漏出。
    frame.render_widget(Block::default().style(theme::canvas_style()), area);

    if area.width < 12 || area.height < 5 {
        let msg = Paragraph::new(Span::styled("Terminal too small", theme::muted_style()));
        frame.render_widget(msg, area);
        return;
    }

    let root = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Min(3), Constraint::Length(1)])
        .split(area);

    let main_area = root[0];
    let bottom_area = root[1];

    // 左侧固定垂直导航栏：常规 20 列，宽度 < 96 自动收缩为 14 列，极窄屏进一步适配。
    let compact = area.width < 96;
    let sidebar_width = if area.width < 44 {
        10u16.min(area.width / 3)
    } else if compact {
        14
    } else {
        20
    };

    let body = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([
            Constraint::Length(sidebar_width),
            Constraint::Length(1), // 侧栏与主画布之间保留 1 列柔和呼吸留白
            Constraint::Min(1),
        ])
        .split(main_area);

    render_sidebar(frame, body[0], state, compact, hit_map);

    // 右侧主画布：左右各留 1 列呼吸留白（宽屏时）
    let right_canvas = if body[2].width >= 24 {
        Rect::new(
            body[2].x,
            body[2].y,
            body[2].width.saturating_sub(1),
            body[2].height,
        )
    } else {
        body[2]
    };

    let header_height = if right_canvas.height >= 12 { 2 } else { 1 };
    let canvas_rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(header_height), Constraint::Min(1)])
        .split(right_canvas);

    render_page_header(frame, canvas_rows[0], state, hit_map);

    match state.active_tab {
        Tab::Overview => overview::render(frame, canvas_rows[1], state, hit_map),
        Tab::Proxies => proxies::render(frame, canvas_rows[1], state, hit_map),
        Tab::Profiles => profiles::render(frame, canvas_rows[1], state, hit_map),
        Tab::Connections => connections::render(frame, canvas_rows[1], state, hit_map),
        Tab::Logs => logs::render(frame, canvas_rows[1], state, hit_map),
        Tab::Settings => settings::render(frame, canvas_rows[1], state, hit_map),
    }

    render_bottom_bar(frame, bottom_area, state, hit_map);

    if state.modal.is_some() {
        modals::render(frame, area, state, hit_map);
    }
}

fn render_sidebar(
    frame: &mut Frame<'_>,
    area: Rect,
    state: &AppState,
    compact: bool,
    hit_map: &mut HitMap,
) {
    frame.render_widget(Block::default().style(theme::sidebar_style()), area);
    if area.height < 4 || area.width < 4 {
        return;
    }

    let telemetry_h = if area.height >= 14 { 5 } else { 3 };
    let brand_h = if area.height >= 10 { 3 } else { 1 };

    let sections = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(brand_h),
            Constraint::Min(1),
            Constraint::Length(telemetry_h),
        ])
        .split(area);

    // 1) 顶部品牌区：◆ cordtui + 版本号
    let brand_area = sections[0];
    let ver_str = if state.core_version.version.is_empty() {
        concat!("v", env!("CARGO_PKG_VERSION"))
    } else {
        state.core_version.version.as_str()
    };
    let brand_lines = if brand_h >= 3 {
        vec![
            Line::from(""),
            Line::from(vec![
                Span::styled(" ◆ ", theme::title_style()),
                Span::styled(
                    theme::truncate_display(
                        "cordtui",
                        usize::from(brand_area.width.saturating_sub(4)),
                    ),
                    theme::title_style(),
                ),
            ]),
            Line::from(Span::styled(
                format!(
                    "   {}",
                    theme::truncate_display(
                        ver_str,
                        usize::from(brand_area.width.saturating_sub(4))
                    )
                ),
                theme::muted_style(),
            )),
        ]
    } else {
        vec![Line::from(Span::styled(" ◆ cordtui", theme::title_style()))]
    };
    frame.render_widget(
        Paragraph::new(brand_lines).style(theme::sidebar_style()),
        brand_area,
    );

    // 2) 6 项垂直导航栏
    let nav_area = sections[1];
    let item_step: u16 = if nav_area.height >= 14 { 2 } else { 1 };
    let start_y = if nav_area.height >= 14 {
        nav_area.y.saturating_add(1)
    } else {
        nav_area.y
    };

    for (idx, tab) in Tab::ALL.into_iter().enumerate() {
        let y = start_y.saturating_add((idx as u16).saturating_mul(item_step));
        if y >= nav_area.y.saturating_add(nav_area.height) {
            break;
        }
        let rect = Rect::new(nav_area.x, y, nav_area.width, 1);
        let active = tab == state.active_tab;
        let raw_label = i18n::nav_label(tab, state.language, compact);
        let max_label_w = usize::from(nav_area.width.saturating_sub(3));
        let label = theme::truncate_display(raw_label, max_label_w);

        let line = if active {
            Line::from(vec![
                Span::styled(
                    "▌ ",
                    Style::default().fg(theme::ACCENT).bg(theme::BG_ACTIVE_TINT),
                ),
                Span::styled(
                    label,
                    Style::default()
                        .fg(theme::ACCENT)
                        .bg(theme::BG_ACTIVE_TINT)
                        .add_modifier(Modifier::BOLD),
                ),
            ])
        } else {
            Line::from(vec![
                Span::styled("  ", theme::sidebar_style()),
                Span::styled(
                    label,
                    Style::default()
                        .fg(theme::TEXT_SECONDARY)
                        .bg(theme::BG_SIDEBAR),
                ),
            ])
        };

        let bg_style = if active {
            theme::active_tint_style()
        } else {
            theme::sidebar_style()
        };
        frame.render_widget(Paragraph::new(line).style(bg_style), rect);
        hit_map.register(rect, MouseTarget::Tab(tab));
    }

    // 3) 左侧底部常驻遥测面板（实时上传/下载 + 运行状态）
    let tele = sections[2];
    let inner_w = usize::from(tele.width.saturating_sub(2));
    let up_str = theme::truncate_display(
        &theme::format_rate(state.overview.current_traffic.up_bytes_per_sec),
        inner_w.saturating_sub(2),
    );
    let down_str = theme::truncate_display(
        &theme::format_rate(state.overview.current_traffic.down_bytes_per_sec),
        inner_w.saturating_sub(2),
    );

    let (dot, dot_color, status_text) = if state.connected {
        let label = t(state.language, "运行中", "Running");
        let text = if compact {
            label.to_owned()
        } else {
            format!("{label} {ver_str}")
        };
        ("●", theme::SUCCESS, text)
    } else {
        (
            "○",
            theme::DANGER,
            t(state.language, "已断开", "Offline").to_owned(),
        )
    };

    let mut lines = Vec::new();
    if tele.height >= 5 {
        lines.push(Line::from(Span::styled(
            "─".repeat(usize::from(tele.width)),
            Style::default().fg(theme::BORDER_SUBTLE),
        )));
    }
    lines.push(Line::from(vec![
        Span::styled(" ↑ ", Style::default().fg(theme::ACCENT)),
        Span::styled(
            up_str,
            Style::default()
                .fg(theme::ACCENT)
                .add_modifier(Modifier::BOLD),
        ),
    ]));
    lines.push(Line::from(vec![
        Span::styled(" ↓ ", Style::default().fg(theme::SUCCESS)),
        Span::styled(
            down_str,
            Style::default()
                .fg(theme::SUCCESS)
                .add_modifier(Modifier::BOLD),
        ),
    ]));
    lines.push(Line::from(vec![
        Span::styled(format!(" {dot} "), Style::default().fg(dot_color)),
        Span::styled(
            theme::truncate_display(&status_text, inner_w.saturating_sub(2)),
            Style::default().fg(theme::TEXT_SECONDARY),
        ),
    ]));

    frame.render_widget(Paragraph::new(lines).style(theme::sidebar_style()), tele);
}

fn render_page_header(frame: &mut Frame<'_>, area: Rect, state: &AppState, hit_map: &mut HitMap) {
    if area.height == 0 || area.width == 0 {
        return;
    }
    let header_row = Rect::new(area.x, area.y, area.width, 1);
    let lang = state.language;

    let pills: Vec<HeaderPill> = match state.active_tab {
        Tab::Overview => vec![
            HeaderPill {
                label: format!(" ↻ {} ", t(lang, "刷新", "Refresh")),
                style: theme::pill_subtle_style(),
                target: MouseTarget::RefreshButton,
            },
            HeaderPill {
                label: match lang {
                    UiLanguage::ZhCn => " 中 / EN ".into(),
                    UiLanguage::EnUs => " EN / 中 ".into(),
                },
                style: theme::pill_active_tint_style(),
                target: MouseTarget::ToggleLanguageButton,
            },
        ],
        Tab::Proxies => vec![
            HeaderPill {
                label: format!(" ⚡ {} ", t(lang, "一键测速", "Test All")),
                style: theme::pill_accent_style(),
                target: MouseTarget::ProxiesTestAllButton,
            },
            HeaderPill {
                label: format!(" ⇅ {} ", i18n::proxy_sort_label(state.proxies.sort, lang)),
                style: theme::pill_subtle_style(),
                target: MouseTarget::ProxiesSortButton,
            },
            HeaderPill {
                label: format!(" / {} ", t(lang, "搜索", "Filter")),
                style: if state.proxies.searching || !state.proxies.search_query.is_empty() {
                    theme::pill_active_tint_style()
                } else {
                    theme::pill_subtle_style()
                },
                target: MouseTarget::ProxiesSearchButton,
            },
            HeaderPill {
                label: format!(" ↺ {} ", t(lang, "取消固定", "Unfix")),
                style: theme::pill_subtle_style(),
                target: MouseTarget::ProxiesUnfixButton,
            },
        ],
        Tab::Profiles => vec![
            HeaderPill {
                label: format!(" + {} ", t(lang, "导入订阅", "Import")),
                style: theme::pill_accent_style(),
                target: MouseTarget::ProfilesImportButton,
            },
            HeaderPill {
                label: format!(" ↻ {} ", t(lang, "更新全部", "Update All")),
                style: theme::pill_subtle_style(),
                target: MouseTarget::ProfilesUpdateAllButton,
            },
            HeaderPill {
                label: format!(" ✓ {} ", t(lang, "校验", "Validate")),
                style: theme::pill_subtle_style(),
                target: MouseTarget::ProfilesValidateButton,
            },
        ],
        Tab::Connections => vec![
            HeaderPill {
                label: format!(
                    " ⇅ {} ",
                    i18n::conn_sort_label(state.connections.sort, lang)
                ),
                style: theme::pill_subtle_style(),
                target: MouseTarget::ConnectionsSortButton,
            },
            HeaderPill {
                label: if state.connections.paused {
                    format!(" ▶ {} ", t(lang, "继续", "Resume"))
                } else {
                    format!(" ⏸ {} ", t(lang, "暂停", "Pause"))
                },
                style: if state.connections.paused {
                    theme::pill_active_tint_style()
                } else {
                    theme::pill_subtle_style()
                },
                target: MouseTarget::ConnectionsPauseButton,
            },
            HeaderPill {
                label: format!(" / {} ", t(lang, "过滤", "Filter")),
                style: if state.connections.searching || !state.connections.search_query.is_empty()
                {
                    theme::pill_active_tint_style()
                } else {
                    theme::pill_subtle_style()
                },
                target: MouseTarget::ConnectionsSearchButton,
            },
            HeaderPill {
                label: format!(" × {} ", t(lang, "断开全部", "Close All")),
                style: theme::pill_badge_style(theme::DANGER, theme::BG_CARD_INNER),
                target: MouseTarget::ConnectionsCloseAllButton,
            },
        ],
        Tab::Logs => vec![
            HeaderPill {
                label: if state.logs.paused {
                    format!(" ▶ {} ", t(lang, "继续", "Resume"))
                } else {
                    format!(" ⏸ {} ", t(lang, "暂停", "Pause"))
                },
                style: if state.logs.paused {
                    theme::pill_active_tint_style()
                } else {
                    theme::pill_subtle_style()
                },
                target: MouseTarget::LogsPauseButton,
            },
            HeaderPill {
                label: format!(" / {} ", t(lang, "搜索", "Search")),
                style: if state.logs.searching || !state.logs.search_query.is_empty() {
                    theme::pill_active_tint_style()
                } else {
                    theme::pill_subtle_style()
                },
                target: MouseTarget::LogsSearchButton,
            },
            HeaderPill {
                label: format!(" ⌫ {} ", t(lang, "清空", "Clear")),
                style: theme::pill_subtle_style(),
                target: MouseTarget::LogsClearButton,
            },
        ],
        Tab::Settings => vec![
            HeaderPill {
                label: format!(" ⌫ {} ", t(lang, "清理缓存", "Flush Cache")),
                style: theme::pill_badge_style(theme::WARNING, theme::BG_CARD_INNER),
                target: MouseTarget::SettingsFlushCacheButton,
            },
            HeaderPill {
                label: format!(" ↻ {} ", t(lang, "更新 Geo", "Update Geo")),
                style: theme::pill_subtle_style(),
                target: MouseTarget::SettingsUpdateGeoButton,
            },
        ],
    };

    let pills_w = render_pills_right(frame, header_row, &pills, hit_map);
    let title_w = header_row.width.saturating_sub(pills_w + 1);
    if title_w > 0 {
        let title_rect = Rect::new(header_row.x, header_row.y, title_w, 1);
        let mut spans = vec![Span::styled(
            i18n::page_title(state.active_tab, lang),
            theme::heading_style(),
        )];
        if let Some(notice) = &state.stream_notice {
            spans.push(Span::styled(
                format!("  [{}]", theme::truncate_display(notice, 28)),
                theme::status_warn_style(),
            ));
        }
        frame.render_widget(Paragraph::new(Line::from(spans)), title_rect);
    }
}

fn render_bottom_bar(frame: &mut Frame<'_>, area: Rect, state: &AppState, hit_map: &mut HitMap) {
    frame.render_widget(Block::default().style(theme::sidebar_style()), area);
    let lang = state.language;

    let pills = [
        HeaderPill {
            label: format!(" Ctrl+P {} ", t(lang, "命令面板", "Commands")),
            style: theme::pill_subtle_style(),
            target: MouseTarget::CommandPaletteButton,
        },
        HeaderPill {
            label: format!(" ? {} ", t(lang, "帮助", "Help")),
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
            StatusTone::Info => Style::default().fg(theme::ACCENT).bg(theme::BG_SIDEBAR),
            StatusTone::Success => Style::default().fg(theme::SUCCESS).bg(theme::BG_SIDEBAR),
            StatusTone::Warning => Style::default()
                .fg(theme::WARNING)
                .bg(theme::BG_SIDEBAR)
                .add_modifier(Modifier::BOLD),
            StatusTone::Error => Style::default()
                .fg(theme::DANGER)
                .bg(theme::BG_SIDEBAR)
                .add_modifier(Modifier::BOLD),
        };
        let text = theme::truncate_display(&status.text, usize::from(left_w.saturating_sub(2)));
        Line::from(Span::styled(format!(" {text}"), style))
    } else {
        let hint = theme::truncate_display(
            i18n::bottom_hint(state.active_tab, lang),
            usize::from(left_w.saturating_sub(2)),
        );
        Line::from(Span::styled(
            format!(" {hint}"),
            Style::default().fg(theme::TEXT_MUTED).bg(theme::BG_SIDEBAR),
        ))
    };
    frame.render_widget(
        Paragraph::new(left_line).style(theme::sidebar_style()),
        left_rect,
    );
}
