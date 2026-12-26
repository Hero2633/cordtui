use serde_yaml_ng::Value;

use crate::error::ProfileStoreError;

/// 宿主机守护进程托管模式下始终剥离的外部 HTTP/TLS/IPC 控制器配置键，
/// 避免远端订阅或覆写文件意外暴露未鉴权监听端口。
const STRIPPED_CONTROLLER_KEYS: &[&str] = &[
    "external-controller",
    "external-controller-tls",
    "external-controller-unix",
    "external-controller-pipe",
    "secret",
];

/// 识别并拒绝 HTML 错误页等非 YAML 响应体，并校验顶层必须为非空 YAML Mapping。
///
/// 部分 PHP/V2Board 订阅接口在 HTTP 200 时会返回 `Content-Type: text/html; charset=UTF-8`，
/// 但响应正文实际为合法 Clash YAML；因此不再仅凭 `Content-Type` 直接拒收，而是优先识别正文
/// HTML/XML 特征并尝试解析 YAML Mapping，仅在正文为 HTML 或非合法 Mapping 时拒绝。
pub(crate) fn validate_profile_yaml(
    raw: &str,
    content_type: Option<&str>,
) -> Result<Value, ProfileStoreError> {
    let is_html_content_type = content_type.is_some_and(|ct| {
        let lower = ct.to_ascii_lowercase();
        lower.contains("text/html") || lower.contains("application/xhtml")
    });

    let cleaned = raw.strip_prefix('\u{feff}').unwrap_or(raw);
    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        return Err(ProfileStoreError::InvalidYaml {
            message: "profile YAML content is empty".into(),
        });
    }

    if looks_like_markup(trimmed) {
        return Err(ProfileStoreError::NonYamlResponse {
            content_type: content_type.map(ToOwned::to_owned),
            message: "body appears to be an HTML/XML page rather than YAML configuration".into(),
        });
    }

    let parsed: Value = serde_yaml_ng::from_str(cleaned).map_err(|err| {
        if is_html_content_type {
            ProfileStoreError::NonYamlResponse {
                content_type: content_type.map(ToOwned::to_owned),
                message: format!("HTML response body is not valid YAML configuration: {err}"),
            }
        } else {
            ProfileStoreError::InvalidYaml {
                message: err.to_string(),
            }
        }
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

fn looks_like_markup(trimmed: &str) -> bool {
    let probe_lower = trimmed
        .chars()
        .take(256)
        .collect::<String>()
        .to_ascii_lowercase();
    const MARKUP_PREFIXES: &[&str] = &[
        "<!doctype html",
        "<!doctype ",
        "<!--",
        "<html",
        "<head",
        "<body",
        "<script",
        "<?xml",
    ];
    if MARKUP_PREFIXES
        .iter()
        .any(|prefix| probe_lower.starts_with(prefix))
    {
        return true;
    }

    // 拦截其他以 HTML 标签开头的错误片段（如 `<div class="err">error: ...</div>`），
    // 防止文本中含 `: ` 时被 YAML 解析器误识别为单键 Mapping。
    let bytes = probe_lower.as_bytes();
    bytes.len() >= 3
        && bytes[0] == b'<'
        && bytes[1].is_ascii_alphabetic()
        && probe_lower.contains('>')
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

/// 合并原始订阅 YAML 与可选 `overrides.yaml`，并始终剥离所有外部控制器配置键。
pub(crate) fn merge_and_strip_external_controllers(
    source_yaml: &str,
    overrides_yaml: Option<&str>,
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

    let Value::Mapping(root_map) = &mut base else {
        return Err(ProfileStoreError::InvalidYaml {
            message: "merged configuration root must be a YAML mapping".into(),
        });
    };

    // 仅通过受控 Unix Socket IPC 与 Concord 通信，始终剥离外部控制器相关键防止订阅注入暴露端口。
    for key in STRIPPED_CONTROLLER_KEYS {
        root_map.remove(Value::String((*key).into()));
    }

    serde_yaml_ng::to_string(&base).map_err(|err| ProfileStoreError::InvalidYaml {
        message: format!("failed to serialize merged configuration: {err}"),
    })
}

/// 将 `cordd` 管理的 `mesh.tailscale` 配置映射整体覆写进已合并的 YAML 配置文本，
/// 同时剥离任何外部控制器字段；`tailscale_json` 为 `serde_json::Value::Object`。
///
/// 采用整体替换 `mesh.tailscale` 子树（而非深合并），确保清空 `auth-key` / `control-url` /
/// `hostname` / `exit-node` / `dialer-proxy` 时不会残留旧订阅 YAML 中的同名键。
pub fn apply_tailscale_overlay(
    base_yaml: &str,
    tailscale_json: &serde_json::Value,
) -> Result<String, ProfileStoreError> {
    let cleaned = base_yaml.strip_prefix('\u{feff}').unwrap_or(base_yaml);
    let mut root: Value =
        serde_yaml_ng::from_str(cleaned).map_err(|err| ProfileStoreError::InvalidYaml {
            message: format!("failed to parse active YAML for tailscale overlay: {err}"),
        })?;
    let tailscale_yaml: Value =
        serde_yaml_ng::to_value(tailscale_json).map_err(|err| ProfileStoreError::InvalidYaml {
            message: format!("failed to encode tailscale overlay: {err}"),
        })?;

    let Value::Mapping(root_map) = &mut root else {
        return Err(ProfileStoreError::InvalidYaml {
            message: "active YAML root must be a mapping".into(),
        });
    };

    let mesh_key = Value::String("mesh".into());
    let ts_key = Value::String("tailscale".into());
    match root_map.get_mut(&mesh_key) {
        Some(Value::Mapping(mesh_map)) => {
            mesh_map.insert(ts_key, tailscale_yaml);
        }
        _ => {
            let mut mesh_map = serde_yaml_ng::Mapping::new();
            mesh_map.insert(ts_key, tailscale_yaml);
            root_map.insert(mesh_key, Value::Mapping(mesh_map));
        }
    }

    for key in STRIPPED_CONTROLLER_KEYS {
        root_map.remove(Value::String((*key).into()));
    }

    serde_yaml_ng::to_string(&root).map_err(|err| ProfileStoreError::InvalidYaml {
        message: format!("failed to serialize YAML with tailscale overlay: {err}"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn allows_valid_yaml_even_with_text_html_content_type() {
        let yaml =
            "\u{feff}mixed-port: 7890\nmode: rule\nproxies:\n  - name: demo\n    type: direct\n";
        let value = validate_profile_yaml(yaml, Some("text/html; charset=UTF-8"))
            .expect("valid Clash YAML with text/html header should succeed");
        assert_eq!(value.get("mode").and_then(Value::as_str), Some("rule"));
    }

    #[test]
    fn rejects_html_pages_and_markup_snippets_regardless_of_bom_or_whitespace() {
        let html_samples = [
            "<!DOCTYPE html><html><body>Expired</body></html>",
            "\u{feff}  \n  <html lang=\"en\"><body>403</body></html>",
            "<head><title>Login</title></head>",
            "<body>Service Unavailable</body>",
            "<script>window.location='/login'</script>",
            "<?xml version=\"1.0\"?><error>denied</error>",
            "<div class=\"err\">error: invalid token</div>",
            "Subscription expired",
        ];

        for sample in html_samples {
            let err = validate_profile_yaml(sample, Some("text/html; charset=UTF-8"))
                .expect_err("HTML or non-mapping body must be rejected");
            assert!(
                matches!(err, ProfileStoreError::NonYamlResponse { .. }),
                "expected NonYamlResponse for sample {sample:?}, got {err:?}"
            );
        }
    }

    #[test]
    fn preserves_invalid_yaml_error_for_non_html_broken_yaml() {
        let err = validate_profile_yaml("mixed-port: [unclosed", Some("application/yaml"))
            .expect_err("broken yaml must fail");
        assert!(matches!(err, ProfileStoreError::InvalidYaml { .. }));
    }

    #[test]
    fn tailscale_overlay_replaces_section_and_strips_controllers() {
        let base = "mixed-port: 7890\nexternal-controller: 127.0.0.1:9090\nmesh:\n  tailscale:\n    enable: true\n    auth-key: old-key\n    hostname: old-host\n";
        let overlay = serde_json::json!({
            "enable": true,
            "hostname": "new-host",
            "accept-routes": true
        });
        let merged = apply_tailscale_overlay(base, &overlay).expect("overlay succeeds");
        let parsed: Value = serde_yaml_ng::from_str(&merged).expect("parse merged yaml");
        assert!(parsed.get("external-controller").is_none());
        let ts = parsed
            .get("mesh")
            .and_then(|m| m.get("tailscale"))
            .expect("mesh.tailscale present");
        assert_eq!(ts.get("enable").and_then(Value::as_bool), Some(true));
        assert_eq!(ts.get("hostname").and_then(Value::as_str), Some("new-host"));
        assert_eq!(ts.get("accept-routes").and_then(Value::as_bool), Some(true));
        assert!(
            ts.get("auth-key").is_none(),
            "cleared auth-key must not linger"
        );
    }
}
