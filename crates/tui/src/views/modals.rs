//! 悬浮弹窗覆盖层渲染（命令面板、帮助浮层、二次确认、导入订阅、端口编辑、校验告警明细）。
//! 统一暖碳黑浮卡（`BG_MODAL`）+ 柔和圆角细边框 + `ModalBackdrop` 反向优先拦截底层点击与滚轮。

use cordtui_domain::UiLanguage;
use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Borders, Clear, Paragraph, Wrap};

use crate::action::{ImportField, ModalState};
use crate::hit_map::{HitMap, MouseTarget};
use crate::i18n::{self, t};
use crate::state::AppState;
use crate::theme;

pub fn render(frame: &mut Frame<'_>, full_area: Rect, state: &AppState, hit_map: &mut HitMap) {
    // 顶层遮罩先注册，弹窗正文与按钮后注册覆盖在遮罩之上。
    hit_map.register(full_area, MouseTarget::ModalBackdrop);

    let Some(modal) = &state.modal else {
        return;
    };
    let lang = state.language;

    match modal {
        ModalState::CommandPalette { query, selected } => {
            render_command_palette(frame, full_area, query, *selected, lang, hit_map);
        }
        ModalState::Help { scroll } => {
            render_help_modal(frame, full_area, *scroll, lang, hit_map);
        }
        ModalState::Confirm {
            title,
            message,
            focus_confirm,
            ..
        } => {
            render_confirm_modal(
                frame,
                full_area,
                title,
                message,
                *focus_confirm,
                lang,
                hit_map,
            );
        }
        ModalState::ImportProfile {
            name,
            source,
            focus,
            error,
        } => {
            render_import_modal(
                frame,
                full_area,
                name,
                source,
                *focus,
                error.as_deref(),
                lang,
                hit_map,
            );
        }
        ModalState::EditPort { value, error } => {
            render_edit_port_modal(frame, full_area, value, error.as_deref(), lang, hit_map);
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
    }
}

fn centered_rect(area: Rect, percent_x: u16, height: u16) -> Rect {
    let w = ((u32::from(area.width) * u32::from(percent_x)) / 100)
        .max(32)
        .min(u32::from(area.width)) as u16;
    let h = height.min(area.height.saturating_sub(2)).max(5);
    let x = area.x + area.width.saturating_sub(w) / 2;
    let y = area.y + area.height.saturating_sub(h) / 2;
    Rect::new(x, y, w, h)
}

fn render_command_palette(
    frame: &mut Frame<'_>,
    full_area: Rect,
    query: &str,
    selected: usize,
    lang: UiLanguage,
    hit_map: &mut HitMap,
) {
    let popup = centered_rect(full_area, 72, 19);
    frame.render_widget(Clear, popup);
    hit_map.register(popup, MouseTarget::ModalBody);

    let block = theme::modal_block(
        t(
            lang,
            "命令面板（Esc 关闭）",
            "Command Palette (Esc to close)",
        ),
        theme::BORDER_FOCUS,
    );
    let inner = block.inner(popup);
    frame.render_widget(block, popup);

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(2), Constraint::Min(1)])
        .split(inner);

    let prompt = Line::from(vec![
        Span::styled(" › ", theme::title_style()),
        Span::styled(query, theme::primary_text_style()),
        Span::styled("▎", Style::default().fg(theme::ACCENT)),
    ]);
    frame.render_widget(
        Paragraph::new(prompt).style(theme::modal_style()),
        chunks[0],
    );

    let list_area = chunks[1];
    hit_map.register(list_area, MouseTarget::ModalScrollable);

    let commands = AppState::filtered_commands(query);
    if commands.is_empty() {
        frame.render_widget(
            Paragraph::new(Span::styled(
                t(lang, "没有匹配的命令", "No matching commands"),
                theme::muted_style(),
            ))
            .style(theme::modal_style()),
            list_area,
        );
        return;
    }

    let height = usize::from(list_area.height);
    let selected = selected.min(commands.len() - 1);
    let start = if selected >= height {
        selected + 1 - height
    } else {
        0
    };

    for (row_idx, (abs_idx, spec)) in commands
        .into_iter()
        .enumerate()
        .skip(start)
        .take(height)
        .enumerate()
    {
        let row_rect = Rect::new(
            list_area.x,
            list_area.y + row_idx as u16,
            list_area.width,
            1,
        );
        let desc = i18n::command_description(spec.id, lang);
        let is_sel = abs_idx == selected;
        let bg = if is_sel {
            theme::BG_ACTIVE_TINT
        } else {
            theme::BG_MODAL
        };
        let line = Line::from(vec![
            Span::styled(
                if is_sel { "▌ " } else { "  " },
                Style::default().fg(theme::ACCENT).bg(bg),
            ),
            Span::styled(
                format!("{:<22} ", spec.name),
                Style::default()
                    .fg(if is_sel {
                        theme::ACCENT
                    } else {
                        theme::TEXT_PRIMARY
                    })
                    .bg(bg)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                theme::truncate_display(desc, usize::from(list_area.width.saturating_sub(26))),
                Style::default().fg(theme::TEXT_SECONDARY).bg(bg),
            ),
        ]);
        frame.render_widget(
            Paragraph::new(line).style(Style::default().bg(bg)),
            row_rect,
        );
        hit_map.register(row_rect, MouseTarget::CommandPaletteRow(abs_idx));
    }
}

fn render_help_modal(
    frame: &mut Frame<'_>,
    full_area: Rect,
    scroll: usize,
    lang: UiLanguage,
    hit_map: &mut HitMap,
) {
    let popup = centered_rect(full_area, 76, 23);
    frame.render_widget(Clear, popup);
    hit_map.register(popup, MouseTarget::ModalBody);

    let block = theme::modal_block(
        t(lang, "快捷键与鼠标交互说明", "Keybindings & Mouse Help"),
        theme::BORDER_FOCUS,
    );
    let inner = block.inner(popup);
    frame.render_widget(block, popup);

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Min(3), Constraint::Length(1)])
        .split(inner);
    hit_map.register(chunks[0], MouseTarget::ModalScrollable);

    let help_lines: Vec<Line<'static>> = match lang {
        UiLanguage::ZhCn => vec![
            Line::from(Span::styled("全局快捷键", theme::title_style())),
            Line::from("  1~6 / Tab / Shift+Tab   切换主页面"),
            Line::from("  Ctrl+P / :              打开悬浮命令面板（含 lang zh / lang en）"),
            Line::from("  ?                       开关本帮助浮层"),
            Line::from("  m                       循环切换出站模式（规则 / 全局 / 直连）"),
            Line::from("  r                       刷新当前页面与探针"),
            Line::from("  Esc                     关闭弹窗 / 退出搜索 / 清除过滤"),
            Line::from("  q / Ctrl+C              安全退出 cordtui（后台内核持续运行）"),
            Line::from(""),
            Line::from(Span::styled("页面专属快捷键", theme::title_style())),
            Line::from("  仪表盘:   T / Space 切 TUN · L 切局域网代理 · p 刷新探针"),
            Line::from(
                "  代理页:   [/] 切策略组 · ↑↓←→ 网格移动 · Enter 切换 · t/T 测速 · s 排序 · u 取消固定",
            ),
            Line::from("  配置页:   Enter 激活 · a 导入 · u 更新 · U 全部更新 · v 校验 · d 删除"),
            Line::from("  连接页:   x 断开单条 · X 断开全部 · s 排序 · Space 暂停 · / 过滤"),
            Line::from("  日志页:   Space 暂停 · f 切级别 · c 清空 · / 搜索"),
            Line::from("  工具页:   h/l 切子页 · Enter/Space 开关 · f 清缓存 · g 更新 Geo"),
            Line::from(""),
            Line::from(Span::styled(
                "鼠标交互（FlClash 桌面手感）",
                theme::title_style(),
            )),
            Line::from("  点击侧边栏导航、Dashboard 胶囊开关与策略组卡片直达对应页"),
            Line::from("  代理页单击任意节点卡片立即选中并切换；滚轮滚动所在面板"),
        ],
        UiLanguage::EnUs => vec![
            Line::from(Span::styled("Global", theme::title_style())),
            Line::from("  1~6 / Tab / Shift+Tab   Switch main pages"),
            Line::from("  Ctrl+P / :              Open command palette (incl. lang zh / lang en)"),
            Line::from("  ?                       Toggle this help overlay"),
            Line::from("  m                       Cycle outbound mode (Rule / Global / Direct)"),
            Line::from("  r                       Refresh current view & probes"),
            Line::from("  Esc                     Close modal / exit search / clear notice"),
            Line::from("  q / Ctrl+C              Quit cordtui (core stays running)"),
            Line::from(""),
            Line::from(Span::styled("Page Shortcuts", theme::title_style())),
            Line::from("  Dashboard:   T / Space TUN · L Allow LAN · p Refresh probes"),
            Line::from(
                "  Proxies:     [/] Group · Arrows Move · Enter Select · t/T Delay · s Sort · u Unfix",
            ),
            Line::from(
                "  Profiles:    Enter Activate · a Import · u Update · U All · v Validate · d Delete",
            ),
            Line::from("  Connections: x Close · X Close All · s Sort · Space Pause · / Filter"),
            Line::from("  Logs:        Space Pause · f Min Level · c Clear · / Filter"),
            Line::from(
                "  Tools:       h/l Section · Enter/Space Toggle · f Flush Cache · g Update Geo",
            ),
            Line::from(""),
            Line::from(Span::styled("Mouse", theme::title_style())),
            Line::from("  Click sidebar items, Dashboard pills/toggles, and proxy group shortcuts"),
            Line::from(
                "  Single-click any proxy node card to switch immediately; wheel scrolls hovered view",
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

    let close_label = format!(" {} (Esc) ", t(lang, "关闭", "Close"));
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
    full_area: Rect,
    title: &str,
    message: &str,
    focus_confirm: bool,
    lang: UiLanguage,
    hit_map: &mut HitMap,
) {
    let popup = centered_rect(full_area, 56, 8);
    frame.render_widget(Clear, popup);
    hit_map.register(popup, MouseTarget::ModalBody);

    let block = theme::modal_block(title, theme::WARNING);
    let inner = block.inner(popup);
    frame.render_widget(block, popup);

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Min(2), Constraint::Length(1)])
        .split(inner);

    frame.render_widget(
        Paragraph::new(format!(" {message}"))
            .style(theme::modal_style())
            .wrap(Wrap { trim: false }),
        chunks[0],
    );

    render_cancel_confirm_buttons(
        frame,
        chunks[1],
        &format!(" {} (n) ", t(lang, "取消", "Cancel")),
        &format!(" {} (y) ", t(lang, "确认", "Confirm")),
        focus_confirm,
        hit_map,
    );
}

#[allow(clippy::too_many_arguments)]
fn render_import_modal(
    frame: &mut Frame<'_>,
    full_area: Rect,
    name: &str,
    source: &str,
    focus: ImportField,
    error: Option<&str>,
    lang: UiLanguage,
    hit_map: &mut HitMap,
) {
    let popup = centered_rect(full_area, 68, 12);
    frame.render_widget(Clear, popup);
    hit_map.register(popup, MouseTarget::ModalBody);

    let block = theme::modal_block(
        t(
            lang,
            "导入订阅（远程 URL 或本地 YAML 路径）",
            "Import Profile (URL or Local YAML Path)",
        ),
        theme::BORDER_FOCUS,
    );
    let inner = block.inner(popup);
    frame.render_widget(block, popup);

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(3),
            Constraint::Length(3),
            Constraint::Min(1),
            Constraint::Length(1),
        ])
        .split(inner);

    let name_block = Block::default()
        .title(t(
            lang,
            " 名称（Tab 切换字段） ",
            " Name (Tab to switch field) ",
        ))
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(if focus == ImportField::Name {
            theme::focused_border_style()
        } else {
            theme::unfocused_border_style()
        })
        .style(theme::inner_card_style());
    let name_text = if focus == ImportField::Name {
        format!("{name}▎")
    } else {
        name.to_owned()
    };
    frame.render_widget(Paragraph::new(name_text).block(name_block), chunks[0]);
    hit_map.register(chunks[0], MouseTarget::ImportNameInput);

    let source_block = Block::default()
        .title(t(
            lang,
            " 订阅链接 (https://...) 或本地文件路径 ",
            " Subscription URL (https://...) or Local File Path ",
        ))
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(if focus == ImportField::Source {
            theme::focused_border_style()
        } else {
            theme::unfocused_border_style()
        })
        .style(theme::inner_card_style());
    let source_text = if focus == ImportField::Source {
        format!("{source}▎")
    } else {
        source.to_owned()
    };
    frame.render_widget(Paragraph::new(source_text).block(source_block), chunks[1]);
    hit_map.register(chunks[1], MouseTarget::ImportSourceInput);

    if let Some(err) = error {
        frame.render_widget(
            Paragraph::new(Span::styled(format!(" {err}"), theme::status_error_style()))
                .style(theme::modal_style()),
            chunks[2],
        );
    }

    render_cancel_confirm_buttons(
        frame,
        chunks[3],
        &format!(" {} (Esc) ", t(lang, "取消", "Cancel")),
        &format!(" {} (Enter) ", t(lang, "导入", "Import")),
        true,
        hit_map,
    );
}

fn render_edit_port_modal(
    frame: &mut Frame<'_>,
    full_area: Rect,
    value: &str,
    error: Option<&str>,
    lang: UiLanguage,
    hit_map: &mut HitMap,
) {
    let popup = centered_rect(full_area, 50, 9);
    frame.render_widget(Clear, popup);
    hit_map.register(popup, MouseTarget::ModalBody);

    let block = theme::modal_block(
        t(lang, "编辑混合端口 (mixed-port)", "Edit mixed-port"),
        theme::BORDER_FOCUS,
    );
    let inner = block.inner(popup);
    frame.render_widget(block, popup);

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(3),
            Constraint::Min(1),
            Constraint::Length(1),
        ])
        .split(inner);

    let input_block = Block::default()
        .title(t(lang, " 端口号 (0..65535) ", " Port (0..65535) "))
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(theme::focused_border_style())
        .style(theme::inner_card_style());
    frame.render_widget(
        Paragraph::new(format!("{value}▎")).block(input_block),
        chunks[0],
    );

    if let Some(err) = error {
        frame.render_widget(
            Paragraph::new(Span::styled(format!(" {err}"), theme::status_error_style()))
                .style(theme::modal_style()),
            chunks[1],
        );
    }

    render_cancel_confirm_buttons(
        frame,
        chunks[2],
        &format!(" {} (Esc) ", t(lang, "取消", "Cancel")),
        &format!(" {} (Enter) ", t(lang, "保存", "Save")),
        true,
        hit_map,
    );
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
    let popup = centered_rect(full_area, 76, 18);
    frame.render_widget(Clear, popup);
    hit_map.register(popup, MouseTarget::ModalBody);

    let title = match (reloaded, lang) {
        (true, UiLanguage::ZhCn) => {
            format!("已激活 '{}'（{} 条告警）", profile_name, warnings.len())
        }
        (false, UiLanguage::ZhCn) => {
            format!("配置 '{}' 校验告警（{}）", profile_name, warnings.len())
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
    let block = theme::modal_block(title, theme::WARNING);
    let inner = block.inner(popup);
    frame.render_widget(block, popup);

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Min(3), Constraint::Length(1)])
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
                    .fg(theme::WARNING)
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

    let close_label = format!(" {} (Esc/Enter) ", t(lang, "关闭", "Close"));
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
            theme::pill_badge_style(theme::TEXT_ON_ACCENT, theme::WARNING),
        )),
        btn_rect,
    );
    hit_map.register(btn_rect, MouseTarget::ModalCancel);
}

fn render_cancel_confirm_buttons(
    frame: &mut Frame<'_>,
    area: Rect,
    cancel_label: &str,
    confirm_label: &str,
    focus_confirm: bool,
    hit_map: &mut HitMap,
) {
    let confirm_w = (theme::display_width(confirm_label) as u16).min(area.width);
    let cancel_w = (theme::display_width(cancel_label) as u16).min(area.width);
    let right_edge = area.x.saturating_add(area.width);

    if right_edge >= area.x + confirm_w {
        let confirm_x = right_edge - confirm_w;
        let confirm_rect = Rect::new(confirm_x, area.y, confirm_w, 1);
        let style = if focus_confirm {
            theme::pill_accent_style()
        } else {
            theme::pill_subtle_style()
        };
        frame.render_widget(
            Paragraph::new(Span::styled(confirm_label, style)),
            confirm_rect,
        );
        hit_map.register(confirm_rect, MouseTarget::ModalConfirm);

        if confirm_x > area.x + cancel_w {
            let cancel_rect = Rect::new(confirm_x - cancel_w - 1, area.y, cancel_w, 1);
            let style = if !focus_confirm {
                theme::pill_badge_style(theme::TEXT_ON_ACCENT, theme::WARNING)
            } else {
                theme::pill_subtle_style()
            };
            frame.render_widget(
                Paragraph::new(Span::styled(cancel_label, style)),
                cancel_rect,
            );
            hit_map.register(cancel_rect, MouseTarget::ModalCancel);
        }
    }
}
