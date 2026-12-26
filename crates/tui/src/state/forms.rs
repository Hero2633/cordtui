use super::*;

#[derive(Debug, Clone, Copy, PartialEq)]
enum Kind {
    Import,
    Metadata,
    Export,
    Logs,
    Port,
    Backup,
    Inspect,
    Restore,
}

#[derive(Debug, Clone)]
pub(super) struct Pending {
    kind: Kind,
    detached: bool,
}

pub(super) fn uncertain(err: &BackendError) -> bool {
    matches!(
        err,
        BackendError::Timeout { .. }
            | BackendError::Unreachable { .. }
            | BackendError::Protocol { .. }
            | BackendError::StreamClosed { .. }
    )
}

pub(super) fn verify_first(lang: UiLanguage) -> &'static str {
    t(
        lang,
        "结果未知，请先核对配置或文件再重试",
        "Result unknown. Check configuration or file before retrying.",
    )
}

impl AppState {
    pub(super) fn ask(
        &mut self,
        zh: &str,
        en: &str,
        detail: &str,
        description: &str,
        action: ConfirmAction,
    ) {
        self.modal = Some(ModalState::Confirm {
            title: t(self.language, zh, en).into(),
            message: t(self.language, detail, description).into(),
            action,
            focus_confirm: false,
            scroll: 0,
        });
    }

    pub(super) fn ask_form(&mut self, zh: &str, en: &str) {
        if let Some(form) = self.modal.take() {
            self.ask(
                "确认覆盖",
                "Confirm overwrite",
                zh,
                en,
                ConfirmAction::SubmitForm(Box::new(form)),
            );
        }
    }

    // 同一客户端串行提交这些表单。Esc 只解除界面关联，不能撤回已经交给守护进程的写入。
    pub(super) fn guard_form(&mut self, action: &Action) -> bool {
        if matches!(action, Action::ModalCancel | Action::DismissOverlay) {
            if let Some(ModalState::Confirm {
                action: ConfirmAction::SubmitForm(_),
                ..
            }) = &self.modal
                && let Some(ModalState::Confirm {
                    action: ConfirmAction::SubmitForm(form),
                    ..
                }) = self.modal.take()
            {
                self.modal = Some(*form);
                return true;
            }
            if let Some(p) = &mut self.pending_form
                && !p.detached
            {
                p.detached = true;
                self.status = Some(StatusMessage::info(t(
                    self.language,
                    "关闭表单不会撤回操作，请核对结果",
                    "Closing does not cancel the operation. Check the result.",
                )));
            }
            return false;
        }
        let Some(p) = &self.pending_form else {
            return false;
        };
        if matches!(
            action,
            Action::Resize(..) | Action::ForceQuit | Action::Quit | Action::Noop
        ) {
            return false;
        }
        if !p.detached {
            return true;
        }
        if matches!(
            action,
            Action::ModalConfirm | Action::Confirm | Action::InspectBackupArchive
        ) && self.form_error().is_some()
        {
            self.status = Some(StatusMessage::warning(t(
                self.language,
                "上一请求处理中，请稍后重试",
                "Previous operation pending. Retry shortly.",
            )));
            return true;
        }
        false
    }

    // 回执失败要在输入框内可见，底栏可能已被遮挡。
    fn form_error(&mut self) -> Option<&mut Option<String>> {
        match self.modal.as_mut()? {
            ModalState::ImportProfile { error, .. }
            | ModalState::EditProfile { error, .. }
            | ModalState::ExportProfile { error, .. }
            | ModalState::BackupExport { error, .. }
            | ModalState::BackupRestore { error, .. }
            | ModalState::LogExport { error, .. }
            | ModalState::EditPort { error, .. } => Some(error),
            _ => None,
        }
    }

    pub(super) fn track_form(&mut self, effects: &[Effect]) {
        for e in effects {
            let kind = match e {
                Effect::ImportProfileUrl { .. } | Effect::ImportProfileFile { .. } => Kind::Import,
                Effect::UpdateProfileMeta { .. } => Kind::Metadata,
                Effect::ExportProfileYaml { .. } => Kind::Export,
                Effect::ExportLogs { .. } => Kind::Logs,
                Effect::PatchGeneral(p) if p.mixed_port.is_some() => Kind::Port,
                Effect::ExportBackup(_) => Kind::Backup,
                Effect::InspectBackup(_) => Kind::Inspect,
                Effect::RestoreBackup(_) => Kind::Restore,
                _ => continue,
            };
            if let Some(error) = self.form_error() {
                *error = None;
            }
            self.pending_form = Some(Pending {
                kind,
                detached: false,
            });
        }
    }

    pub(super) fn finish_form(&mut self, event: &BackendEvent) -> Option<Vec<Effect>> {
        let pending = self.pending_form.as_ref()?;
        let (kind, error) = match event {
            BackendEvent::ProfileImported(r) => (Kind::Import, r.as_ref().err()),
            BackendEvent::ProfileMetaUpdated(r) => (Kind::Metadata, r.as_ref().err()),
            BackendEvent::ProfileExported(r) => (Kind::Export, r.as_ref().err()),
            BackendEvent::LogsExported(_) => (Kind::Logs, None),
            BackendEvent::GeneralPatched { patch, result } if patch.mixed_port.is_some() => {
                (Kind::Port, result.as_ref().err())
            }
            BackendEvent::BackupExported(r) => (Kind::Backup, r.as_ref().err()),
            BackendEvent::BackupInspected { result, .. } => (Kind::Inspect, result.as_ref().err()),
            BackendEvent::BackupRestored(r) => (Kind::Restore, r.as_ref().err()),
            _ => return None,
        };
        if pending.kind != kind {
            return None;
        }
        let detached = pending.detached;
        self.pending_form = None;
        let refresh = || match kind {
            Kind::Import | Kind::Metadata | Kind::Port | Kind::Restore => {
                vec![Effect::RefreshConfig]
            }
            _ => vec![],
        };
        if detached && self.modal.is_some() {
            return Some(refresh());
        }
        if let Some(err) = error
            && kind != Kind::Inspect
            && uncertain(err)
        {
            let msg = verify_first(self.language);
            if let Some(error) = self.form_error() {
                *error = Some(msg.into());
            }
            self.status = Some(StatusMessage::warning(msg));
            if matches!(kind, Kind::Restore | Kind::Backup) {
                self.tools.last_backup_notice = self.status.clone();
            }
            return Some(refresh());
        }
        if error.is_none() && matches!(kind, Kind::Import | Kind::Port)
            || matches!(event, BackendEvent::LogsExported(Ok(_)))
        {
            self.modal = None;
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detached_export_cannot_close_or_rewrite_next_draft() {
        for result in [Ok("a".into()), Err("denied".into())] {
            let mut state = AppState::new(
                &TuiConfig::default(),
                true,
                BackendCapabilities::daemon_native(),
            );
            state.reduce(Action::OpenLogExportModal);
            state.reduce(Action::InputChar('a'));
            assert!(matches!(
                state.reduce(Action::ModalConfirm).as_slice(),
                [Effect::ExportLogs { .. }]
            ));
            assert!(state.reduce(Action::ModalConfirm).is_empty());
            state.reduce(Action::ModalCancel);
            state.reduce(Action::OpenLogExportModal);
            state.reduce(Action::InputChar('b'));
            let draft = state.modal.clone();
            assert!(state.reduce(Action::ModalConfirm).is_empty());
            let notice = state.status.clone();
            state.apply_backend_event(BackendEvent::LogsExported(result));
            assert_eq!(state.modal, draft);
            assert_eq!(state.status, notice);
            assert_eq!(state.reduce(Action::ModalConfirm).len(), 1);
        }
    }

    #[test]
    fn failed_port_save_keeps_input_and_allows_retry() {
        let mut state = AppState::new(
            &TuiConfig::default(),
            true,
            BackendCapabilities::daemon_native(),
        );
        state.modal = Some(ModalState::EditPort {
            value: "12345".into(),
            error: None,
        });
        let Effect::PatchGeneral(patch) = state.reduce(Action::ModalConfirm).remove(0) else {
            panic!()
        };
        assert!(state.reduce(Action::ModalConfirm).is_empty());
        state.apply_backend_event(BackendEvent::GeneralPatched {
            patch,
            result: Err(BackendError::Timeout { timeout_ms: 1000 }),
        });
        assert!(
            matches!(&state.modal,Some(ModalState::EditPort{value,error:Some(message)}) if value=="12345" && message==verify_first(state.language))
        );
        assert_eq!(state.reduce(Action::ModalConfirm).len(), 1);
    }

    fn sample() -> AppState {
        let mut state = AppState::new(
            &TuiConfig::default(),
            true,
            BackendCapabilities::daemon_native(),
        );
        state.profiles.entries.push(ProfileEntry {
            id: "demo".into(),
            name: "demo".into(),
            source_url: None,
            updated_at_rfc3339: None,
            active: true,
            subscription_info: None,
            auto_update: None,
            auto_update_interval_minutes: None,
            has_age_key: false,
        });
        state
    }

    #[test]
    fn cancelled_form_receipts_do_not_touch_a_second_form() {
        use cordtui_domain::{
            BackupExportReport, BackupInspectReport, BackupRestoreReport, ProfileExportResult,
        };
        let item = sample().profiles.entries.remove(0);
        let inspect = BackupInspectReport {
            path: "demo".into(),
            format_version: 1,
            created_at_rfc3339: String::new(),
            scope: BackupScope::all(),
            profile_count: 1,
            source_file_count: 1,
            has_overrides: true,
            has_daemon_settings: true,
            archive_size_bytes: 1,
            sha256: String::new(),
            warnings: vec![],
        };
        let mut edit = sample();
        edit.reduce(Action::OpenEditProfileModal);
        let restore = |ready| ModalState::BackupRestore {
            path: "demo".into(),
            scope: BackupScope::all(),
            strategy: RestoreStrategy::Replace,
            focus: BackupRestoreField::Path,
            inspect: if ready { Some(inspect.clone()) } else { None },
            inspecting: false,
            error: None,
        };
        let err = BackendError::Unauthorized {
            message: "denied".into(),
        };
        let port = |result| BackendEvent::GeneralPatched {
            patch: GeneralPatch {
                mixed_port: Some(12345),
                ..Default::default()
            },
            result,
        };
        let checked = |result| BackendEvent::BackupInspected {
            path: "demo".into(),
            result,
        };
        let cases = [
            (
                ModalState::ImportProfile {
                    name: "demo".into(),
                    source: "demo.yaml".into(),
                    focus: crate::action::ImportField::Source,
                    prefer_local_file: true,
                    error: None,
                },
                BackendEvent::ProfileImported(Ok(item.clone())),
                BackendEvent::ProfileImported(Err(err.clone())),
            ),
            (
                edit.modal.take().unwrap(),
                BackendEvent::ProfileMetaUpdated(Ok(item)),
                BackendEvent::ProfileMetaUpdated(Err(err.clone())),
            ),
            (
                ModalState::ExportProfile {
                    id: "demo".into(),
                    name: "demo".into(),
                    path: "demo.yaml".into(),
                    error: None,
                },
                BackendEvent::ProfileExported(Ok(ProfileExportResult {
                    id: "demo".into(),
                    name: "demo".into(),
                    path: "demo.yaml".into(),
                    byte_len: 1,
                    sha256: String::new(),
                })),
                BackendEvent::ProfileExported(Err(err.clone())),
            ),
            (
                ModalState::EditPort {
                    value: "12345".into(),
                    error: None,
                },
                port(Ok(())),
                port(Err(err.clone())),
            ),
            (
                ModalState::BackupExport {
                    path: "demo".into(),
                    scope: BackupScope::all(),
                    focus: BackupExportField::Path,
                    error: None,
                },
                BackendEvent::BackupExported(Ok(BackupExportReport {
                    path: "demo".into(),
                    created_at_rfc3339: String::new(),
                    scope: BackupScope::all(),
                    profile_count: 1,
                    source_file_count: 1,
                    has_overrides: true,
                    has_daemon_settings: true,
                    archive_size_bytes: 1,
                    sha256: String::new(),
                })),
                BackendEvent::BackupExported(Err(err.clone())),
            ),
            (
                restore(false),
                checked(Ok(inspect.clone())),
                checked(Err(err.clone())),
            ),
            (
                restore(true),
                BackendEvent::BackupRestored(Ok(BackupRestoreReport {
                    path: "demo".into(),
                    scope: BackupScope::all(),
                    strategy: RestoreStrategy::Replace,
                    restored_profiles: 1,
                    restored_sources: 1,
                    restored_overrides: true,
                    restored_daemon_settings: true,
                    reloaded: false,
                    warnings: vec![],
                })),
                BackendEvent::BackupRestored(Err(err)),
            ),
        ];
        for (form, ok, failed) in cases {
            if matches!(ok, BackendEvent::BackupRestored(_)) {
                let mut state = sample();
                state.apply_backend_event(ok.clone());
                assert_eq!(state.status, state.tools.last_backup_notice);
                assert!(matches!(
                    state.status,
                    Some(StatusMessage {
                        tone: StatusTone::Warning,
                        ..
                    })
                ));
            }
            for event in [ok, failed] {
                let mut state = sample();
                state.modal = Some(form.clone());
                if matches!(
                    form,
                    ModalState::BackupRestore {
                        inspect: Some(_),
                        ..
                    }
                ) {
                    assert!(state.reduce(Action::ModalConfirm).is_empty());
                    assert!(matches!(
                        state.modal,
                        Some(ModalState::Confirm {
                            focus_confirm: false,
                            ..
                        })
                    ));
                    state.reduce(Action::DismissOverlay);
                    assert_eq!(state.modal.as_ref(), Some(&form));
                    state.reduce(Action::ModalConfirm);
                }
                assert_eq!(state.reduce(Action::ModalConfirm).len(), 1);
                assert!(state.reduce(Action::ModalConfirm).is_empty());
                state.reduce(Action::ModalCancel);
                state.modal = Some(form.clone());
                let notice = StatusMessage::info("second form");
                state.status = Some(notice.clone());
                state.apply_backend_event(event);
                assert_eq!(state.modal.as_ref(), Some(&form));
                assert_eq!(state.status, Some(notice));
                assert!(state.pending_form.is_none());
            }
        }
    }

    #[test]
    fn unknown_yaml_outcome_keeps_the_original_and_the_draft() {
        for lang in [UiLanguage::ZhCn, UiLanguage::EnUs] {
            let mut state = sample();
            state.language = lang;
            state.reduce(Action::OpenOverridesYamlModal);
            state.reduce(Action::InputChar('#'));
            assert_eq!(state.reduce(Action::ModalConfirm).len(), 1);
            state.apply_backend_event(BackendEvent::ConfigOverridesSaved(Err(
                BackendError::StreamClosed {
                    message: String::new(),
                },
            )));
            assert!(
                matches!(&state.modal,Some(ModalState::EditOverridesYaml{editor}) if editor.dirty()&&editor.error.as_deref()==Some(verify_first(lang)))
            );
            assert!(!state.tools.config_overrides_saving);
        }
    }
}
