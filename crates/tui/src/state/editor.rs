//! 编辑快照随弹窗保存，迟到的只读结果只可替换发起该请求的加载框。
use super::{
    Action, AppState, BackendError, ConfirmAction, Effect, ModalState, ScrollRegion, StatusMessage,
    t,
};
use crate::editor::{Document, DocumentKind, Edit, Editor, Source};

impl AppState {
    pub(super) fn read_profile(&mut self, kind: DocumentKind, effects: &mut Vec<Effect>) {
        if !self.profiles.store_available || self.tools.config_overrides_saving {
            self.status = Some(StatusMessage::warning(t(
                self.language,
                "暂时无法编辑配置，请稍后重试",
                "Profile unavailable. Retry shortly.",
            )));
            return;
        }
        let Some(entry) = self.profiles.selected_entry() else {
            self.status = Some(StatusMessage::warning(t(
                self.language,
                "请先选择配置",
                "Select a profile first",
            )));
            return;
        };
        let id = entry.id.clone();
        self.document_serial = self.document_serial.wrapping_add(1);
        let serial = self.document_serial;
        self.modal = Some(ModalState::LoadingProfile { serial });
        effects.push(Effect::ReadProfile { id, serial, kind });
    }

    pub(super) fn receive_document(&mut self, serial: u64, result: Result<Document, BackendError>) {
        if !matches!(self.modal,Some(ModalState::LoadingProfile {serial:current}) if current==serial)
        {
            return;
        }
        let lang = self.language;
        self.modal = match result {
            Ok(Document::Preview(preview)) => {
                Some(ModalState::ProfilePreview { preview, scroll: 0 })
            }
            Ok(Document::Extension { id, content }) => Some(ModalState::EditOverridesYaml {
                editor: Editor::new(Source::Extension(id), content),
            }),
            Ok(Document::Links(content)) => Some(ModalState::RuleSetPreview {
                preview: cordtui_domain::RuleSetPreview {
                    provider_name: t(lang, "私密分享链接", "Private share links").into(),
                    total_lines: content.lines().count(),
                    text: content,
                    ..Default::default()
                },
                scroll: 0,
            }),
            Err(BackendError::Rejected { message, .. }) if message == "no saved custom proxies" => {
                self.status = Some(StatusMessage::info(t(
                    lang,
                    "暂无可分享节点。请先在扩展中保存自定义节点。",
                    "Save custom proxies in Extend before sharing.",
                )));
                None
            }
            Err(err) => {
                self.status = Some(StatusMessage::error(format!(
                    "{}: {err}",
                    t(lang, "配置读取失败", "Could not read profile")
                )));
                None
            }
        }
    }

    pub(super) fn open_yaml(&mut self, source: Source, content: String) {
        let lang = self.language;
        if self.tools.config_overrides_saving {
            self.status = Some(StatusMessage::info(t(
                lang,
                "正在保存，请稍候",
                "Saving. Please wait.",
            )));
        } else if self.tools.config_overrides_dirty {
            self.status = Some(StatusMessage::warning(t(
                lang,
                "表单有修改，先按 s 保存或 R 放弃",
                "Unsaved form. Press s to save or R to discard.",
            )));
        } else {
            self.modal = Some(ModalState::EditOverridesYaml {
                editor: Editor::new(source, content),
            });
        }
    }

    pub(super) fn handle_yaml(&mut self, action: &Action) -> bool {
        let lang = self.language;
        let Some(ModalState::EditOverridesYaml { editor }) = &mut self.modal else {
            return false;
        };
        if matches!(action, Action::Resize(..) | Action::ForceQuit) {
            return false;
        }
        if self.tools.config_overrides_saving {
            return true;
        }
        match action {
            Action::InputChar(ch) => editor.insert(ch.encode_utf8(&mut [0; 4]), lang),
            Action::Paste(text) => editor.insert(text, lang),
            Action::InputBackspace => editor.edit(Edit::Backspace),
            Action::InputClear => editor.edit(Edit::Clear),
            Action::EditYaml(cmd) => editor.edit(*cmd),
            Action::Scroll {
                region: ScrollRegion::ModalList,
                delta,
            } => editor.edit(Edit::Vertical(*delta)),
            Action::DismissOverlay | Action::ModalCancel => {
                if editor.dirty() {
                    let Some(ModalState::EditOverridesYaml { editor }) = self.modal.take() else {
                        return true;
                    };
                    self.modal = Some(ModalState::Confirm {
                        title: t(lang, "放弃未保存的修改？", "Discard unsaved changes?").into(),
                        message: t(
                            lang,
                            "放弃后无法恢复。按 Esc 继续编辑。",
                            "This draft will be lost. Press Esc to keep editing.",
                        )
                        .into(),
                        action: ConfirmAction::DiscardYaml(editor),
                        focus_confirm: false,
                        scroll: 0,
                    });
                } else {
                    self.modal = None;
                }
            }
            Action::ModalConfirm | Action::Confirm => {
                editor.error = None;
                return false;
            }
            _ => {}
        }
        true
    }

    pub(super) fn save_yaml(&mut self, editor: Editor, effects: &mut Vec<Effect>) {
        if self.tools.config_overrides_saving {
            return;
        }
        let lang = self.language;
        self.tools.config_overrides_saving = true;
        self.status = Some(StatusMessage::info(t(
            lang,
            "正在校验并保存 YAML…",
            "Validating and saving YAML…",
        )));
        let content = editor.text().to_owned();
        effects.push(match &editor.source {
            Source::Extension(id) => Effect::SaveProfileExtension {
                id: id.clone(),
                expected: editor.original().to_owned(),
                content,
            },
            Source::Providers => Effect::ImportProviderYaml(content),
            Source::Overrides => Effect::SaveRawOverridesYaml {
                expected: editor.original().to_owned(),
                raw_yaml: content,
            },
        });
    }

    pub(super) fn yaml_error(&mut self, err: &BackendError) {
        let lang = self.language;
        let message = match err {
            _ if super::forms::uncertain(err) => super::forms::verify_first(lang).into(),
            BackendError::Rejected {
                code: Some(code), ..
            } if code == "stale_extension" || code == "stale_overrides" => t(
                lang,
                "其他客户端已修改，未保存。请保留草稿并重新打开。",
                "Changed elsewhere. Keep a copy and reopen.",
            )
            .into(),
            BackendError::Rejected { message, .. } => {
                let reason = message
                    .trim_start_matches("invalid YAML configuration: ")
                    .trim_start_matches("failed to parse overrides.yaml: ")
                    .trim_start_matches("invalid profile store input: ");
                // 对常见语法错误只摘取坐标，避免把原始配置值显示在全局状态栏。
                if let Some((_, pos)) = reason.split_once(" at line ")
                    && let Some((row, col)) = pos.split_once(" column ")
                    && let Ok(line) = row.parse::<usize>()
                    && let Some(column) = col
                        .split(|ch: char| !ch.is_ascii_digit())
                        .next()
                        .and_then(|s| s.parse::<usize>().ok())
                {
                    match lang {
                        cordtui_domain::UiLanguage::ZhCn => {
                            format!("未保存。请检查第 {line} 行第 {column} 列附近的 YAML 格式")
                        }
                        cordtui_domain::UiLanguage::EnUs => {
                            format!("Not saved. Check YAML near line {line}, column {column}.")
                        }
                    }
                } else {
                    format!("{}: {reason}", t(lang, "未保存", "Not saved"))
                }
            }
            _ => format!("{}: {err}", t(lang, "未保存", "Not saved")),
        };
        if let Some(ModalState::EditOverridesYaml { editor }) = &mut self.modal {
            editor.error = Some(message.clone());
        }
        self.status = Some(StatusMessage::error(message));
    }
}
