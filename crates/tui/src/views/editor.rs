//! 三类 YAML 复用光标、视口、错误与保存状态。
use cordtui_domain::UiLanguage;
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::Modifier;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Paragraph, Wrap};

use super::modals::{centered_rect, render_cancel_confirm_buttons, render_modal_shell};
use super::{row, section};
use crate::editor::{Editor, Source, byte_at};
use crate::hit_map::{HitMap, MouseTarget};
use crate::i18n::t;
use crate::theme;

pub(super) fn loading(frame: &mut Frame<'_>, area: Rect, lang: UiLanguage, hits: &mut HitMap) {
    let popup = centered_rect(area, 50, 6);
    let body = render_modal_shell(
        frame,
        popup,
        t(lang, "读取配置…", "Loading profile…"),
        theme::colors().accent,
        hits,
    );
    let line = row(body, body.height.saturating_sub(1));
    let label = t(lang, "[ Esc 取消 ]", "[ Esc Cancel ]");
    let width = theme::display_width(label) as u16;
    let rect = section(line, line.width.saturating_sub(width), width);
    frame.render_widget(
        Paragraph::new(label).style(theme::pill_subtle_style()),
        rect,
    );
    hits.register(rect, MouseTarget::ModalCancel);
}

pub(super) fn render(
    frame: &mut Frame<'_>,
    area: Rect,
    editor: &mut Editor,
    saving: bool,
    lang: UiLanguage,
    hits: &mut HitMap,
) {
    let (title, hint) = match editor.source {
        Source::Providers => (
            t(lang, "导入资源集合", "Import providers"),
            "proxy-providers / rule-providers",
        ),
        Source::Extension(_) => (
            t(lang, "配置扩展", "Profile extension"),
            t(lang, "激活配置后生效", "Activate profile to apply"),
        ),
        Source::Overrides => (
            "overrides.yaml",
            t(
                lang,
                "保存时移除外部控制器字段",
                "Controller keys removed on save",
            ),
        ),
    };
    let lines = editor.text().matches('\n').count() + 1;
    let height = match lines {
        1..=6 => 14,
        7..=10 => 18,
        11..=13 => 21,
        _ => area.height.saturating_sub(4).clamp(21, 36),
    };
    let mut popup = centered_rect(area, 100, height);
    popup.width = area.width.saturating_sub(4).min(104);
    popup.x = area.x + (area.width - popup.width) / 2;
    let title = format!(
        "{}  {}  {}",
        title,
        if editor.dirty() { "*" } else { "·" },
        hint
    );
    let inner = render_modal_shell(frame, popup, &title, theme::colors().accent, hits);
    if inner.height < 6 || inner.width < 26 {
        return;
    }
    let keys = if inner.width >= 63 {
        t(
            lang,
            "方向键移动   Home / End 行首尾   Enter 换行   Ctrl+U 清空",
            "Arrows move   Home / End line   Enter newline   Ctrl+U clear",
        )
    } else {
        t(
            lang,
            "方向键移动   Enter 换行   Ctrl+U 清空",
            "Arrows move   Enter newline   Ctrl+U clear",
        )
    };
    frame.render_widget(
        Paragraph::new(keys).style(theme::muted_style()),
        row(inner, 0),
    );
    let err_height = if editor.error.is_some() { 2 } else { 0 };
    let body = Rect::new(
        inner.x,
        inner.y + 2,
        inner.width,
        inner.height.saturating_sub(4 + err_height),
    );
    editor.reveal(usize::from(body.height));
    frame.render_widget(Block::default().style(theme::inner_card_style()), body);
    if !saving {
        hits.register(body, MouseTarget::ModalScrollable);
    }
    let (active, col) = editor.position();
    let gutter = (lines.to_string().len() as u16).max(3) + 2;
    for (n, line) in editor
        .text()
        .split('\n')
        .enumerate()
        .skip(editor.top)
        .take(body.height.into())
    {
        let y = (n - editor.top) as u16;
        let rect = row(body, y);
        let field = section(rect, gutter, rect.width.saturating_sub(gutter));
        let selected = active == n;
        let style = if selected {
            theme::active_tint_style()
        } else {
            theme::inner_card_style()
        };
        let scroll = if selected {
            (col + 3).saturating_sub(usize::from(field.width))
        } else {
            0
        };
        let (byte, offset) = byte_at(line, scroll);
        let number = format!(
            "{}{:>pad$} ",
            if offset > 0 {
                "‹"
            } else if selected {
                "›"
            } else {
                " "
            },
            n + 1,
            pad = usize::from(gutter - 2)
        );
        let number_style = if selected {
            theme::title_style()
        } else {
            theme::muted_style()
        };
        let spans = vec![Span::styled(number, number_style), Span::raw(&line[byte..])];
        frame.render_widget(Paragraph::new(Line::from(spans)).style(style), rect);
        if !saving {
            hits.register(
                rect,
                MouseTarget::YamlLine {
                    line: n,
                    x: field.x,
                    offset,
                },
            );
            if selected && hits.form_focus == crate::action::FormFocus::Field {
                let x = field.x.saturating_add((col - offset) as u16);
                if x < field.right() {
                    frame.buffer_mut()[(x, field.y)]
                        .set_style(theme::pill_accent_style().add_modifier(Modifier::UNDERLINED));
                }
            }
        }
    }
    if let Some(err) = &editor.error {
        frame.render_widget(
            Paragraph::new(err.as_str())
                .style(theme::status_error_style())
                .wrap(Wrap { trim: false }),
            Rect::new(inner.x, body.bottom(), inner.width, err_height),
        );
    }
    let footer = row(inner, inner.height - 1);
    if saving {
        frame.render_widget(
            Paragraph::new(t(lang, "正在校验并保存…", "Validating and saving…"))
                .style(theme::title_style()),
            footer,
        );
        return;
    }
    let cancel = t(lang, "[ Esc 取消 ]", "[ Esc Cancel ]");
    let save = t(lang, "[ Ctrl+S 校验保存 ]", "[ Ctrl+S Save ]");
    let available = footer
        .width
        .saturating_sub((theme::display_width(cancel) + theme::display_width(save) + 2) as u16);
    let position = format!("{}:{}  / {}", active + 1, col + 1, lines);
    frame.render_widget(
        Paragraph::new(position).style(theme::muted_style()),
        section(footer, 0, available),
    );
    render_cancel_confirm_buttons(frame, footer, cancel, save, hits.form_focus, hits);
}
