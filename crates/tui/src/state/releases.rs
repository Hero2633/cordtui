use super::{AppState, Effect, now_unix_secs};
use cordtui_domain::release::Component;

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
