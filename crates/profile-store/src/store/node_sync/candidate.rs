use std::collections::{BTreeMap, BTreeSet};

use cordtui_domain::{BackendError, NodeBinding, NodeMatch, NodeSync, NodeSyncEdit, NodeSyncStats};
use serde_yaml_ng::Value;

use super::{
    FileProfileStore, ProfileStoreError, StoredProfileRecord, invalid, local_record, node_name,
    node_names, nodes, parse_managed, remote_record, splice, validate_index,
};
use crate::fs_ops::atomic_write_no_symlink;
use crate::time::now_rfc3339_utc;

pub enum NodeSyncOperation {
    Save(NodeSyncEdit),
    All,
    One(String),
    Updated(BTreeSet<String>),
}

pub struct NodeSyncChange {
    pub changed_nodes: BTreeSet<String>,
    pub stats: NodeSyncStats,
    pub active: bool,
}

struct RequestedNode {
    local: String,
    index: usize,
    run: bool,
    new: bool,
}

struct Candidate {
    changed_nodes: BTreeSet<String>,
    stats: NodeSyncStats,
    sync: NodeSync,
    yaml: Option<String>,
}

fn same_binding<'a>(
    old: &'a NodeSync,
    local: &str,
    binding: &NodeBinding,
) -> Option<&'a NodeBinding> {
    old.bindings
        .get(local)
        .filter(|b| b.source_id == binding.source_id && b.upstream == binding.upstream)
}

fn should_run(
    op: &NodeSyncOperation,
    old: &NodeSync,
    enabled: bool,
    local: &str,
    binding: &NodeBinding,
) -> bool {
    match op {
        NodeSyncOperation::One(name) => name == local,
        NodeSyncOperation::All => binding.enabled,
        NodeSyncOperation::Updated(ids) => {
            enabled && binding.enabled && ids.contains(&binding.source_id)
        }
        NodeSyncOperation::Save(_) => {
            enabled
                && binding.enabled
                && (!old.enabled
                    || same_binding(old, local, binding)
                        .is_none_or(|b| !b.enabled || b.status == NodeMatch::Pending))
        }
    }
}

/// 一次只持有一个上游的完整定义。重复名称的后一个条目覆盖前一个。
fn definitions(source: &Value) -> Result<BTreeMap<&str, &Value>, ProfileStoreError> {
    nodes(source)?
        .iter()
        .map(|node| Ok((node_name(node)?, node)))
        .collect()
}

impl FileProfileStore {
    fn prepare_nodes(
        &self,
        records: &[StoredProfileRecord],
        id: &str,
        op: &NodeSyncOperation,
    ) -> Result<Candidate, BackendError> {
        let target = local_record(records, id)?;
        let old = target.node_sync.clone().unwrap_or_default();
        let mut sync = match op {
            NodeSyncOperation::Save(edit) => {
                let latest = self.view_sync(records, id, Some(edit.sync.sources.clone()))?;
                if latest.version != edit.version {
                    return Err(BackendError::Rejected {
                        status: Some(409),
                        code: Some("stale_node_sync".into()),
                        message: "Node sync changed. Refresh the preview and retry".into(),
                    });
                }
                if !latest.unlinked.is_empty() && !edit.confirm_unlink {
                    return Err(
                        invalid("Confirm the affected bindings before removing sources").into(),
                    );
                }
                let mut next = edit.sync.clone();
                // 上次检查时间和缺失状态只由守护进程写入。
                next.checked_at = old.checked_at.clone();
                for (name, binding) in &mut next.bindings {
                    binding.status =
                        same_binding(&old, name, binding).map_or(NodeMatch::Pending, |b| b.status);
                }
                next
            }
            NodeSyncOperation::One(name) if !old.bindings.contains_key(name) => {
                return Err(invalid("Bind this node before syncing").into());
            }
            _ => old.clone(),
        };
        let raw = self.managed_yaml(id)?;
        let doc = parse_managed(&raw)?;
        let indexes: BTreeMap<_, _> = node_names(&doc, true)?
            .into_iter()
            .enumerate()
            .map(|(i, n)| (n, i))
            .collect();
        let mut by_source: BTreeMap<String, Vec<RequestedNode>> = BTreeMap::new();
        let mut stats = NodeSyncStats::default();
        for (local, binding) in &sync.bindings {
            let index = indexes
                .get(local)
                .ok_or_else(|| invalid("Local node no longer exists. Remove its binding"))?;
            let run = should_run(op, &old, sync.enabled, local, binding);
            let new = same_binding(&old, local, binding).is_none();
            if !run {
                stats.skipped += 1;
            }
            if run || new {
                by_source
                    .entry(binding.source_id.clone())
                    .or_default()
                    .push(RequestedNode {
                        local: local.clone(),
                        index: *index,
                        run,
                        new,
                    });
            }
        }
        let mut changes = BTreeMap::new();
        for (source, requested) in by_source {
            remote_record(records, &source)?;
            let parsed = parse_managed(&self.managed_yaml(&source)?)?;
            let definitions = definitions(&parsed)?;
            for RequestedNode {
                local,
                index,
                run,
                new,
            } in requested
            {
                let binding = sync
                    .bindings
                    .get_mut(&local)
                    .ok_or_else(|| invalid("Binding missing"))?;
                let Some(upstream) = definitions.get(binding.upstream.as_str()) else {
                    if new {
                        return Err(
                            invalid("Upstream node no longer exists. Refresh the preview").into(),
                        );
                    }
                    stats.missing += 1;
                    binding.status = NodeMatch::Missing;
                    continue;
                };
                if !run {
                    continue;
                }
                let mut replacement = (*upstream).clone();
                replacement["name"] = Value::String(local);
                binding.status = NodeMatch::Matched;
                if doc["proxies"][index] == replacement {
                    stats.unchanged += 1;
                } else {
                    stats.updated += 1;
                    changes.insert(index, replacement);
                }
            }
        }
        if stats.updated + stats.unchanged + stats.missing != 0 {
            sync.checked_at = Some(now_rfc3339_utc());
        }
        let changed_nodes = changes
            .values()
            .map(node_name)
            .map(|name| name.map(str::to_owned))
            .collect::<Result<_, _>>()?;
        let yaml = if changes.is_empty() {
            None
        } else {
            Some(splice::replace_nodes(&raw, doc, changes)?)
        };
        Ok(Candidate {
            stats,
            sync,
            yaml,
            changed_nodes,
        })
    }

    /// 由 cordd 在覆盖 Source、Index 和 Active 的 change_config 事务中调用。
    /// 有内容变更时，调用方须在提交事务前验证目标，并对当前激活配置应用一次。
    pub async fn apply_node_sync(
        &self,
        id: &str,
        op: NodeSyncOperation,
    ) -> Result<NodeSyncChange, BackendError> {
        let _guard = self.inner.io_lock.lock().await;
        let records = self.read_records_unlocked().await?;
        let (store, target) = (self.clone(), id.to_owned());
        let (mut records, candidate) = tokio::task::spawn_blocking(move || {
            let plan = store.prepare_nodes(&records, &target, &op)?;
            Ok::<_, BackendError>((records, plan))
        })
        .await
        .map_err(|_| invalid("Cannot prepare local node changes"))??;
        let record = records
            .iter_mut()
            .find(|r| r.id == id)
            .ok_or_else(|| invalid("Local profile missing"))?;
        let active = record.active;
        let changed =
            record.node_sync.as_ref() != Some(&candidate.sync) || candidate.yaml.is_some();
        record.node_sync = Some(candidate.sync);
        if candidate.yaml.is_some() {
            record.updated_at_rfc3339 = Some(now_rfc3339_utc());
        }
        validate_index(&records, false)?;
        if let Some(yaml) = candidate.yaml {
            let root = self.paths().state_dir.clone();
            let path = self.source_path(id)?;
            tokio::task::spawn_blocking(move || {
                atomic_write_no_symlink(&root, &path, yaml.as_bytes())
            })
            .await
            .map_err(|_| invalid("Cannot save managed profile"))??;
        }
        if changed {
            self.write_records_unlocked(&records).await?;
        }
        Ok(NodeSyncChange {
            stats: candidate.stats,
            changed_nodes: candidate.changed_nodes,
            active,
        })
    }
}
