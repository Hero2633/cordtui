//! 悬浮弹窗覆盖层渲染（命令面板、帮助浮层、二次确认、导入订阅、端口编辑、DNS 查询、校验告警）。
//! 全面遵循无硬边框纯色块浮起美学（`BG_MODAL`）与零违禁模糊宽字符铁律。

use cordtui_domain::UiLanguage;
use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Clear, Paragraph, Wrap};

use crate::action::{DnsQueryField, ImportField, ModalState, TrafficRankDimension};
use crate::hit_map::{HitMap, MouseTarget};
use crate::i18n::{self, t};
use crate::state::AppState;
use crate::theme::{self, icons};

pub fn render(frame: &mut Frame<'_>, full_area: Rect, state: &mut AppState, hit_map: &mut HitMap) {
    hit_map.form_focus = state.form_focus;
    hit_map.register(full_area, MouseTarget::ModalBackdrop);

    let Some(modal) = &state.modal else {
        return;
    };
    let lang = state.language;

    let mut detail_offset = None;
    match modal {
        ModalState::NodeSync(dialog) => {
            super::node_sync::render(frame, full_area, dialog, lang, hit_map)
        }
        ModalState::CommandPalette { query, selected } => {
            render_command_palette(frame, full_area, query, *selected, state, hit_map);
        }
        ModalState::Help { scroll } => {
            render_help_modal(frame, full_area, *scroll, lang, hit_map);
        }
        ModalState::Confirm { .. } => {
            detail_offset = Some(render_confirm_modal(frame, full_area, modal, lang, hit_map));
        }
        ModalState::ImportProfile {
            name,
            source,
            focus,
            prefer_local_file,
            error,
        } => {
            render_import_modal(
                frame,
                full_area,
                name,
                source,
                *focus,
                *prefer_local_file,
                error.as_deref(),
                lang,
                hit_map,
            );
        }
        ModalState::EditPort { value, error } => render_simple_input_modal(
            frame,
            full_area,
            t(lang, "编辑混合端口 (mixed-port)", "Edit mixed-port"),
            t(
                lang,
                "端口号 0..65535，0 表示关闭",
                "Port 0..65535, 0 disables the listener",
            ),
            value,
            error.as_deref(),
            t(lang, "保存", "Save"),
            lang,
            hit_map,
        ),
        ModalState::EditUpdateInterval { value, error } => render_simple_input_modal(
            frame,
            full_area,
            t(
                lang,
                "自定义订阅自动更新间隔",
                "Subscription update interval",
            ),
            t(
                lang,
                "间隔小时数 0..720，0 表示关闭自动更新",
                "Hours 0..720, 0 disables updates",
            ),
            value,
            error.as_deref(),
            t(lang, "保存", "Save"),
            lang,
            hit_map,
        ),
        ModalState::BackupExport {
            path,
            scope,
            focus,
            error,
        } => {
            crate::views::backup::render_export_modal(
                frame,
                full_area,
                path,
                *scope,
                *focus,
                error.as_deref(),
                lang,
                hit_map,
            );
        }
        ModalState::BackupRestore {
            path,
            scope,
            strategy,
            focus,
            inspect,
            inspecting,
            error,
        } => {
            crate::views::backup::render_restore_modal(
                frame,
                full_area,
                path,
                *scope,
                *strategy,
                *focus,
                inspect.as_ref(),
                *inspecting,
                error.as_deref(),
                lang,
                hit_map,
            );
        }
        ModalState::MitmExportCa { path, error } => {
            render_simple_input_modal(
                frame,
                full_area,
                t(lang, "导出 MITM CA 证书 (PEM)", "Export MITM CA (PEM)"),
                t(
                    lang,
                    "目标文件路径（如 ./cordtui-mitm-ca.pem，禁止 '..' 穿越）",
                    "Target file path (e.g. ./cordtui-mitm-ca.pem, no '..' traversal)",
                ),
                path,
                error.as_deref(),
                t(lang, "导出", "Export"),
                lang,
                hit_map,
            );
        }
        ModalState::MitmEditHostname {
            index,
            value,
            error,
        } => {
            let title = if index.is_some() {
                t(lang, "编辑 MITM 主机名", "Edit MITM Hostname")
            } else {
                t(lang, "添加 MITM 主机名", "Add MITM Hostname")
            };
            render_simple_input_modal(
                frame,
                full_area,
                title,
                t(
                    lang,
                    "支持 *.example.com 通配符或 -skip.example.com 排除前缀",
                    "Supports *.example.com wildcard or -skip.example.com exclude prefix",
                ),
                value,
                error.as_deref(),
                t(lang, "确定", "Set"),
                lang,
                hit_map,
            );
        }
        ModalState::MitmRunScript { name, error } => {
            render_simple_input_modal(
                frame,
                full_area,
                t(lang, "运行 MITM 脚本", "Run MITM Script"),
                t(
                    lang,
                    "输入当前生效配置中声明的脚本名称",
                    "Enter script name declared in active profile",
                ),
                name,
                error.as_deref(),
                t(lang, "执行", "Run"),
                lang,
                hit_map,
            );
        }
        ModalState::EditProfile {
            name,
            source_url,
            is_remote,
            auto_update,
            interval_minutes,
            age_key_input,
            has_existing_age_key,
            clear_age_key,
            focus,
            error,
            ..
        } => {
            crate::views::profile_modals::render_edit_profile_modal(
                frame,
                full_area,
                name,
                source_url,
                *is_remote,
                state.profile_interval,
                state.feedback_page,
                *auto_update,
                interval_minutes,
                age_key_input,
                *has_existing_age_key,
                *clear_age_key,
                *focus,
                error.as_deref(),
                lang,
                hit_map,
            );
        }
        ModalState::ProfilePreview { preview, scroll } => {
            detail_offset = Some(crate::views::profile_modals::render_profile_preview_modal(
                frame, full_area, preview, *scroll, lang, hit_map,
            ));
        }
        ModalState::ExportProfile {
            name, path, error, ..
        } => {
            crate::views::profile_modals::render_export_profile_modal(
                frame,
                full_area,
                name,
                path,
                error.as_deref(),
                lang,
                hit_map,
            );
        }
        ModalState::TailnetPeerDetail { peer_id } => {
            super::tailnet::render_peer_detail_modal(frame, full_area, state, peer_id, hit_map);
        }
        ModalState::TailnetEditField {
            field,
            value,
            error,
        } => {
            super::tailnet::render_edit_field_modal(
                frame,
                full_area,
                *field,
                value,
                error.as_deref(),
                lang,
                hit_map,
            );
        }
        ModalState::TailnetLoginUrl { url } => {
            super::tailnet::render_login_url_modal(frame, full_area, url, lang, hit_map);
        }
        ModalState::DnsQuery {
            domain,
            record_type,
            focus,
            error,
        } => {
            render_dns_query_modal(
                frame,
                full_area,
                domain,
                record_type,
                *focus,
                error.as_deref(),
                lang,
                hit_map,
            );
        }
        ModalState::GeoUrlEdit { kind, input, error } => render_simple_input_modal(
            frame,
            full_area,
            &format!("{} URL", kind.as_ipc_type()),
            t(lang, "留空恢复默认", "Leave blank to reset"),
            input,
            error.as_deref(),
            t(lang, "保存", "Save"),
            lang,
            hit_map,
        ),
        ModalState::LogExport { path, error } => render_simple_input_modal(
            frame,
            full_area,
            t(lang, "导出筛选日志", "Export filtered logs"),
            t(lang, "新文件路径", "New file path"),
            path,
            error.as_deref(),
            t(lang, "导出", "Export"),
            lang,
            hit_map,
        ),
        ModalState::LogDetail { entry, scroll } => {
            detail_offset = Some(render_text_detail(
                frame,
                full_area,
                i18n::log_level_label(entry.level),
                &entry.timestamp_rfc3339.as_ref().map_or_else(
                    || entry.message.clone(),
                    |time| format!("{time}\n{}", entry.message),
                ),
                *scroll,
                lang,
                hit_map,
            ));
        }
        ModalState::RuleSetPreview { preview, scroll } => {
            let suffix = if preview.truncated {
                t(lang, " (截断)", " (truncated)")
            } else {
                ""
            };
            detail_offset = Some(render_text_detail(
                frame,
                full_area,
                &format!(
                    "{}  ·  {} {}{}",
                    preview.provider_name,
                    preview.total_lines,
                    t(
                        lang,
                        "行",
                        if preview.total_lines == 1 {
                            "line"
                        } else {
                            "lines"
                        }
                    ),
                    suffix
                ),
                &preview.text,
                *scroll,
                lang,
                hit_map,
            ));
        }
        ModalState::TrafficItemDetail {
            dimension,
            name,
            detail,
            loading,
            scroll,
        } => {
            let mut body = String::from(if *loading {
                t(lang, "加载中...", "Loading...")
            } else {
                t(lang, "暂无数据", "No data")
            });
            if let Some(d) = detail {
                body = format!(
                    "{}  {}\n{} {}  {} {}\n",
                    d.period_label,
                    theme::format_bytes(d.total_bytes),
                    t(lang, "代理", "Proxy"),
                    theme::format_bytes(d.proxy_bytes),
                    t(lang, "直连", "Direct"),
                    theme::format_bytes(d.direct_bytes)
                );
                if d.unclassified_bytes > 0 {
                    body.push_str(&format!(
                        "{} {}\n",
                        t(lang, "无交叉记录", "Unclassified"),
                        theme::format_bytes(d.unclassified_bytes)
                    ));
                }
                let peak = d
                    .buckets
                    .iter()
                    .map(|b| b.total_bytes())
                    .max()
                    .unwrap_or_default()
                    .max(1);
                for b in &d.buckets {
                    if b.total_bytes() == 0 {
                        continue;
                    }
                    let width =
                        (u128::from(b.total_bytes()) * 20 / u128::from(peak)).max(1) as usize;
                    body.push_str(&format!(
                        "{:>5} {:<20} {}\n",
                        b.label,
                        "#".repeat(width),
                        theme::format_bytes(b.total_bytes())
                    ));
                }
                let apps = t(lang, "应用", "Apps");
                let domains = t(lang, "域名", "Domains");
                let nodes = t(lang, "节点", "Nodes");
                let (a, b) = match dimension {
                    TrafficRankDimension::Apps => (domains, nodes),
                    TrafficRankDimension::Domains => (apps, nodes),
                    TrafficRankDimension::Nodes => (apps, domains),
                };
                for (label, items) in [(a, &d.related_primary), (b, &d.related_secondary)] {
                    body.push_str(&format!("\n{label} ({})\n", items.len()));
                    for item in items {
                        body.push_str(&format!(
                            "{}  {}\n",
                            theme::format_bytes(item.total_bytes),
                            item.name
                        ));
                    }
                }
            }
            detail_offset = Some(render_text_detail(
                frame, full_area, name, &body, *scroll, lang, hit_map,
            ));
        }
        ModalState::TrafficRankDetail {
            dimension, scroll, ..
        } => {
            render_traffic_rank_detail_modal(frame, full_area, state, *dimension, *scroll, hit_map);
        }
        ModalState::ValidationWarnings {
            profile_name,
            warnings,
            scroll,
            reloaded,
            ephemeral_payload,
        } => {
            render_warnings_modal(
                frame,
                full_area,
                profile_name,
                warnings,
                *scroll,
                *reloaded,
                *ephemeral_payload,
                lang,
                hit_map,
            );
        }
        ModalState::ProxyGroupPicker { selected, scroll } => {
            render_proxy_group_picker_modal(
                frame, full_area, state, *selected, *scroll, lang, hit_map,
            );
        }
        ModalState::MemoryDetail { scroll } => {
            crate::views::overview_modals::render_memory_detail_modal(
                frame, full_area, state, *scroll, hit_map,
            );
        }
        ModalState::ProfileDetail { scroll } => {
            crate::views::overview_modals::render_profile_detail_modal(
                frame, full_area, state, *scroll, hit_map,
            );
        }
        ModalState::ServiceStatusDetail { scroll } => {
            crate::views::overview_modals::render_service_status_modal(
                frame, full_area, state, *scroll, hit_map,
            );
        }
        ModalState::EditConfigOverride {
            field,
            value,
            error,
        } => {
            crate::views::config_overrides::render_edit_override_modal(
                frame,
                full_area,
                *field,
                value,
                error.as_deref(),
                lang,
                hit_map,
            );
        }
        ModalState::EditOverridesYaml { .. } => {
            if let Some(ModalState::EditOverridesYaml { editor }) = &mut state.modal {
                super::editor::render(
                    frame,
                    full_area,
                    editor,
                    state.tools.config_overrides_saving,
                    lang,
                    hit_map,
                );
            }
        }
        ModalState::LoadingProfile { .. } => {
            super::editor::loading(frame, full_area, lang, hit_map)
        }
    }
    if let (
        Some(offset),
        Some(
            ModalState::LogDetail { scroll, .. }
            | ModalState::ProfilePreview { scroll, .. }
            | ModalState::TrafficItemDetail { scroll, .. }
            | ModalState::RuleSetPreview { scroll, .. }
            | ModalState::Confirm { scroll, .. },
        ),
    ) = (detail_offset, &mut state.modal)
    {
        *scroll = offset;
    }
}

pub(crate) fn centered_rect(area: Rect, percent_x: u16, height: u16) -> Rect {
    let w = ((u32::from(area.width) * u32::from(percent_x)) / 100)
        .max(32)
        .min(u32::from(area.width)) as u16;
    let h = height.min(area.height.saturating_sub(2)).max(5);
    let x = area.x + area.width.saturating_sub(w) / 2;
    let y = area.y + area.height.saturating_sub(h) / 2;
    Rect::new(x, y, w, h)
}

/// 绘制无边框浮起弹窗底座 + 顶部标题色条，返回正文区矩形。
pub(crate) fn render_modal_shell(
    frame: &mut Frame<'_>,
    popup: Rect,
    title: &str,
    accent: Color,
    hit_map: &mut HitMap,
) -> Rect {
    // 清掉从遮罩左侧跨进弹窗的双宽字符，避免终端跳过首列强调色。
    if popup.x > frame.area().x {
        let buf = frame.buffer_mut();
        for y in popup.y..popup.bottom().min(buf.area.bottom()) {
            let cell = &mut buf[(popup.x - 1, y)];
            if theme::display_width(cell.symbol()) > 1 {
                cell.set_symbol(" ");
            }
        }
    }
    frame.render_widget(Clear, popup);
    frame.render_widget(Block::default().style(theme::modal_style()), popup);
    hit_map.register(popup, MouseTarget::ModalBody);

    // 左侧 1 列暖色强调竖条 + 顶部标题条
    frame.render_widget(
        Block::default().style(Style::default().bg(accent)),
        Rect::new(popup.x, popup.y, 1, popup.height),
    );
    let title_bar = Rect::new(popup.x + 1, popup.y, popup.width.saturating_sub(1), 1);
    frame.render_widget(
        Paragraph::new(Span::styled(
            format!(
                "  {}",
                theme::truncate_display(title, usize::from(title_bar.width.saturating_sub(3)))
            ),
            Style::default()
                .fg(accent)
                .bg(theme::colors().bg_card_inner)
                .add_modifier(Modifier::BOLD),
        ))
        .style(Style::default().bg(theme::colors().bg_card_inner)),
        title_bar,
    );

    let top_pad = u16::from(popup.height >= 10);
    Rect::new(
        popup.x + 3,
        popup.y + 1 + top_pad,
        popup.width.saturating_sub(5),
        popup.height.saturating_sub(2 + top_pad),
    )
}

fn render_command_palette(
    frame: &mut Frame<'_>,
    full_area: Rect,
    query: &str,
    selected: usize,
    state: &AppState,
    hit_map: &mut HitMap,
) {
    use crate::action::SearchScope;
    let lang = state.language;
    let colors = theme::colors();
    let palette = &state.palette;
    let width = full_area.width.saturating_sub(4).min(98);
    let mut popup = centered_rect(full_area, 100, 22);
    popup.x += (popup.width - width) / 2;
    popup.width = width;
    // 缩短结果区时保留顶部锚点，鼠标仍在原来的搜索分类上。
    popup.height = popup.height.min(9 + palette.len().clamp(1, 13) as u16);
    let inner = render_modal_shell(
        frame,
        popup,
        t(lang, "命令面板", "Command palette"),
        colors.accent,
        hit_map,
    );
    if inner.height < 7 || inner.width < 20 {
        return;
    }
    let close = Rect::new(inner.right() - 7, popup.y, 7, 1);
    frame.render_widget(Paragraph::new("[ Esc ]").style(theme::muted_style()), close);
    hit_map.register(close, MouseTarget::ModalCancel);
    let width = usize::from(inner.width);
    let row = |n| Rect::new(inner.x, inner.y + n, inner.width, 1);
    let selected = selected.min(palette.len().saturating_sub(1));
    let position = format!(
        " {} / {} ",
        (selected + 1).min(palette.len()),
        palette.len()
    );
    let query_width = width.saturating_sub(position.len() + 5);
    let (text, style) = if query.is_empty() {
        (
            theme::truncate_display(
                t(lang, "输入名称或设置键名", "Search by name or setting key"),
                query_width,
            ),
            theme::muted_style(),
        )
    } else {
        (
            theme::input_tail(query, query_width),
            theme::primary_text_style(),
        )
    };
    let text = if query.is_empty() {
        text
    } else {
        format!("{text}_")
    };
    frame.render_widget(
        Paragraph::new(Line::from(vec![
            Span::styled(format!(" {} ", icons::CHEVRON_RIGHT), theme::title_style()),
            Span::styled(
                theme::pad_left_display(&text, width.saturating_sub(position.len() + 3)),
                style,
            ),
            Span::styled(position, theme::muted_style()),
        ]))
        .style(Style::default().bg(colors.bg_canvas)),
        row(0),
    );

    let mut x = inner.x;
    for (scope, title) in [
        (SearchScope::All, t(lang, "全部", "All")),
        (SearchScope::Commands, t(lang, "命令", "Commands")),
        (SearchScope::Nodes, t(lang, "节点", "Nodes")),
        (SearchScope::Profiles, t(lang, "订阅", "Profiles")),
        (SearchScope::Settings, t(lang, "设置", "Settings")),
    ] {
        let w = (theme::display_width(title) as u16 + 2).min(inner.right().saturating_sub(x));
        if w == 0 {
            break;
        }
        let rect = Rect::new(x, row(2).y, w, 1);
        let (label, style) = if palette.scope == scope {
            (format!("[{title}]"), theme::pill_accent_style())
        } else {
            (format!(" {title} "), theme::secondary_text_style())
        };
        frame.render_widget(Paragraph::new(label).style(style), rect);
        hit_map.register(rect, MouseTarget::CommandScope(scope));
        x += w + u16::from(width >= 49);
    }
    let area = Rect::new(inner.x, inner.y + 4, inner.width, inner.height - 6);
    hit_map.register(area, MouseTarget::ModalScrollable);
    let height = usize::from(area.height);
    let start = selected
        .saturating_sub(height / 2)
        .min(palette.len().saturating_sub(height));
    let category_w = if lang == UiLanguage::ZhCn { 7 } else { 9 };
    let title_w = ((width - category_w - 4) / 2).min(24);
    let detail_w = width - category_w - 4 - title_w;
    for idx in start..(start + height).min(palette.len()) {
        let Some(item) = palette.get(idx) else { break };
        let active = idx == selected;
        let rect = Rect::new(area.x, area.y + (idx - start) as u16, area.width, 1);
        let (category, color) =
            if item.recent.is_some() && query.is_empty() && palette.scope == SearchScope::All {
                (t(lang, "最近", "Recent"), colors.warning)
            } else {
                let color = match item.scope {
                    SearchScope::Profiles => colors.success,
                    SearchScope::Nodes => colors.info,
                    SearchScope::Settings => colors.accent,
                    _ => colors.text_muted,
                };
                (item.category(lang), color)
            };
        let bg = if active {
            colors.bg_active_tint
        } else {
            colors.bg_modal
        };
        let style = Style::default().bg(bg);
        let name = if active {
            style.fg(colors.accent).add_modifier(Modifier::BOLD)
        } else {
            style.fg(colors.text_primary)
        };
        let line = Line::from(vec![
            Span::styled(if active { " > " } else { "   " }, name),
            Span::styled(
                theme::pad_left_display(category, category_w),
                style.fg(color),
            ),
            Span::styled(theme::pad_left_display(&item.title, title_w), name),
            Span::raw(" "),
            Span::styled(
                theme::truncate_display(&item.detail, detail_w),
                style.fg(colors.text_secondary),
            ),
        ]);
        frame.render_widget(Paragraph::new(line).style(style), rect);
        hit_map.register(rect, MouseTarget::CommandPaletteRow(idx));
    }
    if palette.len() == 0 {
        frame.render_widget(
            Paragraph::new(t(
                lang,
                "未找到结果，按 Ctrl+U 清空或 Tab 切换分类",
                "No matches. Ctrl+U clears, Tab changes scope.",
            ))
            .style(theme::muted_style()),
            area,
        );
    }
    let footer = t(
        lang,
        "Tab 切换分类    Enter 打开    Ctrl+U 清空    Esc 关闭",
        "Tab category    Enter open    Ctrl+U clear    Esc close",
    );
    let compact = t(
        lang,
        "Tab 分类   Enter 打开   Esc 关闭",
        "Tab category   Enter open   Esc close",
    );
    let hint = if width >= theme::display_width(footer) {
        footer
    } else {
        compact
    };
    frame.render_widget(
        Paragraph::new(hint).style(theme::muted_style()),
        row(inner.height - 1),
    );
}

fn render_help_modal(
    frame: &mut Frame<'_>,
    full_area: Rect,
    scroll: usize,
    lang: UiLanguage,
    hit_map: &mut HitMap,
) {
    let popup = centered_rect(full_area, 76, 24);
    let inner = render_modal_shell(
        frame,
        popup,
        t(lang, "快捷键与鼠标交互说明", "Keybindings & Mouse Help"),
        theme::colors().accent,
        hit_map,
    );
    if inner.height < 3 || inner.width < 10 {
        return;
    }

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Min(3), Constraint::Length(1)])
        .split(inner);
    hit_map.register(chunks[0], MouseTarget::ModalScrollable);

    let help_lines: Vec<Line<'static>> = match lang {
        UiLanguage::ZhCn => vec![
            Line::from(Span::styled("全局快捷键", theme::title_style())),
            Line::from(
                "  1~6 / Tab / Shift+Tab   切换 6 大主页面（仪表盘/代理/配置/请求/流量/工具）",
            ),
            Line::from(
                "  Ctrl+P / :              打开命令面板（requests / traffic / logs / dns / lang）",
            ),
            Line::from("  ?                       开关本帮助浮层"),
            Line::from("  m / r                   循环出站模式 / 刷新当前页面"),
            Line::from("  Esc                     返回工具主菜单 / 关闭弹窗 / 清除过滤"),
            Line::from("  q / Ctrl+C              安全退出 cordtui（后台内核持续运行）"),
            Line::from(""),
            Line::from(Span::styled("页面专属快捷键", theme::title_style())),
            Line::from("  仪表盘:   T / Space 切 TUN | L 切局域网代理 | p 刷新探针"),
            Line::from(
                "  代理页:   [/] 切组 | 方向键/hjkl 移动 | L 定位 | Enter 切换 | t/T 测速 | s 排序 | u 取消固定",
            ),
            Line::from(
                "  配置页:   Enter 激活 | a 导入 | n 节点同步 | u 更新 | U 全部更新 | v 校验 | d 删除",
            ),
            Line::from(
                "  请求页:   h/l 连接与DNS | n DNS查询 | x/X 断开 | s 排序 | Space 暂停 | / 过滤",
            ),
            Line::from("  流量统计: v 切日/周/月 | [/] 翻页周期 | r 刷新快照"),
            Line::from("  工具页:   j/k 移动 | Enter 进入子页 | Esc 返回 | 日志内 Space/f/c"),
            Line::from(""),
            Line::from(Span::styled("鼠标交互", theme::title_style())),
            Line::from("  点击侧边栏、Dashboard 胶囊开关、策略组卡片与工具分组菜单直达对应功能"),
            Line::from("  代理页单击任意节点卡片立即选中并切换；滚轮滚动所在面板"),
        ],
        UiLanguage::EnUs => vec![
            Line::from(Span::styled("Global", theme::title_style())),
            Line::from("  1~6 / Tab / Shift+Tab   Switch 6 main pages"),
            Line::from(
                "  Ctrl+P / :              Command palette (requests / traffic / logs / dns / lang)",
            ),
            Line::from("  ?                       Toggle this help overlay"),
            Line::from("  m / r                   Cycle outbound mode / refresh view"),
            Line::from("  Esc                     Back to Tools menu / close modal / clear filter"),
            Line::from("  q / Ctrl+C              Quit cordtui (core stays running)"),
            Line::from(""),
            Line::from(Span::styled("Page Shortcuts", theme::title_style())),
            Line::from("  Dashboard: T / Space TUN | L Allow LAN | p Refresh probes"),
            Line::from(
                "  Proxies:   [/] Group | Arrows/hjkl Move | L Locate | Enter Select | t/T Delay | s Sort | u Unfix",
            ),
            Line::from(
                "  Profiles:  Enter Activate | a Import | n Sync | u Update | U All | v Validate | d Delete",
            ),
            Line::from(
                "  Requests:  h/l Conn/DNS | n DNS Query | x/X Close | s Sort | Space Pause | / Filter",
            ),
            Line::from("  Traffic:   v Day/Week/Month | [/] Prev/Next Period | r Refresh"),
            Line::from("  Tools:     j/k Move | Enter Open | Esc Back | Logs: Space/f/c"),
            Line::from(""),
            Line::from(Span::styled("Mouse", theme::title_style())),
            Line::from(
                "  Click sidebar items, Dashboard pills/toggles, group cards, and Tools menu rows",
            ),
            Line::from(
                "  Single-click any proxy card to switch immediately; wheel scrolls hovered pane",
            ),
        ],
    };

    let max_scroll = help_lines
        .len()
        .saturating_sub(usize::from(chunks[0].height));
    let scroll_y = scroll.min(max_scroll) as u16;
    frame.render_widget(
        Paragraph::new(help_lines)
            .style(theme::modal_style())
            .scroll((scroll_y, 0))
            .wrap(Wrap { trim: false }),
        chunks[0],
    );

    let close_label = format!("[ {} (Esc) ]", t(lang, "关闭", "Close"));
    let btn_w = (theme::display_width(&close_label) as u16).min(chunks[1].width);
    let btn_rect = Rect::new(
        chunks[1].x + chunks[1].width.saturating_sub(btn_w),
        chunks[1].y,
        btn_w,
        1,
    );
    frame.render_widget(
        Paragraph::new(Span::styled(close_label, theme::pill_accent_style())),
        btn_rect,
    );
    hit_map.register(btn_rect, MouseTarget::ModalCancel);
}

fn render_confirm_modal(
    frame: &mut Frame<'_>,
    area: Rect,
    modal: &ModalState,
    lang: UiLanguage,
    hit_map: &mut HitMap,
) -> usize {
    let ModalState::Confirm {
        title,
        message,
        action,
        focus_confirm,
        scroll,
    } = modal
    else {
        return 0;
    };
    let pct = if area.width < 95 { 92 } else { 56 };
    let body = Paragraph::new(message.as_str())
        .style(theme::modal_style())
        .wrap(Wrap { trim: false });
    let width = centered_rect(area, pct, 9).width.saturating_sub(5);
    let lines = body.line_count(width);
    let popup = centered_rect(
        area,
        pct,
        (lines.min(usize::from(area.height)) as u16)
            .saturating_add(5)
            .max(7),
    );
    let inner = render_modal_shell(frame, popup, title, theme::colors().warning, hit_map);
    if inner.height < 2 || inner.width < 10 {
        return 0;
    }
    let [text, buttons] =
        Layout::vertical([Constraint::Min(1), Constraint::Length(1)]).areas(inner);
    let text = if popup.height < 10 && usize::from(text.height) > lines + 1 {
        Rect::new(text.x, text.y + 1, text.width, text.height - 1)
    } else {
        text
    };
    let offset = (*scroll)
        .min(lines.saturating_sub(text.height as usize))
        .min(u16::MAX as usize);
    frame.render_widget(body.scroll((offset as u16, 0)), text);
    hit_map.register(text, MouseTarget::ModalScrollable);
    if lines > text.height as usize {
        let hint = format!("↑↓ {}/{} ", offset + 1, lines);
        let w = (theme::display_width(&hint) as u16).min(popup.width);
        frame.render_widget(
            Paragraph::new(hint).style(theme::modal_style()),
            Rect::new(popup.right() - w, popup.y, w, 1),
        );
    }
    if matches!(
        action,
        crate::action::ConfirmAction::InspectDeleteProfile { .. }
    ) {
        frame.render_widget(
            Paragraph::new(t(
                lang,
                "检查关联中…  Esc 取消",
                "Checking bindings…  Esc Cancel",
            ))
            .style(theme::modal_style()),
            buttons,
        );
        hit_map.register(buttons, MouseTarget::ModalCancel);
    } else {
        render_cancel_confirm_buttons(
            frame,
            buttons,
            &format!("[ {} (n) ]", t(lang, "取消", "Cancel")),
            &format!("[ {} (y) ]", t(lang, "确认", "Confirm")),
            if *focus_confirm {
                crate::action::FormFocus::Submit
            } else {
                crate::action::FormFocus::Cancel
            },
            hit_map,
        );
    }
    offset
}

#[allow(clippy::too_many_arguments)]
fn render_import_modal(
    frame: &mut Frame<'_>,
    full_area: Rect,
    name: &str,
    source: &str,
    focus: ImportField,
    prefer_local_file: bool,
    error: Option<&str>,
    lang: UiLanguage,
    hit_map: &mut HitMap,
) {
    let popup = form_rect(full_area, 13);
    let title = if prefer_local_file {
        t(lang, "导入本地配置", "Import Local YAML File")
    } else {
        t(lang, "导入订阅", "Import subscription")
    };
    let inner = render_modal_shell(frame, popup, title, theme::colors().accent, hit_map);
    if inner.height < 6 || inner.width < 14 {
        return;
    }

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Min(1),
            Constraint::Length(1),
        ])
        .split(inner);

    frame.render_widget(
        Paragraph::new(Span::styled(
            t(lang, "配置名称", "Profile name"),
            theme::secondary_text_style(),
        ))
        .style(theme::modal_style()),
        chunks[0],
    );
    input_with_hint(
        frame,
        chunks[1],
        name,
        focus == ImportField::Name,
        MouseTarget::ImportNameInput,
        hit_map,
        t(lang, "例如 工作", "e.g. Work"),
    );

    let source_label = if prefer_local_file {
        t(lang, "本地 YAML 文件路径", "Local YAML File Path")
    } else {
        t(
            lang,
            "订阅 URL 或本地 YAML 路径",
            "Subscription URL or local YAML path",
        )
    };
    frame.render_widget(
        Paragraph::new(Span::styled(source_label, theme::secondary_text_style()))
            .style(theme::modal_style()),
        chunks[3],
    );
    input_with_hint(
        frame,
        chunks[4],
        source,
        focus == ImportField::Source,
        MouseTarget::ImportSourceInput,
        hit_map,
        if prefer_local_file {
            "config.yaml"
        } else {
            "https://example.com/config.yaml"
        },
    );

    if let Some(err) = error {
        frame.render_widget(
            Paragraph::new(Span::styled(format!(" {err}"), theme::status_error_style()))
                .style(theme::modal_style())
                .wrap(Wrap { trim: false }),
            chunks[5],
        );
    } else {
        let help = if focus == ImportField::Name {
            t(
                lang,
                "输入名称，Tab 切换到来源",
                "Enter a name. Tab moves to the source.",
            )
        } else {
            t(
                lang,
                "使用 HTTP、HTTPS 或本地 YAML 文件路径",
                "HTTP, HTTPS or local YAML file path",
            )
        };
        frame.render_widget(
            Paragraph::new(help).style(theme::secondary_text_style()),
            super::row(chunks[5], 1),
        );
    }

    render_cancel_confirm_buttons(
        frame,
        chunks[6],
        &format!("[ {} (Esc) ]", t(lang, "取消", "Cancel")),
        &format!("[ {} (Enter) ]", t(lang, "导入", "Import")),
        hit_map.form_focus,
        hit_map,
    );
}

#[allow(clippy::too_many_arguments)]
fn render_dns_query_modal(
    frame: &mut Frame<'_>,
    full_area: Rect,
    domain: &str,
    record_type: &str,
    focus: DnsQueryField,
    error: Option<&str>,
    lang: UiLanguage,
    hit_map: &mut HitMap,
) {
    let popup = form_rect(full_area, 13);
    let inner = render_modal_shell(
        frame,
        popup,
        t(lang, "发起实时 DNS 查询", "Interactive DNS Query"),
        theme::colors().accent,
        hit_map,
    );
    if inner.height < 6 || inner.width < 14 {
        return;
    }

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Min(1),
            Constraint::Length(1),
        ])
        .split(inner);

    frame.render_widget(
        Paragraph::new(Span::styled(
            t(lang, "目标域名", "Domain"),
            theme::secondary_text_style(),
        ))
        .style(theme::modal_style()),
        chunks[0],
    );
    input_with_hint(
        frame,
        chunks[1],
        domain,
        focus == DnsQueryField::Domain,
        MouseTarget::DnsQueryInput(DnsQueryField::Domain),
        hit_map,
        "example.com",
    );

    frame.render_widget(
        Paragraph::new(Span::styled(
            t(lang, "记录类型", "Record type"),
            theme::secondary_text_style(),
        ))
        .style(theme::modal_style()),
        chunks[3],
    );
    input_with_hint(
        frame,
        chunks[4],
        record_type,
        focus == DnsQueryField::RecordType,
        MouseTarget::DnsQueryInput(DnsQueryField::RecordType),
        hit_map,
        "A",
    );

    if let Some(err) = error {
        frame.render_widget(
            Paragraph::new(Span::styled(format!(" {err}"), theme::status_error_style()))
                .style(theme::modal_style())
                .wrap(Wrap { trim: false }),
            chunks[5],
        );
    } else {
        let help = if focus == DnsQueryField::Domain {
            t(
                lang,
                "只输入域名，无需协议和路径",
                "Enter a domain without scheme or path.",
            )
        } else {
            t(
                lang,
                "例如 A、AAAA、CNAME、TXT，留空查询 A",
                "A, AAAA, CNAME or TXT. Blank defaults to A.",
            )
        };
        frame.render_widget(
            Paragraph::new(help).style(theme::secondary_text_style()),
            super::row(chunks[5], 1),
        );
    }

    render_cancel_confirm_buttons(
        frame,
        chunks[6],
        &format!("[ {} (Esc) ]", t(lang, "取消", "Cancel")),
        &format!("[ {} (Enter) ]", t(lang, "查询", "Query")),
        hit_map.form_focus,
        hit_map,
    );
}

/// 60 列终端也为中英文按钮预留完整一行，大屏上的单字段表单不随窗口无限拉宽。
pub(crate) fn form_rect(area: Rect, height: u16) -> Rect {
    let mut popup = centered_rect(area, 92, height);
    popup.width = popup.width.min(80);
    popup.x = area.x + area.width.saturating_sub(popup.width) / 2;
    popup
}

pub(crate) fn render_input_box(
    frame: &mut Frame<'_>,
    rect: Rect,
    value: &str,
    focused: bool,
    target: MouseTarget,
    hit_map: &mut HitMap,
) {
    input_with_hint(frame, rect, value, focused, target, hit_map, "…");
}

pub(crate) fn input_with_hint(
    frame: &mut Frame<'_>,
    rect: Rect,
    value: &str,
    focused: bool,
    target: MouseTarget,
    hit_map: &mut HitMap,
    hint: &str,
) {
    if rect.width < 3 || rect.height == 0 {
        return;
    }
    let focused = focused && hit_map.form_focus == crate::action::FormFocus::Field;
    let colors = theme::colors();
    let style = if focused {
        theme::active_tint_style()
    } else {
        theme::primary_text_style().bg(colors.bg_canvas)
    };
    let pad = u16::from(rect.width >= 8);
    let width = usize::from(rect.width - 2 - pad * 2);
    let edge = "|";
    let border = (if focused {
        style.add_modifier(Modifier::BOLD)
    } else {
        style
    })
    .fg(if focused {
        colors.accent
    } else {
        colors.text_muted
    });
    frame.render_widget(Block::default().style(style), rect);
    let source = matches!(
        target,
        MouseTarget::ImportSourceInput
            | MouseTarget::EditProfileInput(crate::action::EditProfileField::SourceUrl)
    );
    let text = if focused {
        let tail = theme::input_tail(value, width.saturating_sub(1));
        format!("{tail}_")
    } else if value.is_empty() {
        hint.into()
    } else if source && value.contains("://") {
        theme::truncate_display(&theme::redact_source_url(value), width)
    } else {
        theme::truncate_display(value, width)
    };
    let ink = if !focused && value.is_empty() {
        style.fg(colors.text_muted)
    } else {
        style
    };
    frame.render_widget(
        Paragraph::new(text).style(ink),
        Rect::new(rect.x + 1 + pad, rect.y, width as u16, 1),
    );
    for x in [rect.x, rect.right() - 1] {
        frame.render_widget(
            Paragraph::new(edge).style(border),
            Rect::new(x, rect.y, 1, 1),
        );
    }
    hit_map.register(rect, target);
}

#[allow(clippy::too_many_arguments)]
fn render_warnings_modal(
    frame: &mut Frame<'_>,
    full_area: Rect,
    profile_name: &str,
    warnings: &[cordtui_domain::ValidationWarning],
    scroll: usize,
    reloaded: bool,
    ephemeral_payload: bool,
    lang: UiLanguage,
    hit_map: &mut HitMap,
) {
    let popup = centered_rect(full_area, 76, 19);
    let title = match (reloaded, lang) {
        (true, UiLanguage::ZhCn) => {
            format!("已激活 '{}' ({} 条告警)", profile_name, warnings.len())
        }
        (false, UiLanguage::ZhCn) => {
            format!("配置 '{}' 校验告警 ({})", profile_name, warnings.len())
        }
        (true, UiLanguage::EnUs) => {
            format!(
                "Activated '{}' with {} Warning(s)",
                profile_name,
                warnings.len()
            )
        }
        (false, UiLanguage::EnUs) => {
            format!(
                "Validation Warnings for '{}' ({})",
                profile_name,
                warnings.len()
            )
        }
    };
    let inner = render_modal_shell(frame, popup, &title, theme::colors().warning, hit_map);
    if inner.height < 3 || inner.width < 12 {
        return;
    }

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Min(2), Constraint::Length(1)])
        .split(inner);
    hit_map.register(chunks[0], MouseTarget::ModalScrollable);

    let mut lines: Vec<Line<'static>> = Vec::new();
    if ephemeral_payload {
        lines.push(Line::from(Span::styled(
            t(
                lang,
                " [!] 当前通过临时 Payload 重载：服务重启或 SIGHUP 后将回退至磁盘配置。",
                " [!] Reloaded via temporary payload: changes will revert after SIGHUP or service restart.",
            ),
            theme::status_warn_style(),
        )));
        lines.push(Line::from(""));
    }
    for warning in warnings {
        lines.push(Line::from(vec![
            Span::styled(
                format!("[{}] ", warning.level.to_uppercase()),
                Style::default()
                    .fg(theme::colors().warning)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(format!("{} ", warning.code), theme::title_style()),
            Span::styled(format!("({}) ", warning.path), theme::muted_style()),
            Span::styled(warning.message.clone(), theme::primary_text_style()),
        ]));
    }

    let max_scroll = lines.len().saturating_sub(usize::from(chunks[0].height));
    let scroll_y = scroll.min(max_scroll) as u16;
    frame.render_widget(
        Paragraph::new(lines)
            .style(theme::modal_style())
            .scroll((scroll_y, 0))
            .wrap(Wrap { trim: false }),
        chunks[0],
    );

    let close_label = format!("[ {} (Esc/Enter) ]", t(lang, "关闭", "Close"));
    let btn_w = (theme::display_width(&close_label) as u16).min(chunks[1].width);
    let btn_rect = Rect::new(
        chunks[1].x + chunks[1].width.saturating_sub(btn_w),
        chunks[1].y,
        btn_w,
        1,
    );
    frame.render_widget(
        Paragraph::new(Span::styled(
            close_label,
            theme::pill_badge_style(theme::colors().text_on_accent, theme::colors().warning)
                .add_modifier(theme::emphasis()),
        )),
        btn_rect,
    );
    hit_map.register(btn_rect, MouseTarget::ModalCancel);
}

fn render_text_detail(
    frame: &mut Frame<'_>,
    area: Rect,
    title: &str,
    body: &str,
    scroll: usize,
    lang: UiLanguage,
    hit_map: &mut HitMap,
) -> usize {
    let percent = if area.width < 95 { 92 } else { 84 };
    let width = centered_rect(area, percent, 8).width.saturating_sub(5);
    let text = Paragraph::new(body)
        .wrap(Wrap { trim: false })
        .style(theme::modal_style());
    let lines = text.line_count(width);
    let height = (lines.min(usize::from(area.height)) as u16)
        .saturating_add(5)
        .max(7);
    let popup = centered_rect(area, percent, height);
    let inner = render_modal_shell(frame, popup, title, theme::colors().accent, hit_map);
    if inner.width < 8 || inner.height < 2 {
        return 0;
    }
    let [mut content, footer] =
        Layout::vertical([Constraint::Min(1), Constraint::Length(1)]).areas(inner);
    if popup.height < 10 && usize::from(content.height) > lines + 1 {
        content.y += 1;
        content.height -= 1;
    }
    hit_map.register(content, MouseTarget::ModalScrollable);
    let offset = scroll
        .min(lines.saturating_sub(usize::from(content.height)))
        .min(u16::MAX as usize);
    frame.render_widget(text.scroll((offset as u16, 0)), content);
    let label = format!("[ {} (Esc) ]", t(lang, "关闭", "Close"));
    let width = (theme::display_width(&label) as u16).min(footer.width);
    if lines > usize::from(content.height) {
        let hint = format!("↑↓ {} / {lines}", offset + 1);
        frame.render_widget(
            Paragraph::new(hint).style(theme::muted_style()),
            Rect::new(footer.x, footer.y, footer.width - width, 1),
        );
    }
    let button = Rect::new(footer.right() - width, footer.y, width, 1);
    frame.render_widget(
        Paragraph::new(label).style(theme::pill_accent_style()),
        button,
    );
    hit_map.register(button, MouseTarget::ModalCancel);
    offset
}

fn render_traffic_rank_detail_modal(
    frame: &mut Frame<'_>,
    full_area: Rect,
    state: &AppState,
    dimension: TrafficRankDimension,
    scroll: usize,
    hit_map: &mut HitMap,
) {
    let lang = state.language;
    let report = state.active_traffic_report();
    let Some(ModalState::TrafficRankDetail {
        query, selected, ..
    }) = &state.modal
    else {
        return;
    };
    let items = state.filtered_traffic_rank_items(dimension, query);
    let (dim_title, total_count, accent) = match dimension {
        TrafficRankDimension::Apps => (
            t(lang, "应用流量排行明细", "App Traffic Ranking"),
            report.total_app_count,
            theme::colors().accent,
        ),
        TrafficRankDimension::Domains => (
            t(lang, "域名流量排行明细", "Domain Traffic Ranking"),
            report.total_domain_count,
            theme::colors().info,
        ),
        TrafficRankDimension::Nodes => (
            t(lang, "节点流量排行明细", "Node Traffic Ranking"),
            report.total_node_count,
            theme::colors().success,
        ),
    };
    let title = format!("{dim_title} ({} / {total_count})   /{query}_", items.len());
    let popup = centered_rect(full_area, 72, 21);
    let inner = render_modal_shell(frame, popup, &title, accent, hit_map);
    if inner.height < 3 || inner.width < 12 {
        return;
    }

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(1),
            Constraint::Min(2),
            Constraint::Length(1),
        ])
        .split(inner);
    hit_map.register(chunks[1], MouseTarget::ModalScrollable);

    let sub = format!(
        "{}  {}  {} {}",
        report.period_label,
        icons::PIPE,
        t(lang, "周期总流量", "Period Total"),
        theme::format_bytes(report.total_bytes)
    );
    frame.render_widget(
        Paragraph::new(Span::styled(
            theme::truncate_display(&sub, usize::from(chunks[0].width)),
            theme::muted_style(),
        ))
        .style(theme::modal_style()),
        chunks[0],
    );

    if items.is_empty() {
        frame.render_widget(
            Paragraph::new(Span::styled(
                t(
                    lang,
                    "当前周期暂无采样数据",
                    "No sampled data in this period",
                ),
                theme::muted_style(),
            ))
            .style(theme::modal_style()),
            chunks[1],
        );
    } else {
        let sum_total = report
            .total_bytes
            .max(items.iter().map(|i| i.total_bytes).sum::<u64>())
            .max(1);
        let w = usize::from(chunks[1].width);
        let height = usize::from(chunks[1].height);
        let max_scroll = items.len().saturating_sub(height);
        let start = scroll
            .min(*selected)
            .max((selected + 1).saturating_sub(height))
            .min(max_scroll);

        for (row_idx, (abs_idx, item)) in items
            .iter()
            .enumerate()
            .skip(start)
            .take(height)
            .enumerate()
        {
            let ratio_pct = (item.total_bytes as f64 * 100.0 / sum_total as f64).min(100.0);
            let bytes_str = theme::format_bytes_compact(item.total_bytes);
            let right = format!("{bytes_str:>8}  {ratio_pct:5.1}%");
            let rank = format!("{:>2}. ", abs_idx + 1);
            let name_budget = w.saturating_sub(rank.len() + right.len() + 1);
            let name = theme::truncate_display(&item.name, name_budget);
            let gap = w.saturating_sub(rank.len() + theme::display_width(&name) + right.len());

            let row_rect = Rect::new(
                chunks[1].x,
                chunks[1].y + row_idx as u16,
                chunks[1].width,
                1,
            );
            hit_map.register(row_rect, MouseTarget::TrafficRankModalRow(abs_idx));
            let line = Line::from(vec![
                Span::styled(rank, theme::muted_style()),
                Span::styled(
                    name,
                    Style::default()
                        .fg(if abs_idx == *selected {
                            accent
                        } else {
                            theme::colors().text_primary
                        })
                        .bg(theme::colors().bg_modal)
                        .add_modifier(if abs_idx == *selected {
                            Modifier::BOLD
                        } else {
                            Modifier::empty()
                        }),
                ),
                Span::raw(" ".repeat(gap)),
                Span::styled(right, theme::secondary_text_style()),
            ]);
            frame.render_widget(Paragraph::new(line).style(theme::modal_style()), row_rect);
        }
    }

    let close_label = format!("[ {} (Esc) ]", t(lang, "关闭", "Close"));
    let btn_w = (theme::display_width(&close_label) as u16).min(chunks[2].width);
    let btn_rect = Rect::new(
        chunks[2].x + chunks[2].width.saturating_sub(btn_w),
        chunks[2].y,
        btn_w,
        1,
    );
    frame.render_widget(
        Paragraph::new(Span::styled(close_label, theme::pill_accent_style())),
        btn_rect,
    );
    hit_map.register(btn_rect, MouseTarget::ModalCancel);
}

fn render_proxy_group_picker_modal(
    frame: &mut Frame<'_>,
    full_area: Rect,
    state: &AppState,
    selected: usize,
    scroll: usize,
    lang: UiLanguage,
    hit_map: &mut HitMap,
) {
    let popup = centered_rect(full_area, 64, 18);
    let inner = render_modal_shell(
        frame,
        popup,
        t(
            lang,
            "选择策略组 (Enter/单击跳转, Esc 关闭)",
            "Select Proxy Group (Enter/Click to jump, Esc to close)",
        ),
        theme::colors().accent,
        hit_map,
    );
    if inner.height < 3 || inner.width < 12 {
        return;
    }

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .spacing(1)
        .constraints([Constraint::Min(1), Constraint::Length(1)])
        .split(inner);

    let list_area = chunks[0];
    hit_map.register(list_area, MouseTarget::ModalScrollable);
    let groups = &state.proxies.catalog.groups;
    let visible = usize::from(list_area.height);
    let start = scroll.min(groups.len().saturating_sub(visible));

    if groups.is_empty() {
        frame.render_widget(
            Paragraph::new(Span::styled(
                t(lang, "暂无策略组", "No proxy groups"),
                theme::muted_style(),
            )),
            list_area,
        );
    } else {
        for (row_idx, (idx, group)) in groups
            .iter()
            .enumerate()
            .skip(start)
            .take(visible)
            .enumerate()
        {
            let row_rect = Rect::new(
                list_area.x,
                list_area.y + row_idx as u16,
                list_area.width,
                1,
            );
            let is_cursor = idx == selected;
            let is_current = idx == state.proxies.selected_group;
            let bg = if is_cursor {
                theme::colors().bg_active_tint
            } else {
                theme::colors().bg_modal
            };
            let style = Style::default()
                .fg(if is_cursor || is_current {
                    theme::colors().accent
                } else {
                    theme::colors().text_primary
                })
                .bg(bg)
                .add_modifier(if is_cursor || is_current {
                    Modifier::BOLD
                } else {
                    Modifier::empty()
                });
            let prefix = if is_current {
                format!("{} ", icons::CHECK)
            } else if is_cursor {
                format!("{} ", icons::ARROW_RIGHT)
            } else {
                "  ".to_owned()
            };
            let right = format!(
                "{} | {} ({})",
                group.group_type,
                group.now.as_deref().unwrap_or("-"),
                group.members.len()
            );
            let right_w = theme::display_width(&right);
            let prefix_w = theme::display_width(&prefix);
            let w = usize::from(row_rect.width);
            let name_budget = w.saturating_sub(prefix_w + right_w + 2);
            let name = theme::truncate_display(&group.name, name_budget);
            let gap = w.saturating_sub(prefix_w + theme::display_width(&name) + right_w);
            let line = Line::from(vec![
                Span::styled(prefix, style),
                Span::styled(name, style),
                Span::styled(" ".repeat(gap), Style::default().bg(bg)),
                Span::styled(
                    right,
                    Style::default().fg(theme::colors().text_muted).bg(bg),
                ),
            ]);
            frame.render_widget(Paragraph::new(line), row_rect);
            hit_map.register(row_rect, MouseTarget::ProxyGroupPickerRow(idx));
        }
    }

    let close_label = format!("[ {} (Esc) ]", t(lang, "关闭", "Close"));
    let btn_w = (theme::display_width(&close_label) as u16).min(chunks[1].width);
    let btn_rect = Rect::new(
        chunks[1].x + chunks[1].width.saturating_sub(btn_w),
        chunks[1].y,
        btn_w,
        1,
    );
    frame.render_widget(
        Paragraph::new(Span::styled(close_label, theme::pill_accent_style())),
        btn_rect,
    );
    hit_map.register(btn_rect, MouseTarget::ModalCancel);
}

pub(crate) fn render_cancel_confirm_buttons(
    frame: &mut Frame<'_>,
    area: Rect,
    cancel_label: &str,
    confirm_label: &str,
    focus: crate::action::FormFocus,
    hit_map: &mut HitMap,
) {
    let confirm_w = (theme::display_width(confirm_label) as u16).min(area.width);
    let cancel_w = (theme::display_width(cancel_label) as u16).min(area.width);
    let right_edge = area.x.saturating_add(area.width);

    if right_edge >= area.x + confirm_w {
        let confirm_x = right_edge - confirm_w;
        let confirm_rect = Rect::new(confirm_x, area.y, confirm_w, 1);
        let style = if focus == crate::action::FormFocus::Submit {
            theme::pill_accent_style()
        } else {
            theme::pill_subtle_style().bg(theme::colors().bg_track)
        };
        frame.render_widget(
            Paragraph::new(Span::styled(confirm_label, style)),
            confirm_rect,
        );
        hit_map.register(confirm_rect, MouseTarget::ModalConfirm);

        if confirm_x > area.x + cancel_w {
            let cancel_rect = Rect::new(confirm_x - cancel_w - 1, area.y, cancel_w, 1);
            let style = if focus == crate::action::FormFocus::Cancel {
                theme::pill_badge_style(theme::colors().text_on_accent, theme::colors().warning)
                    .add_modifier(theme::emphasis())
            } else {
                theme::pill_subtle_style().bg(theme::colors().bg_track)
            };
            frame.render_widget(
                Paragraph::new(Span::styled(cancel_label, style)),
                cancel_rect,
            );
            hit_map.register(cancel_rect, MouseTarget::ModalCancel);
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn render_simple_input_modal(
    frame: &mut Frame<'_>,
    full_area: Rect,
    title: &str,
    hint: &str,
    value: &str,
    error: Option<&str>,
    submit: &str,
    lang: UiLanguage,
    hit_map: &mut HitMap,
) {
    let width = form_rect(full_area, 8).width.saturating_sub(5);
    let hint = Paragraph::new(hint)
        .style(theme::secondary_text_style())
        .wrap(Wrap { trim: false });
    let hint_height = hint.line_count(width).clamp(1, 3) as u16;
    let warning = Paragraph::new(error.unwrap_or_default())
        .style(theme::status_error_style())
        .wrap(Wrap { trim: false });
    let feedback_height = warning.line_count(width).clamp(1, 4) as u16;
    let height = hint_height + feedback_height + 5;
    let popup = form_rect(full_area, height);
    let mut inner = render_modal_shell(frame, popup, title, theme::colors().accent, hit_map);
    if popup.height < 10 && inner.height >= 5 {
        inner.y += 1;
        inner.height -= 1;
    }
    if inner.height < 4 || inner.width < 14 {
        return;
    }
    let [hint_area, input, feedback, buttons] = Layout::vertical([
        Constraint::Length(hint_height),
        Constraint::Length(1),
        Constraint::Min(1),
        Constraint::Length(1),
    ])
    .areas(inner);
    frame.render_widget(hint, hint_area);
    render_input_box(frame, input, value, true, MouseTarget::FormInput, hit_map);
    frame.render_widget(warning, feedback);
    render_cancel_confirm_buttons(
        frame,
        buttons,
        &format!("[ {} (Esc) ]", t(lang, "取消", "Cancel")),
        &format!("[ {submit} (Enter) ]"),
        hit_map.form_focus,
        hit_map,
    );
}
