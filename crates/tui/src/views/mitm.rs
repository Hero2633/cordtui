//! Tools -> MITM 5 个独立二级子页视图（抓包 / 证书 / 模块 / 主机名 / 选项）。
//! - 全组件严格使用单宽安全图标（`theme::icons`），所有可交互行与按钮均注册 `HitMap`；
//! - 上游 Concord IPC 未提供的能力（如删除 CA、本地编辑模块文件）明确标注引导或只读状态，不伪造成功。

use cordtui_domain::{MitmConfig, MitmTrustState, UiLanguage};
use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Paragraph, Wrap};

use crate::hit_map::{HitMap, MouseTarget, ScrollRegion};
use crate::i18n::t;
use crate::state::AppState;
use crate::theme::{self, icons};
use crate::views::compute_scroll_offset;

/// 当内核未启用 MITM 能力时的统一说明卡片。
fn render_unsupported(
    frame: &mut Frame<'_>,
    area: Rect,
    lang: UiLanguage,
    page_zh: &str,
    page_en: &str,
) {
    let block = theme::card_block();
    let inner = block.inner(area);
    frame.render_widget(block, area);
    if inner.height == 0 || inner.width == 0 {
        return;
    }
    let lines = vec![
        Line::from(Span::styled(
            format!(
                "{} {}",
                icons::DOT_SOLID,
                t(
                    lang,
                    "当前内核未启用此功能",
                    "This feature is not enabled in the current core"
                )
            ),
            theme::status_warn_style(),
        )),
        Line::from(""),
        Line::from(match lang {
            UiLanguage::ZhCn => format!("子页：{page_zh}"),
            UiLanguage::EnUs => format!("Subpage: {page_en}"),
        }),
        Line::from(t(
            lang,
            "当前连接的 Concord 内核未启用 MITM 能力；您仍可在「请求」页查看连接分流、热点主机与 DNS 解析，或在「运行日志」排障。",
            "MITM is not enabled in the current core. You can still inspect connections, hot hosts, DNS queries, and Logs.",
        )),
    ];
    frame.render_widget(
        Paragraph::new(lines)
            .style(theme::card_style())
            .wrap(Wrap { trim: false }),
        inner,
    );
}

fn render_button_right(
    frame: &mut Frame<'_>,
    row_rect: Rect,
    right_edge: u16,
    label: &str,
    style: Style,
    target: MouseTarget,
    hit_map: &mut HitMap,
) -> u16 {
    let w = theme::display_width(label) as u16;
    if right_edge < row_rect.x.saturating_add(w) || w == 0 {
        return right_edge;
    }
    let rect = Rect::new(right_edge - w, row_rect.y, w, 1);
    frame.render_widget(Paragraph::new(Span::styled(label.to_owned(), style)), rect);
    hit_map.register(rect, target);
    rect.x.saturating_sub(1)
}

/// 子页 1：HTTPS 解密 / 抓包（Capture）。
pub fn render_capture(
    frame: &mut Frame<'_>,
    area: Rect,
    state: &mut AppState,
    hit_map: &mut HitMap,
) {
    let lang = state.language;
    if !state.capabilities.supports_mitm {
        render_unsupported(
            frame,
            area,
            lang,
            "HTTPS 解密 / 抓包",
            "HTTPS Decrypt / Capture",
        );
        return;
    }

    let top_h = if area.height >= 14 { 6 } else { 4 };
    let sections = Layout::default()
        .direction(Direction::Vertical)
        .spacing(1)
        .constraints([Constraint::Length(top_h), Constraint::Min(3)])
        .split(area);

    let top_block = theme::card_block();
    let top_inner = top_block.inner(sections[0]);
    frame.render_widget(top_block, sections[0]);

    let status = state.mitm_status.clone().unwrap_or_default();
    let cfg = state.mitm_config.clone();
    if top_inner.height > 0 && top_inner.width > 0 {
        let w = usize::from(top_inner.width);
        let row0 = Rect::new(top_inner.x, top_inner.y, top_inner.width, 1);

        // 行 1：实时抓包开关 + 总计/失败统计
        let toggle_pill = theme::toggle_pill_span(status.capture_enabled);
        let toggle_w =
            (theme::display_width(toggle_pill.content.as_ref()) as u16).min(top_inner.width);
        if top_inner.width > toggle_w + 8 {
            let toggle_rect = Rect::new(
                top_inner.x + top_inner.width - toggle_w,
                row0.y,
                toggle_w,
                1,
            );
            frame.render_widget(Paragraph::new(toggle_pill), toggle_rect);
            hit_map.register(toggle_rect, MouseTarget::ToolsMitmToggleCaptureButton);
        }
        let stats_str = match lang {
            UiLanguage::ZhCn => format!(
                "MITM 抓包  {}  总计 {}  失败 {}",
                icons::PIPE,
                status.total_exchanges,
                status.failed_exchanges
            ),
            UiLanguage::EnUs => format!(
                "MITM Capture  {}  Total {}  Failed {}",
                icons::PIPE,
                status.total_exchanges,
                status.failed_exchanges
            ),
        };
        frame.render_widget(
            Paragraph::new(Span::styled(
                theme::truncate_display(&stats_str, w.saturating_sub(usize::from(toggle_w) + 1)),
                theme::heading_style(),
            ))
            .style(theme::card_style()),
            Rect::new(row0.x, row0.y, row0.width.saturating_sub(toggle_w + 1), 1),
        );

        // 行 2：mitm.enable 解密子系统开关（开启时弹风险确认）
        if top_inner.height >= 2 {
            let row1 = Rect::new(top_inner.x, top_inner.y + 1, top_inner.width, 1);
            let btn_label = if cfg.enable {
                format!("[ {} ]", t(lang, "关闭解密", "Disable Decrypt"))
            } else {
                format!("[ {} ]", t(lang, "启用解密", "Enable Decrypt"))
            };
            let btn_style = if cfg.enable {
                theme::pill_active_tint_style()
            } else {
                theme::pill_accent_style()
            };
            let left_limit = render_button_right(
                frame,
                row1,
                row1.x + row1.width,
                &btn_label,
                btn_style,
                MouseTarget::ToolsMitmToggleEnableButton,
                hit_map,
            );
            let decrypt_state = if cfg.enable {
                t(lang, "已启用", "Enabled")
            } else {
                t(lang, "已关闭", "Disabled")
            };
            let info = format!(
                "{}: {decrypt_state}  {}  {}: {}",
                t(lang, "HTTPS 解密", "HTTPS Decrypt"),
                icons::PIPE,
                t(lang, "主机名规则", "Hostnames"),
                cfg.hostname.len()
            );
            frame.render_widget(
                Paragraph::new(Span::styled(
                    theme::truncate_display(&info, usize::from(left_limit.saturating_sub(row1.x))),
                    theme::secondary_text_style(),
                ))
                .style(theme::card_style()),
                Rect::new(row1.x, row1.y, left_limit.saturating_sub(row1.x), 1),
            );
        }

        // 行 3：CA 摘要与快捷跳转
        if top_inner.height >= 3 {
            let row2 = Rect::new(top_inner.x, top_inner.y + 2, top_inner.width, 1);
            let ca_summary = match &status.ca {
                Some(ca) if ca.installed => format!(
                    "CA: {}  {}  {}",
                    t(lang, "已生成", "Generated"),
                    icons::PIPE,
                    ca.subject.as_deref().unwrap_or("--")
                ),
                _ => format!(
                    "CA: {}",
                    t(
                        lang,
                        "未生成（前往「证书」子页生成并检查系统信任库）",
                        "Not Generated (open Certificate subpage)"
                    )
                ),
            };
            frame.render_widget(
                Paragraph::new(Span::styled(
                    theme::truncate_display(&ca_summary, w),
                    theme::muted_style(),
                ))
                .style(theme::card_style()),
                row2,
            );
        }
    }

    // 下半区：最近 HTTP 会话列表
    let list_block = theme::card_block();
    let list_inner = list_block.inner(sections[1]);
    frame.render_widget(list_block, sections[1]);
    if list_inner.height == 0 || list_inner.width == 0 {
        return;
    }
    hit_map.register(
        list_inner,
        MouseTarget::ScrollArea(ScrollRegion::ToolsMitmExchanges),
    );

    let list_title = format!(
        "{} ({})",
        t(lang, "最近 HTTP 会话", "Recent HTTP Exchanges"),
        status.recent_exchanges.len()
    );
    frame.render_widget(
        Paragraph::new(Span::styled(
            theme::truncate_display(&list_title, usize::from(list_inner.width)),
            theme::heading_style(),
        ))
        .style(theme::card_style()),
        Rect::new(list_inner.x, list_inner.y, list_inner.width, 1),
    );

    if list_inner.height < 2 {
        return;
    }
    let body = Rect::new(
        list_inner.x,
        list_inner.y + 1,
        list_inner.width,
        list_inner.height - 1,
    );
    if status.recent_exchanges.is_empty() {
        frame.render_widget(
            Paragraph::new(Span::styled(
                t(
                    lang,
                    "暂无捕获到的 HTTP 会话（按 Space 或点击右上开关开启抓包）",
                    "No HTTP exchanges captured yet (press Space or click toggle to capture)",
                ),
                theme::muted_style(),
            ))
            .style(theme::card_style()),
            Rect::new(body.x, body.y, body.width, 1),
        );
        return;
    }

    let total = status.recent_exchanges.len();
    let visible = usize::from(body.height).max(1);
    let selected = state.tools.mitm_selected.min(total - 1);
    let scroll = compute_scroll_offset(selected, state.tools.mitm_scroll, visible, total);
    state.tools.mitm_selected = selected;
    state.tools.mitm_scroll = scroll;

    for (idx, ex) in status
        .recent_exchanges
        .iter()
        .enumerate()
        .skip(scroll)
        .take(visible)
    {
        let y = body.y.saturating_add((idx - scroll) as u16);
        if y >= body.y.saturating_add(body.height) {
            break;
        }
        let row_rect = Rect::new(body.x, y, body.width, 1);
        let is_sel = idx == selected;
        let bg = if is_sel {
            theme::colors().bg_active_tint
        } else {
            theme::colors().bg_card_inner
        };
        let bg_style = Style::default().fg(theme::colors().text_primary).bg(bg);
        frame.render_widget(Block::default().style(bg_style), row_rect);
        hit_map.register(row_rect, MouseTarget::ToolsMitmExchangeRow(idx));

        if is_sel {
            frame.render_widget(
                Block::default().style(Style::default().bg(theme::colors().accent)),
                Rect::new(row_rect.x, row_rect.y, 1, 1),
            );
        }

        let cx = row_rect.x + 2;
        let cw = row_rect.width.saturating_sub(3);
        if cw == 0 {
            continue;
        }
        let w = usize::from(cw);
        let method = format!(
            "{:<6}",
            if ex.method.is_empty() {
                "HTTP"
            } else {
                &ex.method
            }
        );
        let (status_str, status_color) = match (ex.status, ex.error.as_deref()) {
            (Some(code), _) if code < 400 => (format!(" {code} "), theme::colors().success),
            (Some(code), _) if code < 500 => (format!(" {code} "), theme::colors().warning),
            (Some(code), _) => (format!(" {code} "), theme::colors().danger),
            (None, Some(_)) => (" ERR ".to_owned(), theme::colors().danger),
            (None, None) => (" --- ".to_owned(), theme::colors().text_muted),
        };
        let right = match (ex.duration_ms, ex.error.as_deref()) {
            (Some(ms), _) => format!(" {ms}ms"),
            (None, Some(err)) => format!(" {}", theme::truncate_display(err, 18)),
            (None, None) => String::new(),
        };
        let target_text = format!("{}{}", ex.host, ex.path);
        let budget = w.saturating_sub(
            theme::display_width(&method)
                + theme::display_width(&status_str)
                + theme::display_width(&right)
                + 2,
        );
        let target_trunc = theme::truncate_display(&target_text, budget);
        let gap = w.saturating_sub(
            theme::display_width(&method)
                + theme::display_width(&status_str)
                + theme::display_width(&target_trunc)
                + theme::display_width(&right)
                + 2,
        );
        let line = Line::from(vec![
            Span::styled(
                method,
                Style::default()
                    .fg(theme::colors().accent)
                    .bg(bg)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(" ", bg_style),
            Span::styled(status_str, Style::default().fg(status_color).bg(bg)),
            Span::styled(" ", bg_style),
            Span::styled(target_trunc, bg_style),
            Span::styled(" ".repeat(gap), bg_style),
            Span::styled(
                right,
                Style::default().fg(theme::colors().text_muted).bg(bg),
            ),
        ]);
        frame.render_widget(
            Paragraph::new(line).style(bg_style),
            Rect::new(cx, row_rect.y, cw, 1),
        );
    }
}

/// 子页 2：证书（Certificates — 元信息、Linux 信任库检查、生成/重生成、导出 PEM 与安装/移除引导）。
pub fn render_certificate(
    frame: &mut Frame<'_>,
    area: Rect,
    state: &AppState,
    hit_map: &mut HitMap,
) {
    let lang = state.language;
    if !state.capabilities.supports_mitm {
        render_unsupported(frame, area, lang, "证书", "Certificate");
        return;
    }

    let ca = state.mitm_status.as_ref().and_then(|s| s.ca.as_ref());
    let trust = state.mitm_trust.as_ref();

    let sections = Layout::default()
        .direction(Direction::Vertical)
        .spacing(1)
        .constraints([Constraint::Length(8), Constraint::Min(6)])
        .split(area);

    // 上卡片：CA 元信息 + 操作按钮
    let top_block = theme::card_block();
    let top_inner = top_block.inner(sections[0]);
    frame.render_widget(top_block, sections[0]);
    if top_inner.height > 0 && top_inner.width > 0 {
        let w = usize::from(top_inner.width);
        let row0 = Rect::new(top_inner.x, top_inner.y, top_inner.width, 1);

        let mut right_x = row0.x + row0.width;
        let regen_label = if ca.is_some() {
            format!("[ {} ]", t(lang, "重生成 CA", "Regenerate"))
        } else {
            format!("[ {} ]", t(lang, "生成 CA", "Generate CA"))
        };
        right_x = render_button_right(
            frame,
            row0,
            right_x,
            &regen_label,
            theme::pill_accent_style(),
            MouseTarget::ToolsMitmGenerateCaButton,
            hit_map,
        );
        if ca.is_some() {
            right_x = render_button_right(
                frame,
                row0,
                right_x,
                &format!("[ {} ]", t(lang, "导出 PEM", "Export PEM")),
                theme::pill_subtle_style(),
                MouseTarget::ToolsMitmExportCaButton,
                hit_map,
            );
        }
        right_x = render_button_right(
            frame,
            row0,
            right_x,
            &format!("[ {} ]", t(lang, "复检信任", "Check Trust")),
            theme::pill_subtle_style(),
            MouseTarget::ToolsMitmCheckTrustButton,
            hit_map,
        );

        let (trust_label, trust_style) = match trust.map(|t| t.state) {
            Some(MitmTrustState::Trusted) => {
                (t(lang, "系统已信任", "Trusted"), theme::status_ok_style())
            }
            Some(MitmTrustState::NotInstalled) => (
                t(lang, "未安装到系统信任库", "Not Installed"),
                theme::status_warn_style(),
            ),
            Some(MitmTrustState::Untrusted) => (
                t(lang, "已安装但未受信任", "Untrusted"),
                theme::status_warn_style(),
            ),
            Some(MitmTrustState::NotGenerated) => (
                t(lang, "尚未生成 CA", "Not Generated"),
                theme::muted_style(),
            ),
            Some(MitmTrustState::Unknown) | None => {
                (t(lang, "待检查 / 未知", "Unknown"), theme::muted_style())
            }
        };
        frame.render_widget(
            Paragraph::new(Line::from(vec![
                Span::styled(t(lang, "信任状态：", "Trust: "), theme::heading_style()),
                Span::styled(trust_label, trust_style),
            ]))
            .style(theme::card_style()),
            Rect::new(row0.x, row0.y, right_x.saturating_sub(row0.x), 1),
        );

        let meta_lines = if let Some(info) = ca {
            vec![
                Line::from(format!(
                    "{}: {}",
                    t(lang, "主题", "Subject"),
                    info.subject.as_deref().unwrap_or("--")
                )),
                Line::from(format!(
                    "{}: {}",
                    t(lang, "SHA-256 指纹", "SHA-256"),
                    info.fingerprint.as_deref().unwrap_or("--")
                )),
                Line::from(format!(
                    "{}: {}  {}  {}: {}",
                    t(lang, "生效时间", "Not Before"),
                    info.not_before.as_deref().unwrap_or("--"),
                    icons::PIPE,
                    t(lang, "过期时间", "Not After"),
                    info.not_after.as_deref().unwrap_or("--")
                )),
                Line::from(Span::styled(
                    t(
                        lang,
                        "删除 CA 说明：上游 Concord IPC 未提供删除 CA 接口；可先按下方命令从系统信任库移除。",
                        "CA Removal: Concord IPC has no delete-CA method; use the manual OS removal command below.",
                    ),
                    theme::muted_style(),
                )),
            ]
        } else {
            vec![
                Line::from(t(
                    lang,
                    "当前尚未生成根 CA 证书，点击右上 [ 生成 CA ] 或按 g 创建。",
                    "No root CA generated yet. Click [ Generate CA ] or press g.",
                )),
                Line::from(Span::styled(
                    theme::truncate_display(
                        t(
                            lang,
                            "生成后可导出 PEM 文件并导入系统信任库，以供 HTTPS 解密校验。",
                            "After generation, export the PEM file and install it into the OS trust store.",
                        ),
                        w,
                    ),
                    theme::muted_style(),
                )),
            ]
        };

        if top_inner.height >= 2 {
            frame.render_widget(
                Paragraph::new(meta_lines)
                    .style(theme::card_style())
                    .wrap(Wrap { trim: false }),
                Rect::new(
                    top_inner.x,
                    top_inner.y + 1,
                    top_inner.width,
                    top_inner.height - 1,
                ),
            );
        }
    }

    // 下卡片：检查详情 + 安装/移除引导命令（只读安全提示，不自动提权）
    let bot_block = theme::card_block();
    let bot_inner = bot_block.inner(sections[1]);
    frame.render_widget(bot_block, sections[1]);
    if bot_inner.height == 0 || bot_inner.width == 0 {
        return;
    }

    let mut lines = vec![Line::from(Span::styled(
        t(
            lang,
            "Linux 系统信任库检测与手动运维命令（不自动提权）",
            "Linux Trust Store Check & Manual Commands (no auto-elevation)",
        ),
        theme::heading_style(),
    ))];

    if let Some(check) = trust {
        if let Some(detail) = &check.detail {
            lines.push(Line::from(format!("{} {detail}", icons::DOT_SOLID)));
        }
        if !check.checked_bundles.is_empty() {
            lines.push(Line::from(Span::styled(
                format!(
                    "{}: {}",
                    t(lang, "已检测 Bundle", "Checked bundles"),
                    check.checked_bundles.join(", ")
                ),
                theme::muted_style(),
            )));
        }
        lines.push(Line::from(""));
        lines.push(Line::from(Span::styled(
            t(lang, "安装命令：", "Install command:"),
            Style::default()
                .fg(theme::colors().accent)
                .bg(theme::colors().bg_card),
        )));
        lines.push(Line::from(check.install_hint.clone()));
        lines.push(Line::from(""));
        lines.push(Line::from(Span::styled(
            t(
                lang,
                "移除命令（仅清理系统信任库）：",
                "Remove command (OS store only):",
            ),
            Style::default()
                .fg(theme::colors().warning)
                .bg(theme::colors().bg_card),
        )));
        lines.push(Line::from(check.remove_hint.clone()));
    } else {
        lines.push(Line::from(Span::styled(
            t(
                lang,
                "点击 [ 复检信任 ] 或按 c 扫描系统 CA Bundle。",
                "Click [ Check Trust ] or press c to scan Linux CA bundles.",
            ),
            theme::muted_style(),
        )));
    }

    frame.render_widget(
        Paragraph::new(lines)
            .style(theme::card_style())
            .wrap(Wrap { trim: false }),
        bot_inner,
    );
}

/// 子页 3：模块（Modules — `mitm.moduleStatus` / `mitm.fetchModule` / `mitm.runScript`）。
pub fn render_modules(
    frame: &mut Frame<'_>,
    area: Rect,
    state: &mut AppState,
    hit_map: &mut HitMap,
) {
    let lang = state.language;
    if !state.capabilities.supports_mitm {
        render_unsupported(frame, area, lang, "模块", "Modules");
        return;
    }

    let sections = Layout::default()
        .direction(Direction::Vertical)
        .spacing(1)
        .constraints([Constraint::Length(3), Constraint::Min(6)])
        .split(area);

    // 顶栏操作区
    let bar_block = theme::card_block();
    let bar_inner = bar_block.inner(sections[0]);
    frame.render_widget(bar_block, sections[0]);
    if bar_inner.height > 0 && bar_inner.width > 0 {
        let mut right_x = bar_inner.x + bar_inner.width;
        right_x = render_button_right(
            frame,
            bar_inner,
            right_x,
            &format!("[ {} ]", t(lang, "运行脚本", "Run Script")),
            theme::pill_accent_style(),
            MouseTarget::ToolsMitmRunScriptButton,
            hit_map,
        );
        right_x = render_button_right(
            frame,
            bar_inner,
            right_x,
            &format!("[ {} ]", t(lang, "拉取全部", "Fetch All")),
            theme::pill_subtle_style(),
            MouseTarget::ToolsMitmFetchAllModulesButton,
            hit_map,
        );
        if !state.mitm_modules.is_empty() {
            right_x = render_button_right(
                frame,
                bar_inner,
                right_x,
                &format!("[ {} ]", t(lang, "拉取选中", "Fetch Selected")),
                theme::pill_subtle_style(),
                MouseTarget::ToolsMitmFetchSelectedModuleButton,
                hit_map,
            );
        }
        let header = format!(
            "{} ({})  {}  {}",
            t(lang, "MITM 模块状态", "MITM Modules"),
            state.mitm_modules.len(),
            icons::PIPE,
            t(
                lang,
                "模块增删改请在订阅 YAML `mitm.modules` 中维护",
                "Edit module list in profile YAML `mitm.modules`"
            )
        );
        frame.render_widget(
            Paragraph::new(Span::styled(
                theme::truncate_display(&header, usize::from(right_x.saturating_sub(bar_inner.x))),
                theme::heading_style(),
            ))
            .style(theme::card_style()),
            Rect::new(
                bar_inner.x,
                bar_inner.y,
                right_x.saturating_sub(bar_inner.x),
                1,
            ),
        );
    }

    // 主体：左模块列表 / 右详情与脚本输出
    let panes = if sections[1].width >= 68 {
        Layout::default()
            .direction(Direction::Horizontal)
            .spacing(1)
            .constraints([Constraint::Percentage(42), Constraint::Percentage(58)])
            .split(sections[1])
    } else {
        Layout::default()
            .direction(Direction::Vertical)
            .spacing(1)
            .constraints([Constraint::Percentage(48), Constraint::Percentage(52)])
            .split(sections[1])
    };

    let list_block = theme::card_block();
    let list_inner = list_block.inner(panes[0]);
    frame.render_widget(list_block, panes[0]);
    hit_map.register(
        list_inner,
        MouseTarget::ScrollArea(ScrollRegion::ToolsMitmModules),
    );

    if list_inner.height > 0 && list_inner.width > 0 {
        if state.mitm_modules.is_empty() {
            frame.render_widget(
                Paragraph::new(t(
                    lang,
                    "当前生效配置未声明任何 MITM 模块。\n\n可在订阅 YAML 的 mitm.modules 下添加模块后重载查看状态。",
                    "No MITM modules declared in the active profile.\n\nAdd entries under `mitm.modules` in your profile YAML and reload.",
                ))
                .style(theme::muted_style())
                .wrap(Wrap { trim: false }),
                list_inner,
            );
        } else {
            let total = state.mitm_modules.len();
            let selected = state.tools.mitm_module_selected.min(total - 1);
            let visible = usize::from(list_inner.height).max(1);
            let scroll =
                compute_scroll_offset(selected, state.tools.mitm_module_scroll, visible, total);
            state.tools.mitm_module_selected = selected;
            state.tools.mitm_module_scroll = scroll;

            for (idx, module) in state
                .mitm_modules
                .iter()
                .enumerate()
                .skip(scroll)
                .take(visible)
            {
                let y = list_inner.y.saturating_add((idx - scroll) as u16);
                let row = Rect::new(list_inner.x, y, list_inner.width, 1);
                let is_sel = idx == selected;
                let bg = if is_sel {
                    theme::colors().bg_active_tint
                } else {
                    theme::colors().bg_card_inner
                };
                frame.render_widget(Block::default().style(Style::default().bg(bg)), row);
                hit_map.register(row, MouseTarget::ToolsMitmModuleRow(idx));
                let (badge, color) = if module.problem.is_some() {
                    (t(lang, "异常", "ERR"), theme::colors().danger)
                } else if module.in_force {
                    (t(lang, "生效", "ON"), theme::colors().success)
                } else if !module.enabled {
                    (t(lang, "停用", "OFF"), theme::colors().text_muted)
                } else {
                    (t(lang, "跳过", "SKIP"), theme::colors().warning)
                };
                let line = Line::from(vec![
                    Span::styled(
                        if is_sel {
                            format!("{} ", icons::ARROW_RIGHT)
                        } else {
                            "  ".into()
                        },
                        Style::default().fg(theme::colors().accent).bg(bg),
                    ),
                    Span::styled(format!("[{badge}] "), Style::default().fg(color).bg(bg)),
                    Span::styled(
                        theme::truncate_display(
                            &module.name,
                            usize::from(row.width).saturating_sub(10),
                        ),
                        Style::default().fg(theme::colors().text_primary).bg(bg),
                    ),
                ]);
                frame.render_widget(Paragraph::new(line), row);
            }
        }
    }

    let detail_block = theme::card_block();
    let detail_inner = detail_block.inner(panes[1]);
    frame.render_widget(detail_block, panes[1]);
    if detail_inner.height > 0 && detail_inner.width > 0 {
        let mut lines = Vec::new();
        if let Some(m) = state.mitm_modules.get(state.tools.mitm_module_selected) {
            lines.push(Line::from(Span::styled(
                format!(
                    "{}  {}  enabled={} inForce={}",
                    m.name,
                    icons::PIPE,
                    m.enabled,
                    m.in_force
                ),
                theme::heading_style(),
            )));
            if let Some(problem) = &m.problem {
                lines.push(Line::from(Span::styled(
                    format!("{} {problem}", t(lang, "问题：", "Problem: ")),
                    theme::status_error_style(),
                )));
            }
            if let Some(off) = &m.off_reason {
                lines.push(Line::from(Span::styled(
                    format!("{} {off}", t(lang, "未生效原因：", "Off reason: ")),
                    theme::status_warn_style(),
                )));
            }
            lines.push(Line::from(""));
            lines.push(Line::from(Span::styled(
                format!(
                    "{} ({})",
                    t(lang, "远程资源", "Resources"),
                    m.resources.len()
                ),
                Style::default()
                    .fg(theme::colors().accent)
                    .bg(theme::colors().bg_card),
            )));
            if m.resources.is_empty() {
                lines.push(Line::from(Span::styled(
                    t(lang, "无远程资源依赖", "No remote resources"),
                    theme::muted_style(),
                )));
            } else {
                for r in &m.resources {
                    let st_color = match r.state.as_str() {
                        "ok" => theme::colors().success,
                        "fetching" => theme::colors().info,
                        "failed" => theme::colors().danger,
                        _ => theme::colors().warning,
                    };
                    lines.push(Line::from(vec![
                        Span::styled(format!("[{}] ", r.state), Style::default().fg(st_color)),
                        Span::raw(format!("({}) {}", r.kind, r.url)),
                    ]));
                    if let Some(err) = &r.error {
                        lines.push(Line::from(Span::styled(
                            format!("  err: {err}"),
                            theme::status_error_style(),
                        )));
                    }
                }
            }
            if !m.refused_rules.is_empty() {
                lines.push(Line::from(""));
                lines.push(Line::from(Span::styled(
                    format!(
                        "{} ({})",
                        t(lang, "被拒绝规则", "Refused Rules"),
                        m.refused_rules.len()
                    ),
                    theme::status_warn_style(),
                )));
                for rule in &m.refused_rules {
                    lines.push(Line::from(format!("  - {rule}")));
                }
            }
        } else {
            lines.push(Line::from(Span::styled(
                t(
                    lang,
                    "可点击右上 [ 运行脚本 ] 调用 mitm.runScript 执行配置内已声明脚本。",
                    "Click [ Run Script ] to invoke `mitm.runScript` on a declared script.",
                ),
                theme::muted_style(),
            )));
        }

        if let Some(script) = &state.mitm_last_script_result {
            lines.push(Line::from(""));
            lines.push(Line::from(Span::styled(
                format!(
                    "{}: {}",
                    t(lang, "最近脚本输出", "Last Script Output"),
                    script.name
                ),
                Style::default()
                    .fg(theme::colors().info)
                    .bg(theme::colors().bg_card),
            )));
            if let Some(err) = &script.error {
                lines.push(Line::from(Span::styled(
                    format!("error: {err}"),
                    theme::status_error_style(),
                )));
            }
            if let Some(res) = &script.result {
                lines.push(Line::from(format!("result: {res}")));
            }
            for log in script.logs.iter().take(6) {
                lines.push(Line::from(format!("  {log}")));
            }
        }

        frame.render_widget(
            Paragraph::new(lines)
                .style(theme::card_style())
                .wrap(Wrap { trim: false }),
            detail_inner,
        );
    }
}

/// 子页 4：主机名白名单（Hostnames — 支持增删改、排序、`mitm.validate` 与保存重载）。
pub fn render_hostnames(
    frame: &mut Frame<'_>,
    area: Rect,
    state: &mut AppState,
    hit_map: &mut HitMap,
) {
    let lang = state.language;
    if !state.capabilities.supports_mitm {
        render_unsupported(frame, area, lang, "主机名", "Hostnames");
        return;
    }

    let sections = Layout::default()
        .direction(Direction::Vertical)
        .spacing(1)
        .constraints([Constraint::Length(3), Constraint::Min(5)])
        .split(area);

    let bar_block = theme::card_block();
    let bar_inner = bar_block.inner(sections[0]);
    frame.render_widget(bar_block, sections[0]);
    if bar_inner.height > 0 && bar_inner.width > 0 {
        let mut right_x = bar_inner.x + bar_inner.width;
        right_x = render_button_right(
            frame,
            bar_inner,
            right_x,
            &format!("[ {} ]", t(lang, "应用重载", "Apply")),
            if state.tools.mitm_config_dirty {
                theme::pill_accent_style()
            } else {
                theme::pill_subtle_style()
            },
            MouseTarget::ToolsMitmApplyConfigButton,
            hit_map,
        );
        right_x = render_button_right(
            frame,
            bar_inner,
            right_x,
            &format!("[ {} ]", t(lang, "校验", "Validate")),
            theme::pill_subtle_style(),
            MouseTarget::ToolsMitmValidateHostnamesButton,
            hit_map,
        );
        if !state.mitm_config.hostname.is_empty() {
            right_x = render_button_right(
                frame,
                bar_inner,
                right_x,
                &format!("[ {} ]", t(lang, "删除", "Del")),
                theme::pill_subtle_style(),
                MouseTarget::ToolsMitmDeleteHostnameButton,
                hit_map,
            );
            right_x = render_button_right(
                frame,
                bar_inner,
                right_x,
                &format!("[ {} ]", t(lang, "编辑", "Edit")),
                theme::pill_subtle_style(),
                MouseTarget::ToolsMitmEditHostnameButton,
                hit_map,
            );
        }
        right_x = render_button_right(
            frame,
            bar_inner,
            right_x,
            &format!("[ + {} ]", t(lang, "添加", "Add")),
            theme::pill_accent_style(),
            MouseTarget::ToolsMitmAddHostnameButton,
            hit_map,
        );

        let dirty_mark = if state.tools.mitm_config_dirty {
            t(lang, " [未保存]", " [unsaved]")
        } else {
            ""
        };
        let title = format!(
            "{} ({}){dirty_mark}",
            t(lang, "MITM 主机名白名单", "MITM Hostnames"),
            state.mitm_config.hostname.len()
        );
        frame.render_widget(
            Paragraph::new(Span::styled(
                theme::truncate_display(&title, usize::from(right_x.saturating_sub(bar_inner.x))),
                theme::heading_style(),
            ))
            .style(theme::card_style()),
            Rect::new(
                bar_inner.x,
                bar_inner.y,
                right_x.saturating_sub(bar_inner.x),
                1,
            ),
        );
    }

    let list_block = theme::card_block();
    let list_inner = list_block.inner(sections[1]);
    frame.render_widget(list_block, sections[1]);
    hit_map.register(
        list_inner,
        MouseTarget::ScrollArea(ScrollRegion::ToolsMitmHostnames),
    );
    if list_inner.height == 0 || list_inner.width == 0 {
        return;
    }

    if state.mitm_config.hostname.is_empty() {
        frame.render_widget(
            Paragraph::new(t(
                lang,
                "暂无主机名条目。点击右上 [ + 添加 ] 或按 a 新增（支持通配符 *.example.com 与排除前缀 -skip.example.com）。",
                "No hostnames yet. Click [ + Add ] or press a (supports wildcards *.example.com and -exclude prefixes).",
            ))
            .style(theme::muted_style())
            .wrap(Wrap { trim: false }),
            list_inner,
        );
        return;
    }

    let total = state.mitm_config.hostname.len();
    let selected = state.tools.mitm_hostname_selected.min(total - 1);
    let visible = usize::from(list_inner.height).max(1);
    let scroll = compute_scroll_offset(selected, state.tools.mitm_hostname_scroll, visible, total);
    state.tools.mitm_hostname_selected = selected;
    state.tools.mitm_hostname_scroll = scroll;

    for (idx, host) in state
        .mitm_config
        .hostname
        .iter()
        .enumerate()
        .skip(scroll)
        .take(visible)
    {
        let y = list_inner.y.saturating_add((idx - scroll) as u16);
        let row = Rect::new(list_inner.x, y, list_inner.width, 1);
        let is_sel = idx == selected;
        let issue = state
            .mitm_validation_issues
            .iter()
            .find(|i| i.list == "hostname" && usize::try_from(i.index).ok() == Some(idx));
        let is_exclude = host.trim_start().starts_with('-');
        let bg = if is_sel {
            theme::colors().bg_active_tint
        } else {
            theme::colors().bg_card_inner
        };
        frame.render_widget(Block::default().style(Style::default().bg(bg)), row);
        hit_map.register(row, MouseTarget::ToolsMitmHostnameRow(idx));

        let mut spans = vec![
            Span::styled(
                if is_sel {
                    format!("{} ", icons::ARROW_RIGHT)
                } else {
                    "  ".into()
                },
                Style::default().fg(theme::colors().accent).bg(bg),
            ),
            Span::styled(
                format!("{:>2}. ", idx + 1),
                Style::default().fg(theme::colors().text_muted).bg(bg),
            ),
            Span::styled(
                host.clone(),
                Style::default()
                    .fg(if issue.is_some() {
                        theme::colors().danger
                    } else if is_exclude {
                        theme::colors().warning
                    } else {
                        theme::colors().text_primary
                    })
                    .bg(bg),
            ),
        ];
        if is_exclude {
            spans.push(Span::styled(
                format!("  [{}]", t(lang, "排除", "EXCL")),
                Style::default().fg(theme::colors().warning).bg(bg),
            ));
        }
        if let Some(iss) = issue {
            spans.push(Span::styled(
                format!("  {} {}", icons::PIPE, iss.message),
                Style::default().fg(theme::colors().danger).bg(bg),
            ));
        }
        frame.render_widget(Paragraph::new(Line::from(spans)), row);
    }
}

/// 子页 5：MITM 4 项高级选项（Options）+ `mitm.enable` 状态。
pub fn render_options(frame: &mut Frame<'_>, area: Rect, state: &AppState, hit_map: &mut HitMap) {
    let lang = state.language;
    if !state.capabilities.supports_mitm {
        render_unsupported(frame, area, lang, "选项", "Options");
        return;
    }

    let cfg: &MitmConfig = &state.mitm_config;
    let items: [(&str, &str, bool); 4] = [
        (
            t(
                lang,
                "跳过服务器证书验证 (skipServerCertVerify)",
                "Skip Server Cert Verify",
            ),
            t(
                lang,
                "上游服务器证书无效或自签名时仍允许建立 MITM 连接",
                "Allow MITM upstream connections with invalid server certs",
            ),
            cfg.skip_server_cert_verify,
        ),
        (
            t(
                lang,
                "自动阻断 QUIC (autoQuicBlock)",
                "Auto Block QUIC (HTTP/3)",
            ),
            t(
                lang,
                "阻断 UDP 443 QUIC 以回落到可解密的 HTTPS/TCP 流量",
                "Block QUIC so clients fall back to decryptable TCP TLS",
            ),
            cfg.auto_quic_block,
        ),
        (
            t(lang, "启用 HTTP/2 (h2)", "Enable HTTP/2 (client side)"),
            t(
                lang,
                "向客户端协商 HTTP/2（服务器端默认始终协商 HTTP/2）",
                "Offer HTTP/2 to clients during TLS ALPN negotiation",
            ),
            cfg.h2,
        ),
        (
            t(
                lang,
                "本机未信任 CA 时也解密 (decryptUntrusted)",
                "Decrypt Without Local Trust",
            ),
            t(
                lang,
                "映射为 decrypt-tls: true 且清空 ca-fingerprint（仅排障场景开启）",
                "Sets decrypt-tls: true and clears ca-fingerprint (use with caution)",
            ),
            cfg.decrypt_untrusted,
        ),
    ];

    let sections = Layout::default()
        .direction(Direction::Vertical)
        .spacing(1)
        .constraints([Constraint::Length(3), Constraint::Min(8)])
        .split(area);

    let bar_block = theme::card_block();
    let bar_inner = bar_block.inner(sections[0]);
    frame.render_widget(bar_block, sections[0]);
    if bar_inner.height > 0 && bar_inner.width > 0 {
        let right_x = render_button_right(
            frame,
            bar_inner,
            bar_inner.x + bar_inner.width,
            &format!("[ {} ]", t(lang, "应用并重载", "Apply & Reload")),
            if state.tools.mitm_config_dirty {
                theme::pill_accent_style()
            } else {
                theme::pill_subtle_style()
            },
            MouseTarget::ToolsMitmApplyConfigButton,
            hit_map,
        );
        let title = if state.tools.mitm_config_dirty {
            t(
                lang,
                "MITM 选项（有未保存修改，写入 overrides.yaml）",
                "MITM Options (unsaved changes, persisted to overrides.yaml)",
            )
        } else {
            t(
                lang,
                "MITM 选项（已持久化至 overrides.yaml）",
                "MITM Options (persisted to overrides.yaml)",
            )
        };
        frame.render_widget(
            Paragraph::new(Span::styled(
                theme::truncate_display(title, usize::from(right_x.saturating_sub(bar_inner.x))),
                theme::heading_style(),
            ))
            .style(theme::card_style()),
            Rect::new(
                bar_inner.x,
                bar_inner.y,
                right_x.saturating_sub(bar_inner.x),
                1,
            ),
        );
    }

    let body_block = theme::card_block();
    let body_inner = body_block.inner(sections[1]);
    frame.render_widget(body_block, sections[1]);
    if body_inner.height == 0 || body_inner.width == 0 {
        return;
    }

    let mut y = body_inner.y;
    for (idx, (title, desc, value)) in items.iter().enumerate() {
        if y >= body_inner.y + body_inner.height {
            break;
        }
        let is_sel = idx == state.tools.mitm_option_selected;
        let row_h = if body_inner.y + body_inner.height - y >= 2 {
            2
        } else {
            1
        };
        let row_rect = Rect::new(body_inner.x, y, body_inner.width, row_h);
        let bg = if is_sel {
            theme::colors().bg_active_tint
        } else {
            theme::colors().bg_card_inner
        };
        frame.render_widget(Block::default().style(Style::default().bg(bg)), row_rect);
        hit_map.register(row_rect, MouseTarget::ToolsMitmOptionRow(idx));

        let pill = theme::toggle_pill_span(*value);
        let pw = (theme::display_width(pill.content.as_ref()) as u16).min(row_rect.width);
        if row_rect.width > pw + 6 {
            frame.render_widget(
                Paragraph::new(pill),
                Rect::new(row_rect.x + row_rect.width - pw, row_rect.y, pw, 1),
            );
        }
        let prefix = if is_sel {
            format!("{} ", icons::ARROW_RIGHT)
        } else {
            "  ".into()
        };
        frame.render_widget(
            Paragraph::new(Line::from(vec![
                Span::styled(prefix, Style::default().fg(theme::colors().accent).bg(bg)),
                Span::styled(
                    theme::truncate_display(
                        title,
                        usize::from(row_rect.width.saturating_sub(pw + 4)),
                    ),
                    Style::default()
                        .fg(theme::colors().text_primary)
                        .bg(bg)
                        .add_modifier(Modifier::BOLD),
                ),
            ])),
            Rect::new(
                row_rect.x,
                row_rect.y,
                row_rect.width.saturating_sub(pw + 1),
                1,
            ),
        );
        if row_h >= 2 {
            frame.render_widget(
                Paragraph::new(Span::styled(
                    format!(
                        "  {}",
                        theme::truncate_display(
                            desc,
                            usize::from(row_rect.width.saturating_sub(3))
                        )
                    ),
                    Style::default().fg(theme::colors().text_muted).bg(bg),
                )),
                Rect::new(row_rect.x, row_rect.y + 1, row_rect.width, 1),
            );
        }
        y = y.saturating_add(row_h + 1);
    }
}
