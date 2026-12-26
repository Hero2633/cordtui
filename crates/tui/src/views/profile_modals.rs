//! 配置单条编辑、只读合并 YAML 预览、导出单条 YAML 三组弹窗渲染模块。

use cordtui_domain::{ProfilePreview, UiLanguage};
use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::Modifier;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Paragraph, Wrap};

use crate::action::EditProfileField;
use crate::hit_map::{HitMap, MouseTarget};
use crate::i18n::t;
use crate::theme;
use crate::views::modals::{
    centered_rect, render_cancel_confirm_buttons, render_input_box, render_modal_shell,
};

/// 渲染单条配置编辑弹窗（改名、改 URL、按订阅自动更新与分钟级间隔、可选脱敏 Age 私钥）。
#[allow(clippy::too_many_arguments)]
pub fn render_edit_profile_modal(
    frame: &mut Frame<'_>,
    full_area: Rect,
    name: &str,
    source_url: &str,
    is_remote: bool,
    auto_update: Option<bool>,
    interval_minutes: &str,
    age_key_input: &str,
    has_existing_age_key: bool,
    clear_age_key: bool,
    focus: EditProfileField,
    error: Option<&str>,
    lang: UiLanguage,
    hit_map: &mut HitMap,
) {
    let popup = centered_rect(full_area, 74, 22);
    let inner = render_modal_shell(
        frame,
        popup,
        t(lang, "编辑配置元数据", "Edit Profile Metadata"),
        theme::colors().accent,
        hit_map,
    );
    if inner.height < 10 || inner.width < 16 {
        return;
    }

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(1), // name label
            Constraint::Length(1), // name input
            Constraint::Length(1), // url label
            Constraint::Length(1), // url input
            Constraint::Length(1), // auto-update label
            Constraint::Length(1), // auto-update toggle
            Constraint::Length(1), // interval label
            Constraint::Length(1), // interval input
            Constraint::Length(1), // age label
            Constraint::Length(1), // age input + clear button
            Constraint::Min(1),    // hint / error
            Constraint::Length(1), // buttons
        ])
        .split(inner);

    frame.render_widget(
        Paragraph::new(Span::styled(
            t(
                lang,
                "配置名称（Tab / 方向键切换字段）",
                "Profile Name (Tab / Arrows to switch field)",
            ),
            theme::secondary_text_style(),
        ))
        .style(theme::modal_style()),
        chunks[0],
    );
    render_input_box(
        frame,
        chunks[1],
        name,
        focus == EditProfileField::Name,
        MouseTarget::EditProfileInput(EditProfileField::Name),
        hit_map,
    );

    let url_label = if is_remote {
        t(
            lang,
            "订阅 URL (http:// 或 https://)",
            "Subscription URL (http:// or https://)",
        )
    } else {
        t(
            lang,
            "订阅 URL（本地配置可选填，填写后将转为远程订阅）",
            "Subscription URL (optional for local profile)",
        )
    };
    frame.render_widget(
        Paragraph::new(Span::styled(url_label, theme::secondary_text_style()))
            .style(theme::modal_style()),
        chunks[2],
    );
    render_input_box(
        frame,
        chunks[3],
        source_url,
        focus == EditProfileField::SourceUrl,
        MouseTarget::EditProfileInput(EditProfileField::SourceUrl),
        hit_map,
    );

    frame.render_widget(
        Paragraph::new(Span::styled(
            t(
                lang,
                "按订阅自动更新（Space 或点击切换）",
                "Per-Profile Auto-Update (Space or click)",
            ),
            theme::secondary_text_style(),
        ))
        .style(theme::modal_style()),
        chunks[4],
    );
    let auto_text = match (auto_update, lang) {
        (None, UiLanguage::ZhCn) => "跟随全局设置",
        (Some(true), UiLanguage::ZhCn) => "显式启用",
        (Some(false), UiLanguage::ZhCn) => "显式禁用",
        (None, UiLanguage::EnUs) => "Follow Global",
        (Some(true), UiLanguage::EnUs) => "Enabled",
        (Some(false), UiLanguage::EnUs) => "Disabled",
    };
    let auto_style = if focus == EditProfileField::AutoUpdate {
        theme::active_tint_style()
    } else {
        theme::inner_card_style()
    };
    let auto_rect = chunks[5];
    frame.render_widget(
        Paragraph::new(Span::styled(
            format!(" [ {auto_text} ]"),
            auto_style.add_modifier(Modifier::BOLD),
        ))
        .style(auto_style),
        auto_rect,
    );
    hit_map.register(
        auto_rect,
        MouseTarget::EditProfileInput(EditProfileField::AutoUpdate),
    );

    frame.render_widget(
        Paragraph::new(Span::styled(
            t(
                lang,
                "更新间隔（分钟，1..43200，留空跟随全局）",
                "Interval (minutes, 1..43200, blank = follow global)",
            ),
            theme::secondary_text_style(),
        ))
        .style(theme::modal_style()),
        chunks[6],
    );
    render_input_box(
        frame,
        chunks[7],
        interval_minutes,
        focus == EditProfileField::IntervalMinutes,
        MouseTarget::EditProfileInput(EditProfileField::IntervalMinutes),
        hit_map,
    );

    let age_label = match (has_existing_age_key, clear_age_key, lang) {
        (_, true, UiLanguage::ZhCn) => "Age 私钥（保存时将清除已有私钥）",
        (_, true, UiLanguage::EnUs) => "Age Key (will clear saved key on save)",
        (true, false, UiLanguage::ZhCn) => "Age 私钥（已保存，留空保持不变）",
        (true, false, UiLanguage::EnUs) => "Age Key (saved; leave blank to keep)",
        (false, false, UiLanguage::ZhCn) => "Age 私钥（可选，脱敏输入，暂未接入内核解密）",
        (false, false, UiLanguage::EnUs) => "Age Key (optional, masked; kernel decrypt not wired)",
    };
    frame.render_widget(
        Paragraph::new(Span::styled(age_label, theme::secondary_text_style()))
            .style(theme::modal_style()),
        chunks[8],
    );
    let masked_age = if age_key_input.is_empty() {
        String::new()
    } else {
        "*".repeat(age_key_input.chars().count().min(48))
    };
    let clear_lbl = format!("[ {} ]", t(lang, "清除私钥", "Clear Key"));
    let clear_w = if has_existing_age_key || clear_age_key {
        (theme::display_width(&clear_lbl) as u16).min(chunks[9].width / 2)
    } else {
        0
    };
    let key_w = chunks[9]
        .width
        .saturating_sub(if clear_w > 0 { clear_w + 1 } else { 0 });
    render_input_box(
        frame,
        Rect::new(chunks[9].x, chunks[9].y, key_w, 1),
        &masked_age,
        focus == EditProfileField::AgeKey,
        MouseTarget::EditProfileInput(EditProfileField::AgeKey),
        hit_map,
    );
    if clear_w > 0 {
        let clear_rect = Rect::new(chunks[9].x + key_w + 1, chunks[9].y, clear_w, 1);
        let st = if clear_age_key {
            theme::pill_badge_style(theme::colors().text_on_accent, theme::colors().warning)
        } else {
            theme::pill_subtle_style()
        };
        frame.render_widget(Paragraph::new(Span::styled(clear_lbl, st)), clear_rect);
        hit_map.register(clear_rect, MouseTarget::EditProfileClearAgeKey);
    }

    if let Some(err) = error {
        frame.render_widget(
            Paragraph::new(Span::styled(format!(" {err}"), theme::status_error_style()))
                .style(theme::modal_style())
                .wrap(Wrap { trim: false }),
            chunks[10],
        );
    } else {
        frame.render_widget(
            Paragraph::new(Span::styled(
                t(
                    lang,
                    " 说明：Age 私钥仅安全保存在本地配置中，不入日志、不回显明文；内核 config.decrypt 尚未接入。",
                    " Note: Age key is stored privately without logging or echo; kernel config.decrypt is not yet wired.",
                ),
                theme::muted_style(),
            ))
            .style(theme::modal_style())
            .wrap(Wrap { trim: false }),
            chunks[10],
        );
    }

    render_cancel_confirm_buttons(
        frame,
        chunks[11],
        &format!("[ {} (Esc) ]", t(lang, "取消", "Cancel")),
        &format!("[ {} (Enter) ]", t(lang, "保存", "Save")),
        true,
        hit_map,
    );
}

/// 渲染合并后（已剥离外部控制器）的只读 YAML 预览弹窗。
pub fn render_profile_preview_modal(
    frame: &mut Frame<'_>,
    full_area: Rect,
    preview: &ProfilePreview,
    scroll: usize,
    lang: UiLanguage,
    hit_map: &mut HitMap,
) {
    let popup = centered_rect(full_area, 86, full_area.height.saturating_sub(4).max(12));
    let title = match lang {
        UiLanguage::ZhCn => format!(
            "YAML 预览: {} ({} 行 / {})",
            preview.name,
            preview.line_count,
            theme::format_bytes_compact(preview.byte_len as u64)
        ),
        UiLanguage::EnUs => format!(
            "YAML Preview: {} ({} lines / {})",
            preview.name,
            preview.line_count,
            theme::format_bytes_compact(preview.byte_len as u64)
        ),
    };
    let inner = render_modal_shell(frame, popup, &title, theme::colors().info, hit_map);
    if inner.height < 4 || inner.width < 12 {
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

    let sub = if preview.truncated {
        t(
            lang,
            "已合并 overrides.yaml 并剥离外部控制器字段（内容超出 256 KiB，仅显示前半部分）",
            "Merged with overrides.yaml and stripped external controllers (truncated at 256 KiB)",
        )
    } else {
        t(
            lang,
            "已合并 overrides.yaml 并剥离外部控制器字段（j/k 或滚轮滚动）",
            "Merged with overrides.yaml and stripped external controllers (j/k or wheel to scroll)",
        )
    };
    frame.render_widget(
        Paragraph::new(Span::styled(
            theme::truncate_display(sub, usize::from(chunks[0].width)),
            if preview.truncated {
                theme::status_warn_style()
            } else {
                theme::muted_style()
            },
        ))
        .style(theme::modal_style()),
        chunks[0],
    );

    let lines: Vec<Line<'static>> = preview
        .merged_yaml
        .lines()
        .enumerate()
        .map(|(i, text)| {
            Line::from(vec![
                Span::styled(format!("{:>4} ", i + 1), theme::muted_style()),
                Span::styled(text.to_owned(), theme::primary_text_style()),
            ])
        })
        .collect();
    let max_scroll = lines.len().saturating_sub(usize::from(chunks[1].height));
    let scroll_y = scroll.min(max_scroll) as u16;
    frame.render_widget(
        Paragraph::new(lines)
            .style(theme::modal_style())
            .scroll((scroll_y, 0)),
        chunks[1],
    );

    let close_label = format!("[ {} (Esc/Enter) ]", t(lang, "关闭", "Close"));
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

/// 渲染导出单条 YAML 配置文件弹窗。
pub fn render_export_profile_modal(
    frame: &mut Frame<'_>,
    full_area: Rect,
    name: &str,
    path: &str,
    error: Option<&str>,
    lang: UiLanguage,
    hit_map: &mut HitMap,
) {
    let popup = centered_rect(full_area, 68, 12);
    let title = match lang {
        UiLanguage::ZhCn => format!("导出配置 YAML: {name}"),
        UiLanguage::EnUs => format!("Export Profile YAML: {name}"),
    };
    let inner = render_modal_shell(frame, popup, &title, theme::colors().accent, hit_map);
    if inner.height < 5 || inner.width < 14 {
        return;
    }

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Min(1),
            Constraint::Length(1),
        ])
        .split(inner);

    frame.render_widget(
        Paragraph::new(Span::styled(
            t(
                lang,
                "输出路径（合并覆写并剥离外部控制器，权限 0600，拒绝符号链接与 ..）",
                "Output path (merged, controllers stripped, mode 0600, no symlink or ..)",
            ),
            theme::secondary_text_style(),
        ))
        .style(theme::modal_style()),
        chunks[0],
    );
    render_input_box(
        frame,
        chunks[1],
        path,
        true,
        MouseTarget::ModalBody,
        hit_map,
    );

    if let Some(err) = error {
        frame.render_widget(
            Paragraph::new(Span::styled(format!(" {err}"), theme::status_error_style()))
                .style(theme::modal_style())
                .wrap(Wrap { trim: false }),
            chunks[2],
        );
    }

    render_cancel_confirm_buttons(
        frame,
        chunks[3],
        &format!("[ {} (Esc) ]", t(lang, "取消", "Cancel")),
        &format!("[ {} (Enter) ]", t(lang, "导出", "Export")),
        true,
        hit_map,
    );
}
