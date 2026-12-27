use super::{
    Action, AppState, ConfirmAction, Effect, ModalState, StatusMessage, now_unix_secs, shift_index,
    t,
};
use cordtui_domain::UiLanguage;
use cordtui_domain::compatibility::{Compatibility, Regression, lookup};
use cordtui_domain::release::{
    Check, Component, PairStatus, Version, VersionStatus, compare, core_tag, pair_status,
};

impl AppState {
    pub(crate) fn check_releases(&mut self, manual: bool) -> Vec<Effect> {
        if !manual && self.preferences.disable_auto_check {
            return vec![];
        }
        let now = now_unix_secs();
        let mut effects = Vec::new();
        for component in Component::ALL {
            let source = &mut self.release_checks[component as usize];
            if !source.checking && (manual || source.delay(now) == 0) {
                source.checking = true;
                effects.push(Effect::CheckRelease(
                    component,
                    self.general.mixed_port,
                    source.clone(),
                ));
            }
        }
        effects
    }

    pub(crate) fn next_release_check(&self) -> Option<u64> {
        if self.preferences.disable_auto_check {
            return None;
        }
        let now = now_unix_secs();
        self.release_checks
            .iter()
            .filter(|s| !s.checking)
            .map(|s| s.delay(now))
            .min()
    }
}

pub(crate) const CLIENT: &str = env!("CARGO_PKG_VERSION");
pub(crate) const ABOUT_ACTIONS: [Action; 6] = [
    Action::CheckRelease,
    Action::RequestUpgrade(UpgradeScope::Pair),
    Action::RequestUpgrade(UpgradeScope::Core),
    Action::RequestUpgrade(UpgradeScope::All),
    Action::ToggleAutoCheck,
    Action::CopyEnv,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpgradeScope {
    Pair,
    Core,
    All,
}

/// 退出终端时只传递已确认的版本，禁止传递命令文本、安装路径或下载地址。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpgradePlan {
    pub pair: Option<String>,
    pub core: Option<String>,
    pub language: UiLanguage,
    scope: UpgradeScope,
    daemon: Option<String>,
    current_core: String,
    compatibility: Compatibility,
}

pub(crate) fn display_version(raw: &str) -> String {
    if Version::parse(raw).is_some() {
        format!(
            "v{}",
            raw.trim_start_matches(['v', 'V'])
                .replace("%2B", "+")
                .replace("%2b", "+")
        )
    } else {
        "—".into()
    }
}

pub(crate) fn compatibility_label(value: Compatibility, lang: UiLanguage) -> String {
    match value {
        Compatibility::Verified => t(lang, "已验证", "Verified").to_owned(),
        Compatibility::Pending => t(lang, "待验证", "Pending").to_owned(),
        Compatibility::Incompatible { reason, required } => {
            let issue = match reason {
                Regression::Protocol => t(lang, "协议", "IPC"),
                Regression::Startup => t(lang, "启动", "Startup"),
                Regression::Configuration => t(lang, "配置", "Config"),
            };
            format!(
                "{} · {issue} · {} {required}",
                t(lang, "不兼容", "Incompatible"),
                t(lang, "需要", "Requires")
            )
        }
    }
}

impl UpgradePlan {
    fn message(&self) -> String {
        let lang = self.language;
        let mut lines = Vec::new();
        if let Some(pair) = &self.pair {
            lines.push(format!("cordtui  {}  →  {pair}", display_version(CLIENT)));
            lines.push(format!(
                "cordd    {}  →  {pair}",
                self.daemon
                    .as_deref()
                    .map(display_version)
                    .unwrap_or_else(|| t(lang, "未确认", "Unknown").to_owned())
            ));
        }
        if let Some(core) = &self.core {
            lines.push(format!(
                "Concord  {}  →  {core}",
                display_version(&self.current_core)
            ));
        } else {
            lines.push(format!(
                "Concord  {}  ·  {}",
                display_version(&self.current_core),
                t(lang, "保留", "Keep")
            ));
        }
        lines.push(String::new());
        lines.push(format!(
            "{}  {}",
            t(lang, "目标组合", "Target combination"),
            compatibility_label(self.compatibility, lang)
        ));
        if self.compatibility == Compatibility::Pending {
            lines.push(
                t(
                    lang,
                    "尚未验证，可能无法启动或加载配置。",
                    "Untested. Startup or config loading may fail.",
                )
                .into(),
            );
        }
        lines.push(
            t(
                lang,
                "重启运行中的 cordd 会短暂中断代理。",
                "Restarting a running cordd briefly interrupts traffic.",
            )
            .into(),
        );
        lines.push(
            t(
                lang,
                "退出界面后由系统授权。完成后请重新打开。",
                "Exit to authorize. Reopen cordtui when done.",
            )
            .into(),
        );
        lines.join("\n")
    }
}

fn target(check: &Check) -> Option<&str> {
    if check.checking
        || check.error.is_some()
        || check.success_at.is_none()
        || check.delay(now_unix_secs()) == 0
    {
        return None;
    }
    let tag = &check.latest.as_ref()?.tag;
    Version::parse(tag).map(|_| tag.as_str())
}

impl AppState {
    pub(crate) fn about_action(&self) -> Action {
        ABOUT_ACTIONS
            .get(self.tools.info_scroll)
            .cloned()
            .unwrap_or(Action::CheckRelease)
    }

    pub(super) fn move_about(&mut self, delta: isize) {
        shift_index(&mut self.tools.info_scroll, ABOUT_ACTIONS.len(), delta);
    }

    pub(crate) fn daemon_version(&self) -> Option<&str> {
        self.runtime_info
            .as_ref()?
            .daemon_version
            .as_deref()
            .filter(|v| Version::parse(v).is_some())
    }

    pub(crate) fn pair_status(&self) -> PairStatus {
        pair_status(CLIENT, self.daemon_version())
    }

    pub(crate) fn running_core(&self) -> &str {
        let reported = self.core_version.version.as_str();
        self.runtime_info.as_ref().map_or(reported, |r| {
            core_tag(
                reported,
                r,
                self.release_checks[Component::Concord as usize]
                    .latest
                    .as_ref(),
            )
        })
    }

    pub(crate) fn restart_required(&self, component: Component) -> bool {
        let runtime = self.runtime_info.as_ref();
        match component {
            Component::Cordtui => {
                self.client_replaced || runtime.is_some_and(|r| r.daemon_restart_required)
            }
            Component::Concord => runtime.is_some_and(|r| r.core_restart_required),
        }
    }

    pub(crate) fn compatibility(&self, pair: Option<&str>, core: Option<&str>) -> Compatibility {
        let Some(app) = pair.or_else(|| self.daemon_version()) else {
            return Compatibility::Pending;
        };
        lookup(
            app,
            core.unwrap_or_else(|| self.running_core()),
            std::env::consts::ARCH,
        )
    }

    pub(crate) fn upgrade_plan(&self, scope: UpgradeScope) -> Result<UpgradePlan, String> {
        use VersionStatus::*;
        let lang = self.language;
        if Component::ALL.into_iter().any(|c| self.restart_required(c)) {
            return Err(t(
                lang,
                "请先重启服务并重新打开 cordtui",
                "Restart the service and reopen cordtui first",
            )
            .into());
        }
        if self.tools.config_overrides_dirty
            || self.tools.config_overrides_saving
            || self.pending_form.is_some()
        {
            return Err(t(
                lang,
                "请先处理未保存或提交中的配置",
                "Finish pending configuration changes first",
            )
            .into());
        }
        if !self.connected {
            return Err(t(lang, "请先恢复守护进程连接", "Reconnect to cordd first").into());
        }
        let [app, kernel] = &self.release_checks;
        let pair = target(app).filter(|tag| {
            let client = compare(Component::Cordtui, CLIENT, tag);
            let daemon = self
                .daemon_version()
                .map(|d| compare(Component::Cordtui, d, tag));
            scope != UpgradeScope::Core
                && !matches!(client, Newer | Unverified)
                && !matches!(daemon, Some(Newer | Unverified))
                && (client == UpdateAvailable || daemon == Some(UpdateAvailable))
        });
        let core = target(kernel).filter(|tag| {
            scope != UpgradeScope::Pair
                && compare(Component::Concord, self.running_core(), tag) == UpdateAvailable
                && (scope == UpgradeScope::Core
                    || self.compatibility(pair, Some(tag)) == Compatibility::Verified)
        });
        let compatibility = self.compatibility(pair, core);
        if let Compatibility::Incompatible { .. } = compatibility {
            return Err(compatibility_label(compatibility, lang));
        }
        if pair.is_none() && core.is_none() {
            return Err(t(
                lang,
                "暂无可用目标，请检查更新并核对版本",
                "No eligible target. Check releases and versions.",
            )
            .into());
        }
        Ok(UpgradePlan {
            pair: pair.map(String::from),
            core: core.map(String::from),
            language: lang,
            scope,
            daemon: self.daemon_version().map(String::from),
            current_core: self.running_core().into(),
            compatibility,
        })
    }

    pub(super) fn request_upgrade(&mut self, scope: UpgradeScope) {
        if self.modal.is_some() || self.should_quit {
            return;
        }
        let plan = match self.upgrade_plan(scope) {
            Ok(plan) => plan,
            Err(reason) => {
                self.status = Some(StatusMessage::warning(reason));
                return;
            }
        };
        self.modal = Some(ModalState::Confirm {
            title: t(self.language, "确认升级", "Confirm upgrade").into(),
            message: plan.message(),
            action: ConfirmAction::Upgrade(Box::new(plan)),
            focus_confirm: false,
            scroll: 0,
        });
    }

    pub(super) fn confirm_upgrade(&mut self, plan: UpgradePlan) {
        // 在弹窗停留时，异步检查或重连可能已经改变目标或运行中的组合。
        if self.upgrade_plan(plan.scope).as_ref() != Ok(&plan) {
            self.status = Some(StatusMessage::warning(t(
                self.language,
                "版本状态已变化，请重新确认",
                "Versions changed. Review again.",
            )));
            return;
        }
        self.confirmed_upgrade = Some(plan);
        self.should_quit = true;
    }
}

#[cfg(test)]
mod tests {
    use super::now_unix_secs;
    use crate::{Action, AppState, BackendEvent, Effect, TuiConfig};
    use cordtui_domain::release::*;

    #[test]
    fn manual_bypasses_cache_and_backoff_coalesces_and_handles_independent_results() {
        let mut s = AppState::new(&TuiConfig::default(), true, Default::default());
        assert_eq!(s.next_release_check(), Some(0));
        assert_eq!(s.check_releases(false).len(), 2);
        assert_eq!(s.next_release_check(), None);
        assert!(s.reduce(Action::CheckRelease).is_empty());
        let mut app = Check::default();
        app.finish(
            Ok(Release {
                tag: "v2.0.1".into(),
                digests: vec![],
            }),
            now_unix_secs(),
        );
        s.apply_backend_event(BackendEvent::ReleaseChecked(
            Component::Cordtui,
            app.clone(),
        ));
        let mut core = Check::default();
        core.finish(Err(CheckError::Network), now_unix_secs());
        s.apply_backend_event(BackendEvent::ReleaseChecked(
            Component::Concord,
            core.clone(),
        ));
        assert_eq!(s.release_checks, [app, core]);
        assert!(matches!(s.next_release_check(), Some(1..=900)));
        assert!(s.check_releases(false).is_empty());
        s.preferences.disable_auto_check = true;
        assert_eq!(s.next_release_check(), None);
        assert_eq!(
            s.reduce(Action::CheckRelease)
                .iter()
                .filter(|effect| matches!(effect, Effect::CheckRelease(..)))
                .count(),
            2
        );
    }
}
