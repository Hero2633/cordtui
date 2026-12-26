mod candidate;
mod splice;
pub use candidate::{NodeSyncChange, NodeSyncOperation};

use std::collections::{BTreeMap, BTreeSet};

use cordtui_domain::{BackendError, NodeBinding, NodeSource, NodeSourcePage, NodeSyncView};
use serde_yaml_ng::Value;

use super::{FileProfileStore, StoredProfileRecord};
use crate::ProfileStoreError;
use crate::fs_ops::validate_profile_id;
use crate::fs_ops::{compute_sha256_hex, read_optional_string_no_symlink};
use crate::merge::validate_profile_yaml;

fn invalid(message: &str) -> ProfileStoreError {
    ProfileStoreError::InvalidInput {
        message: message.into(),
    }
}

pub(crate) fn validate_index(
    records: &[StoredProfileRecord],
    restoring: bool,
) -> Result<(), ProfileStoreError> {
    if !records.iter().any(|r| r.node_sync.is_some()) {
        return Ok(());
    }
    let remote: BTreeMap<_, _> = records
        .iter()
        .map(|r| (r.id.as_str(), r.source_url.is_some()))
        .collect();
    if remote.len() != records.len() {
        return Err(invalid("Duplicate profile IDs in node sync index"));
    }
    for record in records {
        let Some(sync) = &record.node_sync else {
            continue;
        };
        if record.source_url.is_some() {
            return Err(invalid("Only a local profile can use node sync"));
        }
        let mut selected = BTreeSet::new();
        for id in &sync.sources {
            validate_profile_id(id)?;
            if !selected.insert(id.as_str()) {
                return Err(invalid("Duplicate node sync source"));
            }
            match remote.get(id.as_str()) {
                Some(true) => {}
                None if restoring => {}
                _ => return Err(invalid("Node sync sources must be remote profiles")),
            }
        }
        for (name, binding) in &sync.bindings {
            if !selected.contains(binding.source_id.as_str()) {
                return Err(invalid("Node binding references an unselected source"));
            }
            if !valid_name(name) || !valid_name(&binding.upstream) {
                return Err(invalid("Invalid node name in binding"));
            }
        }
    }
    Ok(())
}

fn valid_name(name: &str) -> bool {
    !name.trim().is_empty() && !name.chars().any(char::is_control)
}

/// 合并完成后才能判断 ID 和托管源是否都存在。绝不使用显示名替代丢失的 ID。
pub(crate) fn repair_restored_index(
    records: &mut [StoredProfileRecord],
    available: &BTreeSet<String>,
    warnings: &mut Vec<String>,
) -> Result<(), ProfileStoreError> {
    validate_index(records, true)?;
    let remote: BTreeSet<String> = records
        .iter()
        .filter(|r| r.source_url.is_some() && available.contains(&r.id))
        .map(|r| r.id.clone())
        .collect();
    let (mut sources, mut bindings) = (0, 0);
    for sync in records.iter_mut().filter_map(|r| r.node_sync.as_mut()) {
        let before = (sync.sources.len(), sync.bindings.len());
        sync.sources.retain(|id| remote.contains(id));
        sync.bindings
            .retain(|_, binding| remote.contains(&binding.source_id));
        sources += before.0 - sync.sources.len();
        bindings += before.1 - sync.bindings.len();
    }
    if sources != 0 {
        warnings.push(format!(
            "Node sync removed {sources} unavailable source reference(s) and {bindings} binding(s)"
        ));
    }
    Ok(())
}

fn nodes(doc: &Value) -> Result<&[Value], ProfileStoreError> {
    match doc.get("proxies") {
        None | Some(Value::Null) => Ok(&[]),
        Some(Value::Sequence(items)) => Ok(items),
        _ => Err(invalid("Static proxies must be a list")),
    }
}

fn node_name(item: &Value) -> Result<&str, ProfileStoreError> {
    item.get("name")
        .and_then(Value::as_str)
        .filter(|n| valid_name(n))
        .ok_or_else(|| invalid("A static proxy needs a valid text name"))
}

fn node_names(doc: &Value, local: bool) -> Result<Vec<String>, ProfileStoreError> {
    let mut seen = BTreeSet::new();
    let mut names = Vec::new();
    // 上游列表倒序去重再翻转，保留最后一条定义的原始位置。
    for node in nodes(doc)?.iter().rev() {
        let name = node_name(node)?;
        if seen.insert(name) {
            names.push(name.to_owned());
        } else if local {
            return Err(invalid(
                "Duplicate local node name. Rename duplicates before syncing",
            ));
        }
    }
    names.reverse();
    Ok(names)
}

fn parse_managed(raw: &str) -> Result<Value, ProfileStoreError> {
    validate_profile_yaml(raw, None)
        .map_err(|_| invalid("Invalid managed YAML. Check the profile before syncing"))
}

fn local_record<'a>(
    records: &'a [StoredProfileRecord],
    id: &str,
) -> Result<&'a StoredProfileRecord, ProfileStoreError> {
    records
        .iter()
        .find(|r| r.id == id && r.source_url.is_none())
        .ok_or_else(|| invalid("Node sync requires an existing local profile"))
}

fn remote_record<'a>(
    records: &'a [StoredProfileRecord],
    id: &str,
) -> Result<&'a StoredProfileRecord, ProfileStoreError> {
    records
        .iter()
        .find(|r| r.id == id && r.source_url.is_some())
        .ok_or_else(|| invalid("Choose an existing remote subscription"))
}

fn bounded<T: serde::Serialize>(response: T) -> Result<T, ProfileStoreError> {
    // 为 ctl.sock 的 64 MiB 帧预留封装和操作结果空间。
    if serde_json::to_vec(&response)
        .map_err(|_| invalid("Invalid node sync response"))?
        .len()
        > 32 * 1024 * 1024
    {
        return Err(invalid(
            "Too many node names to display. Split the profile before syncing",
        ));
    }
    Ok(response)
}

pub(super) fn deletion_impact(
    records: &[StoredProfileRecord],
    id: &str,
) -> Result<Option<cordtui_domain::NodeSyncImpact>, ProfileStoreError> {
    let source = records
        .iter()
        .find(|r| r.id == id)
        .ok_or_else(|| ProfileStoreError::NotFound { id: id.into() })?;
    let mut targets = Vec::new();
    let mut affected = Vec::new();
    for record in records {
        if let Some(sync) = &record.node_sync
            && sync.sources.iter().any(|s| s == id)
        {
            let bindings: Vec<_> = sync
                .bindings
                .iter()
                .filter(|(_, b)| b.source_id == id)
                .collect();
            targets.push(cordtui_domain::BindingImpact {
                id: record.id.clone(),
                name: record.name.clone(),
                bindings: bindings.len(),
            });
            affected.push((&record.id, &record.name, bindings));
        }
    }
    if targets.is_empty() {
        return Ok(None);
    }
    let metadata =
        serde_json::to_vec(&(source, affected)).map_err(|_| invalid("Invalid node bindings"))?;
    Ok(Some(cordtui_domain::NodeSyncImpact {
        version: compute_sha256_hex(&metadata),
        targets,
    }))
}

pub(super) fn unlink_for_deletion(
    records: &mut [StoredProfileRecord],
    id: &str,
    version: Option<String>,
) -> Result<(), BackendError> {
    let impact = deletion_impact(records, id)?;
    if impact.as_ref().map(|i| &i.version) != version.as_ref() {
        return Err(BackendError::Rejected {
            status: Some(409),
            code: Some("confirm_node_unlink".into()),
            message: "Review the current node bindings and confirm deletion again".into(),
        });
    }
    for sync in records.iter_mut().filter_map(|p| p.node_sync.as_mut()) {
        sync.sources.retain(|s| s != id);
        sync.bindings.retain(|_, b| b.source_id != id);
    }
    Ok(())
}

pub(super) fn validate_feed(
    records: &[StoredProfileRecord],
    id: &str,
    yaml: &str,
) -> Result<(), ProfileStoreError> {
    if records
        .iter()
        .filter_map(|r| r.node_sync.as_ref())
        .any(|s| s.sources.iter().any(|source| source == id))
    {
        node_names(&parse_managed(yaml)?, false)?;
    }
    Ok(())
}

impl FileProfileStore {
    /// 缺失标志只属于当前本地配置。暂停保留最近一次检查，解除或重新匹配后自然清除。
    pub async fn active_missing_nodes(&self) -> Result<BTreeSet<String>, BackendError> {
        let _guard = self.inner.io_lock.lock().await;
        let sync = self
            .read_records_unlocked()
            .await?
            .into_iter()
            .find(|r| r.active && r.source_url.is_none())
            .and_then(|r| r.node_sync);
        Ok(sync
            .into_iter()
            .flat_map(|s| s.bindings)
            .filter(|(_, binding)| binding.status == cordtui_domain::NodeMatch::Missing)
            .map(|(local, _)| local)
            .collect())
    }

    /// 持有控制面写锁时从最新索引决定依赖集合，避免下载过程中确认的暂停失效。
    pub async fn node_sync_targets(
        &self,
        updated: &BTreeSet<String>,
    ) -> Result<Vec<(String, bool)>, BackendError> {
        let _guard = self.inner.io_lock.lock().await;
        let records = self.read_records_unlocked().await?;
        Ok(records
            .iter()
            .filter(|r| {
                r.node_sync.as_ref().is_some_and(|s| {
                    s.enabled
                        && s.bindings
                            .values()
                            .any(|b| b.enabled && updated.contains(&b.source_id))
                })
            })
            .map(|r| (r.id.clone(), r.active))
            .collect())
    }

    fn managed_yaml(&self, id: &str) -> Result<String, ProfileStoreError> {
        read_optional_string_no_symlink(&self.paths().state_dir, &self.source_path(id)?)?
            .ok_or_else(|| invalid("Managed profile missing. Update the source and retry"))
    }

    pub async fn node_sync_sources(
        &self,
        source: Option<String>,
        offset: usize,
        limit: usize,
    ) -> Result<NodeSourcePage, BackendError> {
        let _guard = self.inner.io_lock.lock().await;
        let records = self.read_records_unlocked().await?;
        let store = self.clone();
        tokio::task::spawn_blocking(move || {
            let sources = records
                .iter()
                .filter(|r| r.source_url.is_some())
                .map(|r| NodeSource {
                    id: r.id.clone(),
                    name: r.name.clone(),
                })
                .collect();
            let names = match source {
                None => vec![],
                Some(id) => {
                    remote_record(&records, &id)?;
                    node_names(&parse_managed(&store.managed_yaml(&id)?)?, false)?
                }
            };
            let total = names.len();
            let nodes = names
                .into_iter()
                .skip(offset)
                .take(limit.clamp(1, 512))
                .collect();
            bounded(NodeSourcePage {
                sources,
                nodes,
                offset,
                total,
            })
        })
        .await
        .map_err(|_| invalid("Cannot read node sync sources"))?
        .map_err(Into::into)
    }

    pub async fn node_sync_view(
        &self,
        id: &str,
        preview: Option<Vec<String>>,
    ) -> Result<NodeSyncView, BackendError> {
        let _guard = self.inner.io_lock.lock().await;
        let records = self.read_records_unlocked().await?;
        let (store, id) = (self.clone(), id.to_owned());
        tokio::task::spawn_blocking(move || store.view_sync(&records, &id, preview))
            .await
            .map_err(|_| invalid("Cannot load node sync preview"))?
            .map_err(Into::into)
    }

    fn view_sync(
        &self,
        records: &[StoredProfileRecord],
        id: &str,
        preview: Option<Vec<String>>,
    ) -> Result<NodeSyncView, ProfileStoreError> {
        let target = local_record(records, id)?;
        let raw = self.managed_yaml(id)?;
        let local_nodes = node_names(&parse_managed(&raw)?, true)?;
        let mut sync = target.node_sync.clone().unwrap_or_default();
        let suggest = preview.is_some();
        if let Some(ids) = preview {
            sync.sources = ids;
        }
        let mut inputs = vec![fingerprint(target, &raw)?];
        let mut selected = BTreeSet::new();
        let mut matches = BTreeMap::new();
        for source in &sync.sources {
            if !selected.insert(source.as_str()) {
                return Err(invalid("Choose each source only once"));
            }
            let remote = remote_record(records, source)?;
            let yaml = self.managed_yaml(source)?;
            inputs.push(fingerprint(remote, &yaml)?);
            if suggest {
                for name in node_names(&parse_managed(&yaml)?, false)? {
                    matches.insert(name, source);
                }
            }
        }
        let mut suggested = Vec::new();
        if suggest {
            for name in &local_nodes {
                if !sync.bindings.contains_key(name)
                    && let Some(source) = matches.get(name)
                {
                    sync.bindings.insert(
                        name.clone(),
                        NodeBinding::new((*source).clone(), name.clone()),
                    );
                    suggested.push(name.clone());
                }
            }
        }
        // 移除已用来源只解除受影响关联，不在同一预览下悄悄改投其他同名来源。
        let mut unlinked = Vec::new();
        sync.bindings.retain(|local, binding| {
            let keep = selected.contains(binding.source_id.as_str());
            if !keep {
                unlinked.push(local.clone());
            }
            keep
        });
        bounded(NodeSyncView {
            id: id.into(),
            local_nodes,
            version: compute_sha256_hex(inputs.concat().as_bytes()),
            sync,
            suggested,
            unlinked,
        })
    }
}

fn fingerprint(record: &StoredProfileRecord, yaml: &str) -> Result<String, ProfileStoreError> {
    // 选组只改变独立的手选偏好。提交关联时在最新索引上合并，切换线路不应令预览过期。
    let metadata = serde_json::to_vec(&(&record.entry, &record.extension, &record.node_sync))
        .map_err(|_| invalid("Invalid profile record"))?;
    Ok(compute_sha256_hex(&metadata) + &compute_sha256_hex(yaml.as_bytes()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reject_cycles_unselected_sources_and_unexpected_binding_fields() {
        let mut index = serde_json::json!([
            {"id":"remote", "name":"Source", "active":false,"source_url":"https://example.com/feed"},
            {"id":"local", "name":"Target", "active":true,"node_sync":{
                "enabled":true,"sources":["remote"],
                "bindings":{"Name":{"source_id":"remote","upstream":"Alias","enabled":true}}
            }}
        ]);
        let valid = |index: &serde_json::Value| {
            let records: Vec<StoredProfileRecord> =
                serde_json::from_value(index.clone()).expect("decode");
            validate_index(&records, false).is_ok()
        };
        assert!(valid(&index));
        index[0]["source_url"] = serde_json::Value::Null;
        assert!(!valid(&index));
        index[1]["node_sync"]["sources"] = serde_json::json!(["local"]);
        assert!(!valid(&index));
        index[1]["node_sync"]["sources"] = serde_json::json!([]);
        assert!(!valid(&index));
        index[1]["node_sync"]["bindings"]["Name"]["server"] = "example.com".into();
        assert!(serde_json::from_value::<Vec<StoredProfileRecord>>(index).is_err());
    }
}
