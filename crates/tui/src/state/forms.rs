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
            if let Some(p) = &mut self.pending_form {
                p.detached = true;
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
        ) && matches!(
            self.modal,
            Some(
                ModalState::BackupRestore { .. }
                    | ModalState::BackupExport { .. }
                    | ModalState::ImportProfile { .. }
                    | ModalState::EditProfile { .. }
                    | ModalState::ExportProfile { .. }
                    | ModalState::LogExport { .. }
                    | ModalState::EditPort { .. }
            )
        ) {
            self.status = Some(StatusMessage::warning(t(
                self.language,
                "上一操作尚未完成，请稍后重试",
                "Previous operation pending. Retry shortly.",
            )));
            return true;
        }
        false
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
            self.pending_form = Some(Pending {
                kind,
                detached: false,
            });
        }
    }

    pub(super) fn finish_form(&mut self, event: &BackendEvent) -> Option<Vec<Effect>> {
        let pending = self.pending_form.as_ref()?;
        let (kind, ok) = match event {
            BackendEvent::ProfileImported(r) => (Kind::Import, r.is_ok()),
            BackendEvent::ProfileMetaUpdated(r) => (Kind::Metadata, r.is_ok()),
            BackendEvent::ProfileExported(r) => (Kind::Export, r.is_ok()),
            BackendEvent::LogsExported(r) => (Kind::Logs, r.is_ok()),
            BackendEvent::GeneralPatched { patch, result } if patch.mixed_port.is_some() => {
                (Kind::Port, result.is_ok())
            }
            BackendEvent::BackupExported(r) => (Kind::Backup, r.is_ok()),
            BackendEvent::BackupInspected { result, .. } => (Kind::Inspect, result.is_ok()),
            BackendEvent::BackupRestored(r) => (Kind::Restore, r.is_ok()),
            _ => return None,
        };
        if pending.kind != kind {
            return None;
        }
        let detached = pending.detached;
        self.pending_form = None;
        if detached && self.modal.is_some() {
            return Some(match kind {
                Kind::Import | Kind::Metadata | Kind::Port | Kind::Restore => {
                    vec![Effect::RefreshConfig]
                }
                _ => vec![],
            });
        }
        if ok && matches!(kind, Kind::Import | Kind::Logs | Kind::Port) {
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
        let draft = state.modal.clone();
        let Effect::PatchGeneral(patch) = state.reduce(Action::ModalConfirm).remove(0) else {
            panic!()
        };
        assert!(state.reduce(Action::ModalConfirm).is_empty());
        state.apply_backend_event(BackendEvent::GeneralPatched {
            patch,
            result: Err(BackendError::Timeout { timeout_ms: 1000 }),
        });
        assert_eq!(state.modal, draft);
        assert_eq!(state.reduce(Action::ModalConfirm).len(), 1);
    }
}
