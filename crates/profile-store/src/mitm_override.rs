//! `overrides.yaml` 中 `mitm` 配置段的只读解析与无损增量更新封装。
//!
//! 之所以将 MITM 主机名与 4 项高级开关写入 `overrides.yaml` 而非仅调用 `config.patch`，
//! 是因为上游 Concord 的 `config.patch`（`Options`）仅暴露 `mitmCapture` 与 `mitmTrustedCa`，
//! 而 `hostname`、`skip-server-cert-verify`、`auto-quic-block`、`h2`、`decrypt-tls`、`ca-fingerprint`
//! 均属于订阅 YAML 的 `mitm:` 节。

use std::path::Path;

use cordtui_domain::MitmConfig;
use serde_yaml_ng::{Mapping, Value};

use crate::error::ProfileStoreError;
use crate::fs_ops::{atomic_write_no_symlink, read_optional_string_no_symlink};

/// 从 `overrides.yaml` 字符串解析 `mitm` 节；缺失时返回 `MitmConfig::default()`。
pub fn parse_mitm_override_yaml(
    raw_override: Option<&str>,
) -> Result<MitmConfig, ProfileStoreError> {
    let Some(raw) = raw_override else {
        return Ok(MitmConfig::default());
    };
    let cleaned = raw.strip_prefix('\u{feff}').unwrap_or(raw);
    if cleaned.trim().is_empty() {
        return Ok(MitmConfig::default());
    }
    let root: Value =
        serde_yaml_ng::from_str(cleaned).map_err(|err| ProfileStoreError::InvalidYaml {
            message: format!("failed to parse overrides.yaml: {err}"),
        })?;
    let Some(root_map) = root.as_mapping() else {
        return Ok(MitmConfig::default());
    };
    let Some(mitm_map) = root_map
        .get(Value::String("mitm".into()))
        .and_then(Value::as_mapping)
    else {
        return Ok(MitmConfig::default());
    };

    let mut cfg = MitmConfig::default();
    if let Some(v) = mitm_map
        .get(Value::String("enable".into()))
        .and_then(Value::as_bool)
    {
        cfg.enable = v;
    }
    if let Some(seq) = mitm_map
        .get(Value::String("hostname".into()))
        .and_then(Value::as_sequence)
    {
        cfg.hostname = seq
            .iter()
            .filter_map(Value::as_str)
            .map(ToOwned::to_owned)
            .collect();
    }
    if let Some(v) = mitm_map
        .get(Value::String("skip-server-cert-verify".into()))
        .and_then(Value::as_bool)
    {
        cfg.skip_server_cert_verify = v;
    }
    if let Some(v) = mitm_map
        .get(Value::String("auto-quic-block".into()))
        .and_then(Value::as_bool)
    {
        cfg.auto_quic_block = v;
    }
    if let Some(v) = mitm_map
        .get(Value::String("h2".into()))
        .and_then(Value::as_bool)
    {
        cfg.h2 = v;
    }
    let decrypt_tls = mitm_map
        .get(Value::String("decrypt-tls".into()))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let ca_fp = mitm_map
        .get(Value::String("ca-fingerprint".into()))
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim();
    // 与 FlClash/Concord 约定对齐：仅当允许解密且未绑定 CA 指纹时视为 decryptUntrusted。
    cfg.decrypt_untrusted = decrypt_tls && ca_fp.is_empty();
    Ok(cfg)
}

/// 将 `MitmConfig` 增量写入现有 `overrides.yaml` 文本，保留其他顶级键与 `mitm` 下未托管字段。
pub fn apply_mitm_override_yaml(
    raw_override: Option<&str>,
    config: &MitmConfig,
    trusted_ca_fingerprint: Option<&str>,
) -> Result<String, ProfileStoreError> {
    let mut root_map = match raw_override {
        Some(raw) => {
            let cleaned = raw.strip_prefix('\u{feff}').unwrap_or(raw);
            if cleaned.trim().is_empty() {
                Mapping::new()
            } else {
                let parsed: Value = serde_yaml_ng::from_str(cleaned).map_err(|err| {
                    ProfileStoreError::InvalidYaml {
                        message: format!("failed to parse overrides.yaml: {err}"),
                    }
                })?;
                match parsed {
                    Value::Null => Mapping::new(),
                    Value::Mapping(map) => map,
                    _ => {
                        return Err(ProfileStoreError::InvalidYaml {
                            message: "overrides.yaml root must be a YAML mapping".into(),
                        });
                    }
                }
            }
        }
        None => Mapping::new(),
    };

    let mitm_key = Value::String("mitm".into());
    let mut mitm_map = root_map
        .remove(&mitm_key)
        .and_then(|v| match v {
            Value::Mapping(map) => Some(map),
            _ => None,
        })
        .unwrap_or_default();

    mitm_map.insert(Value::String("enable".into()), Value::Bool(config.enable));
    let host_values: Vec<Value> = config
        .hostname
        .iter()
        .map(|h| h.trim())
        .filter(|h| !h.is_empty())
        .map(|h| Value::String(h.to_owned()))
        .collect();
    mitm_map.insert(
        Value::String("hostname".into()),
        Value::Sequence(host_values),
    );
    mitm_map.insert(
        Value::String("skip-server-cert-verify".into()),
        Value::Bool(config.skip_server_cert_verify),
    );
    mitm_map.insert(
        Value::String("auto-quic-block".into()),
        Value::Bool(config.auto_quic_block),
    );
    mitm_map.insert(Value::String("h2".into()), Value::Bool(config.h2));

    let trusted_fp = trusted_ca_fingerprint
        .map(str::trim)
        .filter(|s| !s.is_empty());
    if config.decrypt_untrusted {
        mitm_map.insert(Value::String("decrypt-tls".into()), Value::Bool(true));
        mitm_map.remove(Value::String("ca-fingerprint".into()));
    } else if let Some(fp) = trusted_fp {
        mitm_map.insert(Value::String("decrypt-tls".into()), Value::Bool(true));
        mitm_map.insert(
            Value::String("ca-fingerprint".into()),
            Value::String(fp.to_owned()),
        );
    } else {
        mitm_map.insert(Value::String("decrypt-tls".into()), Value::Bool(false));
        mitm_map.remove(Value::String("ca-fingerprint".into()));
    }

    root_map.insert(mitm_key, Value::Mapping(mitm_map));
    serde_yaml_ng::to_string(&Value::Mapping(root_map)).map_err(|err| {
        ProfileStoreError::InvalidYaml {
            message: format!("failed to serialize overrides.yaml: {err}"),
        }
    })
}

/// 拒绝符号链接地读取 `<config_dir>/overrides.yaml` 中的 `mitm` 节。
pub fn read_mitm_override_file(config_dir: &Path) -> Result<MitmConfig, ProfileStoreError> {
    let path = config_dir.join("overrides.yaml");
    let raw = read_optional_string_no_symlink(config_dir, &path)?;
    parse_mitm_override_yaml(raw.as_deref())
}

/// 原子更新 `<config_dir>/overrides.yaml` 中的 `mitm` 节并保留其余覆写键。
pub fn write_mitm_override_file(
    config_dir: &Path,
    config: &MitmConfig,
    trusted_ca_fingerprint: Option<&str>,
) -> Result<(), ProfileStoreError> {
    let path = config_dir.join("overrides.yaml");
    let existing = read_optional_string_no_symlink(config_dir, &path)?;
    let updated = apply_mitm_override_yaml(existing.as_deref(), config, trusted_ca_fingerprint)?;
    atomic_write_no_symlink(config_dir, &path, updated.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_preserves_unrelated_override_keys() {
        let initial = r#"
dns:
  enable: true
mitm:
  url-rewrite:
    - "^https://example.com/a https://example.com/b 302"
"#;
        let cfg = MitmConfig {
            enable: true,
            hostname: vec!["api.example.com".into(), "-skip.example.com".into()],
            skip_server_cert_verify: true,
            auto_quic_block: false,
            h2: true,
            decrypt_untrusted: false,
        };
        let rendered = apply_mitm_override_yaml(Some(initial), &cfg, Some("AA:BB:CC"))
            .expect("apply mitm override");
        assert!(rendered.contains("dns:"));
        assert!(rendered.contains("url-rewrite:"));
        assert!(rendered.contains("ca-fingerprint: AA:BB:CC"));

        let parsed = parse_mitm_override_yaml(Some(&rendered)).expect("parse mitm override");
        assert_eq!(parsed, cfg);
    }

    #[test]
    fn decrypt_untrusted_sets_decrypt_tls_and_clears_fingerprint() {
        let cfg = MitmConfig {
            enable: true,
            decrypt_untrusted: true,
            ..MitmConfig::default()
        };
        let rendered = apply_mitm_override_yaml(None, &cfg, Some("AA:BB:CC")).expect("render");
        assert!(rendered.contains("decrypt-tls: true"));
        assert!(!rendered.contains("ca-fingerprint"));

        let parsed = parse_mitm_override_yaml(Some(&rendered)).expect("parse");
        assert!(parsed.decrypt_untrusted);
    }
}
