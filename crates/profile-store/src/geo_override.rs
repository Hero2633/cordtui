//! `overrides.yaml` 中 `geox-url` 子树的读写与校验封装（防符号链接、原子落盘）。
//! 保持 `overrides.yaml` 中其他所有配置键完整无损。

use std::collections::BTreeMap;
use std::path::Path;

use cordtui_domain::GeoAssetKind;
use serde_yaml_ng::{Mapping, Value};

use crate::error::ProfileStoreError;
use crate::fs_ops::{atomic_write_no_symlink, read_optional_string_no_symlink};

/// 校验自定义 Geo URL：仅接受非空 `http://` / `https://` 且不含空白或控制字符的链接。
pub fn validate_geo_url(raw: &str) -> Result<String, ProfileStoreError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(ProfileStoreError::InvalidInput {
            message: "geo URL must not be empty".into(),
        });
    }
    let Some((scheme, rest)) = trimmed.split_once("://") else {
        return Err(ProfileStoreError::InvalidInput {
            message: "geo URL must start with http:// or https://".into(),
        });
    };
    if !matches!(scheme, "http" | "https") {
        return Err(ProfileStoreError::InvalidInput {
            message: "geo URL scheme must be http or https".into(),
        });
    }
    if rest.is_empty() || trimmed.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(ProfileStoreError::InvalidInput {
            message: "geo URL contains invalid whitespace or control characters".into(),
        });
    }
    if reqwest::Url::parse(trimmed)
        .ok()
        .and_then(|url| url.host_str().map(str::to_owned))
        .is_none()
    {
        return Err(ProfileStoreError::InvalidInput {
            message: "invalid HTTP URL".into(),
        });
    }
    Ok(trimmed.to_owned())
}

/// 从 `overrides.yaml` 文本解析 `geox-url` 子映射（键为 `"mmdb"` / `"asn"` / `"geosite"`）。
pub fn parse_geox_url_override_yaml(
    raw: Option<&str>,
) -> Result<BTreeMap<GeoAssetKind, String>, ProfileStoreError> {
    let mut out = BTreeMap::new();
    let Some(text) = raw else {
        return Ok(out);
    };
    let cleaned = text.strip_prefix('\u{feff}').unwrap_or(text);
    if cleaned.trim().is_empty() {
        return Ok(out);
    }
    let parsed: Value =
        serde_yaml_ng::from_str(cleaned).map_err(|err| ProfileStoreError::InvalidYaml {
            message: format!("failed to parse overrides.yaml: {err}"),
        })?;
    let Some(root_map) = parsed.as_mapping() else {
        return Ok(out);
    };
    let Some(geox_map) = root_map
        .get(Value::String("geox-url".into()))
        .and_then(Value::as_mapping)
    else {
        return Ok(out);
    };

    for kind in GeoAssetKind::ALL {
        if let Some(url) = geox_map
            .get(Value::String(kind.override_key().into()))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            out.insert(kind, url.to_owned());
        }
    }
    Ok(out)
}

/// 在保留 `overrides.yaml` 其他顶层键的前提下，更新或清除 `geox-url.<kind>`。
pub fn apply_geox_url_override_yaml(
    raw: Option<&str>,
    kind: GeoAssetKind,
    url: Option<&str>,
) -> Result<String, ProfileStoreError> {
    let validated = match url.map(str::trim).filter(|s| !s.is_empty()) {
        Some(u) => Some(validate_geo_url(u)?),
        None => None,
    };

    let mut root = match raw {
        Some(text)
            if !text
                .strip_prefix('\u{feff}')
                .unwrap_or(text)
                .trim()
                .is_empty() =>
        {
            let cleaned = text.strip_prefix('\u{feff}').unwrap_or(text);
            let parsed: Value =
                serde_yaml_ng::from_str(cleaned).map_err(|err| ProfileStoreError::InvalidYaml {
                    message: format!("failed to parse overrides.yaml: {err}"),
                })?;
            match parsed {
                Value::Null => Value::Mapping(Mapping::new()),
                Value::Mapping(_) => parsed,
                _ => {
                    return Err(ProfileStoreError::InvalidYaml {
                        message: "overrides.yaml root must be a YAML mapping".into(),
                    });
                }
            }
        }
        _ => Value::Mapping(Mapping::new()),
    };

    let Value::Mapping(root_map) = &mut root else {
        return Err(ProfileStoreError::InvalidYaml {
            message: "overrides.yaml root must be a YAML mapping".into(),
        });
    };

    let geox_key = Value::String("geox-url".into());
    let item_key = Value::String(kind.override_key().into());

    match validated {
        Some(new_url) => match root_map.get_mut(&geox_key) {
            Some(Value::Mapping(geox_map)) => {
                geox_map.insert(item_key, Value::String(new_url));
            }
            _ => {
                let mut geox_map = Mapping::new();
                geox_map.insert(item_key, Value::String(new_url));
                root_map.insert(geox_key, Value::Mapping(geox_map));
            }
        },
        None => {
            if let Some(Value::Mapping(geox_map)) = root_map.get_mut(&geox_key) {
                geox_map.remove(&item_key);
                if geox_map.is_empty() {
                    root_map.remove(&geox_key);
                }
            }
        }
    }

    if root_map.is_empty() {
        return Ok(String::new());
    }
    serde_yaml_ng::to_string(&root).map_err(|err| ProfileStoreError::InvalidYaml {
        message: format!("failed to serialize overrides.yaml: {err}"),
    })
}

/// 从磁盘安全读取 `overrides.yaml` 中的 `geox-url` 覆写映射（拒绝符号链接）。
pub fn read_geox_url_overrides_file(
    anchor_root: &Path,
    overrides_path: &Path,
) -> Result<BTreeMap<GeoAssetKind, String>, ProfileStoreError> {
    let raw = read_optional_string_no_symlink(anchor_root, overrides_path)?;
    parse_geox_url_override_yaml(raw.as_deref())
}

/// 原子更新磁盘 `overrides.yaml` 中的单个 `geox-url` 键并返回更新后的映射。
pub fn write_geox_url_override_file(
    anchor_root: &Path,
    overrides_path: &Path,
    kind: GeoAssetKind,
    url: Option<&str>,
) -> Result<BTreeMap<GeoAssetKind, String>, ProfileStoreError> {
    let raw = read_optional_string_no_symlink(anchor_root, overrides_path)?;
    let updated = apply_geox_url_override_yaml(raw.as_deref(), kind, url)?;
    atomic_write_no_symlink(anchor_root, overrides_path, updated.as_bytes())?;
    parse_geox_url_override_yaml(Some(&updated))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn geox_url_override_preserves_other_keys_and_resets_cleanly() {
        let initial = "mixed-port: 7890\nallow-lan: false\n";
        let with_mmdb = apply_geox_url_override_yaml(
            Some(initial),
            GeoAssetKind::Mmdb,
            Some("https://example.com/geoip.metadb"),
        )
        .expect("apply mmdb url");
        let parsed = parse_geox_url_override_yaml(Some(&with_mmdb)).expect("parse");
        assert_eq!(
            parsed.get(&GeoAssetKind::Mmdb).map(String::as_str),
            Some("https://example.com/geoip.metadb")
        );
        assert!(with_mmdb.contains("mixed-port: 7890"));

        let cleared = apply_geox_url_override_yaml(Some(&with_mmdb), GeoAssetKind::Mmdb, None)
            .expect("clear mmdb url");
        let parsed2 = parse_geox_url_override_yaml(Some(&cleared)).expect("parse after clear");
        assert!(parsed2.is_empty());
        assert!(!cleared.contains("geox-url"));
        assert!(cleared.contains("mixed-port: 7890"));
    }

    #[test]
    fn geox_url_rejects_invalid_scheme_and_whitespace() {
        assert!(validate_geo_url("ftp://example.com/geoip.metadb").is_err());
        assert!(validate_geo_url("https://example.com/geo ip.metadb").is_err());
        assert!(validate_geo_url("   ").is_err());
        assert!(validate_geo_url("https://example.com/geosite.dat").is_ok());
    }
}
