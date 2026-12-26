//! 订阅先各自提交。依赖相同订阅的本地配置分别验证和回滚，热停时保持引擎停止。
use std::collections::BTreeSet;

use cordtui_domain::{
    BackendError, CtlResponse, NodeSyncReport, NodeSyncResult, NodeSyncStats, ProfileEntry,
    ProfileStore, ProfileUpdateBatch, ProfileUpdateResult,
};
use cordtui_profile_store::{ConfigFile, NodeSyncOperation};

use super::DaemonHub;

impl DaemonHub {
    // 仅缺失状态变化时没有 config.apply，已订阅的客户端也应收到新的显示标记。
    pub(super) async fn refresh_missing_nodes(&self) {
        let Ok(missing) = self.profile_store.active_missing_nodes().await else {
            tracing::warn!("Cannot refresh missing node indicators");
            return;
        };
        let mut m = self.mirror.write().await;
        if missing != m.proxies.missing_nodes {
            m.proxies.missing_nodes = missing;
            self.proxies_slot
                .send(cordtui_domain::CtlStreamEvent::Data {
                    payload: m.proxies.clone(),
                });
        }
    }

    pub(super) async fn update_source(&self, id: &str) -> Result<ProfileEntry, BackendError> {
        let update = self.profile_store.prepare_update(id).await?;
        let _guard = self.control.write().await;
        let result = self
            .change_config(files(id), async {
                let updated = self.profile_store.commit_update(update).await?;
                if updated.active {
                    self.activate(id).await?;
                }
                Ok(updated)
            })
            .await;
        self.notify_change();
        result
    }

    pub(crate) async fn update_subscriptions(
        &self,
        ids: &[String],
    ) -> Result<ProfileUpdateBatch, BackendError> {
        let _download = self.subscription_update.lock().await;
        let mut seen = BTreeSet::new();
        let mut updated = BTreeSet::new();
        let mut batch = ProfileUpdateBatch::default();
        for id in ids {
            if !seen.insert(id) {
                continue;
            }
            let result = self.update_source(id).await;
            if result.is_ok() {
                updated.insert(id.clone());
            }
            batch.sources.push(ProfileUpdateResult {
                id: id.clone(),
                active: result.as_ref().is_ok_and(|p| p.active),
                error: result.err().map(|err| err.to_string()),
            });
        }
        batch.targets = self.sync_updated_sources(&updated).await?;
        Ok(batch)
    }

    pub(super) async fn sync_updated_sources(
        &self,
        updated: &BTreeSet<String>,
    ) -> Result<Vec<NodeSyncReport>, BackendError> {
        if updated.is_empty() {
            return Ok(vec![]);
        }
        let _guard = self.control.write().await;
        let mut results = Vec::new();
        for (id, active) in self.profile_store.node_sync_targets(updated).await? {
            let op = NodeSyncOperation::Updated(updated.clone());
            let outcome = self
                .change_config(files(&id), self.sync_target(&id, op))
                .await;
            let (stats, error) = match outcome {
                Ok(stats) => (stats, None),
                Err(error) => (
                    NodeSyncStats {
                        failed: 1,
                        ..Default::default()
                    },
                    Some(error.to_string()),
                ),
            };
            if active && error.is_none() && stats.updated == 0 {
                self.refresh_missing_nodes().await;
            }
            results.push(NodeSyncReport {
                id,
                active,
                stats,
                error,
            });
            self.notify_change();
        }
        Ok(results)
    }

    pub(super) async fn manual_node_sync(
        &self,
        id: &str,
        op: NodeSyncOperation,
    ) -> Result<CtlResponse, BackendError> {
        let stats = self.sync_target(id, op).await?;
        let view = self.profile_store.node_sync_view(id, None).await?;
        Ok(CtlResponse::ProfileNodeSyncResult(NodeSyncResult {
            view,
            stats,
        }))
    }

    async fn sync_target(
        &self,
        id: &str,
        op: NodeSyncOperation,
    ) -> Result<NodeSyncStats, BackendError> {
        let change = self.profile_store.apply_node_sync(id, op).await?;
        if change.stats.updated > 0 {
            if change.active {
                let (path, digest, report) = self
                    .profile_store
                    .build_active_config_with_sha256(id)
                    .await?;
                check_quarantine(&report, &change.changed_nodes)?;
                self.apply_active_config_path(&path, Some(digest)).await?;
            } else {
                let report = self.profile_store.validate_profile(id).await?;
                check_quarantine(&report, &change.changed_nodes)?;
            }
        }
        Ok(change.stats)
    }
}

// 部分协议不受支持时，concord -t 仍以成功退出，但该节点已被隔离。
fn check_quarantine(
    report: &cordtui_domain::ProfileValidationReport,
    changed: &BTreeSet<String>,
) -> Result<(), BackendError> {
    if report.warnings.iter().any(|warning| {
        warning.code == "proxy_quarantined"
            && warning
                .path
                .strip_prefix("proxies.")
                .is_some_and(|name| changed.contains(name))
    }) {
        return Err(BackendError::Rejected {
            status: Some(422),
            code: Some("proxy_quarantined".into()),
            message: "Concord quarantined a changed node. The local profile was restored".into(),
        });
    }
    Ok(())
}

fn files(id: &str) -> Vec<ConfigFile> {
    vec![
        ConfigFile::Source(id.into()),
        ConfigFile::Active,
        ConfigFile::Index,
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use cordtui_domain::{ProfileValidationReport, ValidationWarning};

    #[test]
    fn reject_quarantined_changes_without_blocking_unrelated_warnings() {
        let report = ProfileValidationReport {
            warnings: vec![ValidationWarning {
                code: "proxy_quarantined".into(),
                level: "warning".into(),
                path: "proxies.港.1".into(),
                message: "unsupported".into(),
            }],
        };
        assert!(check_quarantine(&report, &["港.1".into()].into()).is_err());
        assert!(check_quarantine(&report, &["Other".into()].into()).is_ok());
    }
}
