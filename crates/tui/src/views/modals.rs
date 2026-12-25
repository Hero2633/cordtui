//! 弹窗覆盖层渲染（命令面板、帮助浮层、二次确认、导入配置、端口编辑、校验告警明细）。
//! 先注册全屏 `ModalBackdrop`，确保倒序命中检测优先拦截所有底层点击与滚轮。

use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Clear, Paragraph, Wrap};

use crate::action::{ImportField, ModalState};
use crate::hit_map::{HitMap, MouseTarget};
use crate::state::AppState;
use crate::theme;

pub fn render(frame: &mut Frame<'_>, full_area: Rect, state: &AppState, hit_map: &mut HitMap) {
    // 顶层遮罩先注册，弹窗正文与按钮后注册覆盖在遮罩之上。
    hit_map.register(full_area, MouseTarget::ModalBackdrop);

    let Some(modal) = &state.modal else {
        return;
    };

    match modal {
        ModalState::CommandPalette { query, selected } => {
            render_command_palette(frame, full_area, query, *selected, hit_map);
        }
        ModalState::Help { scroll } => {
            render_help_modal(frame, full_area, *scroll, hit_map);
        }
        ModalState::Confirm {
            title,
            message,
            focus_confirm,
            ..
        } => {
            render_confirm_modal(frame, full_area, title, message, *focus_confirm, hit_map);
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
                hit_map,
            );
        }
        ModalState::EditPort { value, error } => {
            render_edit_port_modal(frame, full_area, value, error.as_deref(), hit_map);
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
                hit_map,
            );
        }
    }
}

fn centered_rect(area: Rect, percent_x: u16, height: u16) -> Rect {
    let w = ((u32::from(area.width) * u32::from(percent_x)) / 100)
        .max(30)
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
    hit_map: &mut HitMap,
) {
    let popup = centered_rect(full_area, 72, 18);
    frame.render_widget(Clear, popup);
    hit_map.register(popup, MouseTarget::ModalBody);

    let block = Block::default()
        .title(" Command Palette (Esc to close) ")
        .borders(Borders::ALL)
        .border_style(theme::focused_border_style());
    let inner = block.inner(popup);
    frame.render_widget(block, popup);

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(2), Constraint::Min(1)])
        .split(inner);

    let prompt = Line::from(vec![
        Span::styled(" > ", theme::title_style()),
        Span::raw(query),
        Span::styled("_", Style::default().fg(theme::ACCENT)),
    ]);
    frame.render_widget(Paragraph::new(prompt), chunks[0]);

    let list_area = chunks[1];
    hit_map.register(list_area, MouseTarget::ModalScrollable);

    let commands = AppState::filtered_commands(query);
    if commands.is_empty() {
        frame.render_widget(
            Paragraph::new(Span::styled(" No matching commands", theme::muted_style())),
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
        let text = format!(" {:<24} {}", spec.name, spec.description);
        let style = if abs_idx == selected {
            theme::selected_row_style(true)
        } else {
            Style::default()
        };
        frame.render_widget(Paragraph::new(Span::styled(text, style)), row_rect);
        hit_map.register(row_rect, MouseTarget::CommandPaletteRow(abs_idx));
    }
}

fn render_help_modal(frame: &mut Frame<'_>, full_area: Rect, scroll: usize, hit_map: &mut HitMap) {
    let popup = centered_rect(full_area, 76, 22);
    frame.render_widget(Clear, popup);
    hit_map.register(popup, MouseTarget::ModalBody);

    let block = Block::default()
        .title(" Keybindings & Mouse Help ")
        .borders(Borders::ALL)
        .border_style(theme::focused_border_style());
    let inner = block.inner(popup);
    frame.render_widget(block, popup);

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Min(3), Constraint::Length(1)])
        .split(inner);
    hit_map.register(chunks[0], MouseTarget::ModalScrollable);

    let help_lines: Vec<Line<'static>> = vec![
        Line::from(Span::styled("Global", theme::title_style())),
        Line::from("  1~6 / Tab / Shift+Tab  Switch pages"),
        Line::from("  Ctrl+P / :             Open command palette"),
        Line::from("  ?                      Toggle this help overlay"),
        Line::from("  m                      Cycle mode (Rule / Global / Direct)"),
        Line::from("  r                      Refresh current view"),
        Line::from("  Esc                    Close modal / exit search / clear notice"),
        Line::from("  q / Ctrl+C             Quit cordtui (core stays running)"),
        Line::from(""),
        Line::from(Span::styled("Navigation & Pages", theme::title_style())),
        Line::from("  j/k, ↑/↓, PgUp/PgDn    Move cursor / scroll"),
        Line::from("  h/l, ←/→               Switch pane or settings section"),
        Line::from("  /                      Live filter current page"),
        Line::from("  Overview: T / Space    Toggle TUN"),
        Line::from("  Proxies:  Enter / t / T / u / s   Select / Test / Group Test / Unfix / Sort"),
        Line::from(
            "  Profiles: Enter / a / u / U / v / d  Activate / Import / Update / Validate / Delete",
        ),
        Line::from("  Conns:    x / X / s / Space       Close / Close All / Sort / Pause"),
        Line::from("  Logs:     Space / f / c           Pause / Min Level / Clear"),
        Line::from("  Settings: Enter/Space / f / g     Toggle/Edit / Flush Cache / Update Geo"),
        Line::from(""),
        Line::from(Span::styled("Mouse", theme::title_style())),
        Line::from("  Click tabs, Mode/TUN badges, list rows, or modal buttons"),
        Line::from("  Double-click proxy/profile row to activate; wheel scrolls hovered pane"),
    ];

    let max_scroll = help_lines
        .len()
        .saturating_sub(usize::from(chunks[0].height));
    let scroll_y = scroll.min(max_scroll) as u16;
    frame.render_widget(
        Paragraph::new(help_lines)
            .scroll((scroll_y, 0))
            .wrap(Wrap { trim: false }),
        chunks[0],
    );

    let close_label = " [Close (Esc)] ";
    let btn_w = (close_label.chars().count() as u16).min(chunks[1].width);
    let btn_rect = Rect::new(
        chunks[1].x + chunks[1].width.saturating_sub(btn_w),
        chunks[1].y,
        btn_w,
        1,
    );
    frame.render_widget(
        Paragraph::new(Span::styled(close_label, theme::badge_style(theme::ACCENT))),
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
    hit_map: &mut HitMap,
) {
    let popup = centered_rect(full_area, 56, 8);
    frame.render_widget(Clear, popup);
    hit_map.register(popup, MouseTarget::ModalBody);

    let block = Block::default()
        .title(format!(" {title} "))
        .borders(Borders::ALL)
        .border_style(Style::default().fg(theme::WARNING));
    let inner = block.inner(popup);
    frame.render_widget(block, popup);

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Min(2), Constraint::Length(1)])
        .split(inner);

    frame.render_widget(
        Paragraph::new(format!(" {message}")).wrap(Wrap { trim: false }),
        chunks[0],
    );

    render_cancel_confirm_buttons(
        frame,
        chunks[1],
        " [Cancel (n)] ",
        " [Confirm (y)] ",
        focus_confirm,
        hit_map,
    );
}

fn render_import_modal(
    frame: &mut Frame<'_>,
    full_area: Rect,
    name: &str,
    source: &str,
    focus: ImportField,
    error: Option<&str>,
    hit_map: &mut HitMap,
) {
    let popup = centered_rect(full_area, 68, 12);
    frame.render_widget(Clear, popup);
    hit_map.register(popup, MouseTarget::ModalBody);

    let block = Block::default()
        .title(" Import Profile (URL or Local YAML Path) ")
        .borders(Borders::ALL)
        .border_style(theme::focused_border_style());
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
        .title(" Name (Tab to switch field) ")
        .borders(Borders::ALL)
        .border_style(if focus == ImportField::Name {
            theme::focused_border_style()
        } else {
            theme::unfocused_border_style()
        });
    let name_text = if focus == ImportField::Name {
        format!("{name}_")
    } else {
        name.to_owned()
    };
    frame.render_widget(Paragraph::new(name_text).block(name_block), chunks[0]);
    hit_map.register(chunks[0], MouseTarget::ImportNameInput);

    let source_block = Block::default()
        .title(" Subscription URL (https://...) or Local File Path ")
        .borders(Borders::ALL)
        .border_style(if focus == ImportField::Source {
            theme::focused_border_style()
        } else {
            theme::unfocused_border_style()
        });
    let source_text = if focus == ImportField::Source {
        format!("{source}_")
    } else {
        source.to_owned()
    };
    frame.render_widget(Paragraph::new(source_text).block(source_block), chunks[1]);
    hit_map.register(chunks[1], MouseTarget::ImportSourceInput);

    if let Some(err) = error {
        frame.render_widget(
            Paragraph::new(Span::styled(format!(" {err}"), theme::status_error_style())),
            chunks[2],
        );
    }

    render_cancel_confirm_buttons(
        frame,
        chunks[3],
        " [Cancel (Esc)] ",
        " [Import (Enter)] ",
        true,
        hit_map,
    );
}

fn render_edit_port_modal(
    frame: &mut Frame<'_>,
    full_area: Rect,
    value: &str,
    error: Option<&str>,
    hit_map: &mut HitMap,
) {
    let popup = centered_rect(full_area, 50, 9);
    frame.render_widget(Clear, popup);
    hit_map.register(popup, MouseTarget::ModalBody);

    let block = Block::default()
        .title(" Edit mixed-port ")
        .borders(Borders::ALL)
        .border_style(theme::focused_border_style());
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
        .title(" Port (0..65535) ")
        .borders(Borders::ALL)
        .border_style(theme::focused_border_style());
    frame.render_widget(
        Paragraph::new(format!("{value}_")).block(input_block),
        chunks[0],
    );

    if let Some(err) = error {
        frame.render_widget(
            Paragraph::new(Span::styled(format!(" {err}"), theme::status_error_style())),
            chunks[1],
        );
    }

    render_cancel_confirm_buttons(
        frame,
        chunks[2],
        " [Cancel (Esc)] ",
        " [Save (Enter)] ",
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
    hit_map: &mut HitMap,
) {
    let popup = centered_rect(full_area, 76, 18);
    frame.render_widget(Clear, popup);
    hit_map.register(popup, MouseTarget::ModalBody);

    let title = if reloaded {
        format!(
            " Activated '{}' with {} Warning(s) ",
            profile_name,
            warnings.len()
        )
    } else {
        format!(
            " Validation Warnings for '{}' ({}) ",
            profile_name,
            warnings.len()
        )
    };
    let block = Block::default()
        .title(title)
        .borders(Borders::ALL)
        .border_style(Style::default().fg(theme::WARNING));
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
            " [!] Reloaded via temporary payload: changes will revert after SIGHUP or service restart.",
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
            Span::raw(warning.message.clone()),
        ]));
    }

    let max_scroll = lines.len().saturating_sub(usize::from(chunks[0].height));
    let scroll_y = scroll.min(max_scroll) as u16;
    frame.render_widget(
        Paragraph::new(lines)
            .scroll((scroll_y, 0))
            .wrap(Wrap { trim: false }),
        chunks[0],
    );

    let close_label = " [Close (Esc/Enter)] ";
    let btn_w = (close_label.chars().count() as u16).min(chunks[1].width);
    let btn_rect = Rect::new(
        chunks[1].x + chunks[1].width.saturating_sub(btn_w),
        chunks[1].y,
        btn_w,
        1,
    );
    frame.render_widget(
        Paragraph::new(Span::styled(
            close_label,
            theme::badge_style(theme::WARNING),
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
    let confirm_w = (confirm_label.chars().count() as u16).min(area.width);
    let cancel_w = (cancel_label.chars().count() as u16).min(area.width);
    let right_edge = area.x.saturating_add(area.width);

    if right_edge >= area.x + confirm_w {
        let confirm_x = right_edge - confirm_w;
        let confirm_rect = Rect::new(confirm_x, area.y, confirm_w, 1);
        let style = if focus_confirm {
            theme::badge_style(theme::ACCENT)
        } else {
            theme::badge_style(Color::DarkGray)
        };
        frame.render_widget(
            Paragraph::new(Span::styled(confirm_label, style)),
            confirm_rect,
        );
        hit_map.register(confirm_rect, MouseTarget::ModalConfirm);

        if confirm_x > area.x + cancel_w {
            let cancel_rect = Rect::new(confirm_x - cancel_w - 1, area.y, cancel_w, 1);
            let style = if !focus_confirm {
                theme::badge_style(theme::WARNING)
            } else {
                theme::badge_style(Color::DarkGray)
            };
            frame.render_widget(
                Paragraph::new(Span::styled(cancel_label, style)),
                cancel_rect,
            );
            hit_map.register(cancel_rect, MouseTarget::ModalCancel);
        }
    }
}
