use std::collections::{BTreeMap, BTreeSet};

use super::StoredProfileRecord;
use crate::ProfileStoreError;
use crate::fs_ops::validate_profile_id;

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
