use serde_yaml_ng::Value;

use crate::error::ProfileStoreError;

/// 规范化 `external-controller` 地址：去除可选 `http://`/`https://` 前缀与末尾斜杠。
pub(crate) fn normalize_controller_addr(addr: &str) -> Result<String, ProfileStoreError> {
    let trimmed = addr.trim();
    let without_scheme = trimmed
        .strip_prefix("http://")
        .or_else(|| trimmed.strip_prefix("https://"))
        .unwrap_or(trimmed);
    let normalized = without_scheme.trim_end_matches('/');
    if normalized.is_empty() {
        return Err(ProfileStoreError::InvalidInput {
            message: "controller_addr must not be empty".into(),
        });
    }
    Ok(normalized.to_owned())
}

/// 识别并拒绝 HTML 错误页等非 YAML 响应体，并校验顶层必须为非空 YAML Mapping。
pub(crate) fn validate_profile_yaml(
    raw: &str,
    content_type: Option<&str>,
) -> Result<Value, ProfileStoreError> {
    if let Some(ct) = content_type {
        let lower = ct.to_ascii_lowercase();
        if lower.contains("text/html") || lower.contains("application/xhtml") {
            return Err(ProfileStoreError::NonYamlResponse {
                content_type: Some(ct.to_owned()),
                message: "received HTML error page instead of YAML profile".into(),
            });
        }
    }

    let cleaned = raw.strip_prefix('\u{feff}').unwrap_or(raw);
    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        return Err(ProfileStoreError::InvalidYaml {
            message: "profile YAML content is empty".into(),
        });
    }

    let probe_lower = trimmed
        .chars()
        .take(64)
        .collect::<String>()
        .to_ascii_lowercase();
    if probe_lower.starts_with("<!doctype html")
        || probe_lower.starts_with("<html")
        || probe_lower.starts_with("<?xml")
    {
        return Err(ProfileStoreError::NonYamlResponse {
            content_type: content_type.map(ToOwned::to_owned),
            message: "body appears to be an HTML/XML page rather than YAML configuration".into(),
        });
    }

    let parsed: Value =
        serde_yaml_ng::from_str(cleaned).map_err(|err| ProfileStoreError::InvalidYaml {
            message: err.to_string(),
        })?;

    match &parsed {
        Value::Mapping(map) if !map.is_empty() => Ok(parsed),
        Value::Mapping(_) => Err(ProfileStoreError::InvalidYaml {
            message: "profile YAML root mapping must not be empty".into(),
        }),
        _ => Err(ProfileStoreError::NonYamlResponse {
            content_type: content_type.map(ToOwned::to_owned),
            message: "profile YAML root must be a key-value mapping".into(),
        }),
    }
}

/// 递归合并 YAML Mapping；标量与数组由覆写值整体替换。
pub(crate) fn deep_merge_yaml(base: &mut Value, override_val: Value) {
    match (base, override_val) {
        (Value::Mapping(base_map), Value::Mapping(override_map)) => {
            for (key, value) in override_map {
                if let Some(existing) = base_map.get_mut(&key) {
                    deep_merge_yaml(existing, value);
                } else {
                    base_map.insert(key, value);
                }
            }
        }
        (base_slot, override_val) => {
            *base_slot = override_val;
        }
    }
}

/// 合并原始订阅 YAML、可选 `overrides.yaml`，并强制锁定本地 `external-controller` 与 `secret`。
pub(crate) fn merge_and_protect_config(
    source_yaml: &str,
    overrides_yaml: Option<&str>,
    controller_addr: &str,
    controller_secret: &str,
) -> Result<String, ProfileStoreError> {
    let mut base = validate_profile_yaml(source_yaml, None)?;

    if let Some(raw_override) = overrides_yaml {
        let cleaned = raw_override
            .strip_prefix('\u{feff}')
            .unwrap_or(raw_override);
        if !cleaned.trim().is_empty() {
            let parsed_override: Value =
                serde_yaml_ng::from_str(cleaned).map_err(|err| ProfileStoreError::InvalidYaml {
                    message: format!("failed to parse overrides.yaml: {err}"),
                })?;
            match parsed_override {
                Value::Null => {}
                Value::Mapping(_) => deep_merge_yaml(&mut base, parsed_override),
                _ => {
                    return Err(ProfileStoreError::InvalidYaml {
                        message: "overrides.yaml root must be a YAML mapping".into(),
                    });
                }
            }
        }
    }

    let normalized_addr = normalize_controller_addr(controller_addr)?;
    let Value::Mapping(root_map) = &mut base else {
        return Err(ProfileStoreError::InvalidYaml {
            message: "merged configuration root must be a YAML mapping".into(),
        });
    };

    // 无论远端订阅或 overrides.yaml 如何编写，强制锁定本地控制面地址与密钥，避免激活后 TUI 失联或暴露控制面。
    root_map.insert(
        Value::String("external-controller".into()),
        Value::String(normalized_addr),
    );
    root_map.insert(
        Value::String("secret".into()),
        Value::String(controller_secret.to_owned()),
    );

    serde_yaml_ng::to_string(&base).map_err(|err| ProfileStoreError::InvalidYaml {
        message: format!("failed to serialize merged configuration: {err}"),
    })
}
