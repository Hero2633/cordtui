//! `cordd` 持久化 Tailscale 配置存储（`<state_dir>/tailnet.json`，权限 `0600`）。
//!
//! 安全约定：
//! - `auth_key` 仅持久化于 `0600` 私有文件，严禁写入日志、严禁经 `ctl.sock` 回传明文；
//! - 自定义 `Debug` 实现始终脱敏 `auth_key`；
//! - 所有向调用方或日志输出的错误均须经过 [`redact_secret`] 过滤。

use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};

use cordtui_concord_ipc::types as ipc;
use cordtui_domain::{
    AuthKeyUpdate, BackendError, TailnetConfig, TailnetConfigUpdate, TailnetInboundPorts,
    validate_tailnet_control_url, validate_tailnet_dialer_proxy, validate_tailnet_inbound,
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use tracing::{debug, warn};

use crate::ledger::atomic_write_private_file;

/// 磁盘持久化的 Tailscale 配置（包含可选 `auth_key` 明文，权限固定 `0600`）。
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PersistedTailnetConfig {
    #[serde(default)]
    pub configured: bool,
    #[serde(default)]
    pub enable: bool,
    #[serde(default)]
    pub hostname: String,
    #[serde(default)]
    pub ephemeral: bool,
    #[serde(default)]
    pub accept_routes: bool,
    #[serde(default)]
    pub exit_node: String,
    #[serde(default)]
    pub exit_node_allow_lan_access: bool,
    #[serde(default)]
    pub control_url: String,
    #[serde(default)]
    pub auth_key: String,
    #[serde(default)]
    pub dialer_proxy: String,
    #[serde(default)]
    pub interface_name: String,
    #[serde(default)]
    pub routing_mark: u32,
    #[serde(default)]
    pub inbound: TailnetInboundPorts,
}

impl fmt::Debug for PersistedTailnetConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PersistedTailnetConfig")
            .field("configured", &self.configured)
            .field("enable", &self.enable)
            .field("hostname", &self.hostname)
            .field("ephemeral", &self.ephemeral)
            .field("accept_routes", &self.accept_routes)
            .field("exit_node", &self.exit_node)
            .field(
                "exit_node_allow_lan_access",
                &self.exit_node_allow_lan_access,
            )
            .field("control_url", &self.control_url)
            .field(
                "auth_key",
                if self.auth_key.is_empty() {
                    &""
                } else {
                    &"<redacted>"
                },
            )
            .field("dialer_proxy", &self.dialer_proxy)
            .field("interface_name", &self.interface_name)
            .field("routing_mark", &self.routing_mark)
            .field("inbound", &self.inbound)
            .finish()
    }
}

impl PersistedTailnetConfig {
    /// 转换为对外安全的 `TailnetConfig` 视图（绝不包含 `auth_key` 明文）。
    pub fn to_public(&self) -> TailnetConfig {
        TailnetConfig {
            enable: self.enable,
            hostname: self.hostname.clone(),
            ephemeral: self.ephemeral,
            accept_routes: self.accept_routes,
            exit_node: self.exit_node.clone(),
            exit_node_allow_lan_access: self.exit_node_allow_lan_access,
            control_url: self.control_url.clone(),
            has_auth_key: !self.auth_key.is_empty(),
            dialer_proxy: self.dialer_proxy.clone(),
            interface_name: self.interface_name.clone(),
            routing_mark: self.routing_mark,
            inbound: self.inbound.clone(),
            configured: self.configured,
        }
    }

    /// 校验并应用增量配置更新。
    pub fn apply_update(&mut self, update: TailnetConfigUpdate) -> Result<(), BackendError> {
        if let Some(url) = &update.control_url {
            validate_tailnet_control_url(url).map_err(|msg| rejected(msg.to_owned()))?;
        }
        if let Some(dp) = &update.dialer_proxy {
            validate_tailnet_dialer_proxy(dp).map_err(|msg| rejected(msg.to_owned()))?;
        }
        if let Some(inbound) = &update.inbound {
            validate_tailnet_inbound(inbound).map_err(rejected)?;
        }
        if let AuthKeyUpdate::Set(raw_key) = &update.auth_key {
            let trimmed = raw_key.trim();
            if trimmed.chars().any(char::is_whitespace) {
                return Err(rejected("auth-key must not contain whitespace".to_owned()));
            }
        }

        self.configured = true;
        if let Some(v) = update.enable {
            self.enable = v;
        }
        if let Some(v) = update.hostname {
            self.hostname = v.trim().to_owned();
        }
        if let Some(v) = update.ephemeral {
            self.ephemeral = v;
        }
        if let Some(v) = update.accept_routes {
            self.accept_routes = v;
        }
        if let Some(v) = update.exit_node {
            self.exit_node = v.trim().to_owned();
        }
        if let Some(v) = update.exit_node_allow_lan_access {
            self.exit_node_allow_lan_access = v;
        }
        if let Some(v) = update.control_url {
            self.control_url = v.trim().to_owned();
        }
        match update.auth_key {
            AuthKeyUpdate::Keep => {}
            AuthKeyUpdate::Set(raw) => {
                self.auth_key = raw.trim().to_owned();
            }
            AuthKeyUpdate::Clear => {
                self.auth_key.clear();
            }
        }
        if let Some(v) = update.dialer_proxy {
            self.dialer_proxy = v.trim().to_owned();
        }
        if let Some(v) = update.interface_name {
            self.interface_name = v.trim().to_owned();
        }
        if let Some(v) = update.routing_mark {
            self.routing_mark = v;
        }
        if let Some(v) = update.inbound {
            self.inbound = v;
        }
        Ok(())
    }

    /// 构造供上游 Concord `mesh.tailscale` 使用的 YAML 映射 JSON 对象。
    pub fn to_yaml_section_json(&self) -> Value {
        let mut map = Map::new();
        map.insert("enable".into(), Value::Bool(self.enable));
        if self.enable {
            if !self.hostname.is_empty() {
                map.insert("hostname".into(), Value::String(self.hostname.clone()));
            }
            if !self.auth_key.is_empty() {
                map.insert("auth-key".into(), Value::String(self.auth_key.clone()));
            }
            if !self.control_url.is_empty() {
                map.insert(
                    "control-url".into(),
                    Value::String(self.control_url.clone()),
                );
            }
            if self.ephemeral {
                map.insert("ephemeral".into(), Value::Bool(true));
            }
            if self.accept_routes {
                map.insert("accept-routes".into(), Value::Bool(true));
            }
            if !self.exit_node.is_empty() {
                map.insert("exit-node".into(), Value::String(self.exit_node.clone()));
            }
            if self.exit_node_allow_lan_access {
                map.insert("exit-node-allow-lan-access".into(), Value::Bool(true));
            }
            if !self.dialer_proxy.is_empty() {
                map.insert(
                    "dialer-proxy".into(),
                    Value::String(self.dialer_proxy.clone()),
                );
            }
            if !self.interface_name.is_empty() {
                map.insert(
                    "interface-name".into(),
                    Value::String(self.interface_name.clone()),
                );
            }
            if self.routing_mark > 0 {
                map.insert(
                    "routing-mark".into(),
                    Value::Number(serde_json::Number::from(self.routing_mark)),
                );
            }
        }
        Value::Object(map)
    }

    /// 构造传给 `config.apply` 顶层 `tailscaleInbound` 的端口表（宿主托管模式下内核仅从此读取入站端口）。
    pub fn to_ipc_inbound(&self) -> Option<ipc::TailscaleInbound> {
        if !self.configured || !self.enable {
            return None;
        }
        if self.inbound.tcp.is_empty() && self.inbound.udp.is_empty() {
            return None;
        }
        Some(ipc::TailscaleInbound {
            tcp: self.inbound.tcp.iter().map(|&p| i64::from(p)).collect(),
            udp: self.inbound.udp.iter().map(|&p| i64::from(p)).collect(),
        })
    }
}

/// 线程安全、原子落盘（`0600`）的 Tailscale 配置仓库。
#[derive(Clone)]
pub struct PersistentTailnetStore {
    path: PathBuf,
    inner: Arc<RwLock<PersistedTailnetConfig>>,
}

impl PersistentTailnetStore {
    /// 从 `<state_dir>/tailnet.json` 加载；文件不存在、为符号链接或损坏时回退默认值。
    pub fn load_or_default(path: PathBuf) -> Self {
        let loaded = match std::fs::symlink_metadata(&path) {
            Ok(meta) if meta.file_type().is_symlink() || meta.is_dir() => {
                warn!(
                    path = %path.display(),
                    "refusing symlink or directory tailnet config path; using defaults"
                );
                PersistedTailnetConfig::default()
            }
            Ok(_) => match std::fs::read_to_string(&path) {
                Ok(raw) if !raw.trim().is_empty() => {
                    match serde_json::from_str::<PersistedTailnetConfig>(&raw) {
                        Ok(parsed) => {
                            debug!(path = %path.display(), "loaded persisted tailnet config");
                            parsed
                        }
                        Err(err) => {
                            warn!(
                                path = %path.display(),
                                error = %err,
                                "persisted tailnet config corrupted; using defaults"
                            );
                            PersistedTailnetConfig::default()
                        }
                    }
                }
                Ok(_) => PersistedTailnetConfig::default(),
                Err(err) => {
                    warn!(
                        path = %path.display(),
                        error = %err,
                        "failed to read persisted tailnet config; using defaults"
                    );
                    PersistedTailnetConfig::default()
                }
            },
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                PersistedTailnetConfig::default()
            }
            Err(err) => {
                warn!(
                    path = %path.display(),
                    error = %err,
                    "failed to stat persisted tailnet config; using defaults"
                );
                PersistedTailnetConfig::default()
            }
        };

        Self {
            path,
            inner: Arc::new(RwLock::new(loaded)),
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub(crate) fn restore_snapshot(&self, cfg: PersistedTailnetConfig) {
        *self.inner.write().unwrap_or_else(|e| e.into_inner()) = cfg;
    }

    pub fn snapshot(&self) -> PersistedTailnetConfig {
        self.inner
            .read()
            .map(|guard| guard.clone())
            .unwrap_or_else(|poisoned| poisoned.into_inner().clone())
    }

    pub fn public_config(&self) -> TailnetConfig {
        self.snapshot().to_public()
    }

    /// 原子写入内存与磁盘（权限固定 `0600`，避免同组用户读取 `auth_key`）。
    pub async fn save(&self, cfg: PersistedTailnetConfig) -> std::io::Result<()> {
        let payload = serde_json::to_vec_pretty(&cfg)
            .map_err(|err| std::io::Error::new(std::io::ErrorKind::InvalidData, err))?;
        let path = self.path.clone();
        tokio::task::spawn_blocking(move || atomic_write_private_file(&path, &payload, 0o600))
            .await
            .map_err(std::io::Error::other)??;

        self.restore_snapshot(cfg);
        Ok(())
    }
}

/// 将任意错误文本中可能出现的 `auth_key` 原文替换为 `<redacted>`，避免通过报错回显密钥。
pub fn redact_secret(text: &str, secret: &str) -> String {
    if secret.is_empty() {
        return text.to_owned();
    }
    text.replace(secret, "<redacted>")
}

/// 脱敏 `BackendError` 中携带的 `auth_key` 原文。
pub fn redact_backend_error(err: BackendError, secret: &str) -> BackendError {
    if secret.is_empty() {
        return err;
    }
    match err {
        BackendError::Unauthorized { message } => BackendError::Unauthorized {
            message: redact_secret(&message, secret),
        },
        BackendError::Unreachable { message } => BackendError::Unreachable {
            message: redact_secret(&message, secret),
        },
        BackendError::Protocol { message } => BackendError::Protocol {
            message: redact_secret(&message, secret),
        },
        BackendError::Rejected {
            status,
            code,
            message,
        } => BackendError::Rejected {
            status,
            code,
            message: redact_secret(&message, secret),
        },
        BackendError::StreamClosed { message } => BackendError::StreamClosed {
            message: redact_secret(&message, secret),
        },
        BackendError::Internal { message } => BackendError::Internal {
            message: redact_secret(&message, secret),
        },
        other => other,
    }
}

fn rejected(message: String) -> BackendError {
    BackendError::Rejected {
        status: None,
        code: Some("invalid_params".to_owned()),
        message,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn persisted_config_redacts_auth_key_in_debug_and_public_view() {
        let secret = "tskey-auth-super-secret-example";
        let mut cfg = PersistedTailnetConfig::default();
        cfg.apply_update(TailnetConfigUpdate {
            enable: Some(true),
            hostname: Some("server-a".into()),
            auth_key: AuthKeyUpdate::Set(secret.into()),
            control_url: Some("https://headscale.example.com".into()),
            inbound: Some(TailnetInboundPorts {
                tcp: vec![22, 8080],
                udp: vec![41641],
            }),
            ..TailnetConfigUpdate::default()
        })
        .expect("valid update");

        let dbg = format!("{cfg:?}");
        assert!(!dbg.contains(secret), "Debug output must redact auth_key");
        assert!(dbg.contains("<redacted>"));

        let public = cfg.to_public();
        assert!(public.has_auth_key);
        let pub_json = serde_json::to_string(&public).expect("serialize public config");
        assert!(!pub_json.contains(secret));

        let err = BackendError::Rejected {
            status: None,
            code: Some("rejected".into()),
            message: format!("invalid token {secret} supplied"),
        };
        let redacted = redact_backend_error(err, secret);
        assert!(!redacted.to_string().contains(secret));
        assert!(redacted.to_string().contains("<redacted>"));
    }

    #[test]
    fn config_update_rejects_invalid_url_dialer_and_inbound_ports() {
        let mut cfg = PersistedTailnetConfig::default();
        assert!(
            cfg.apply_update(TailnetConfigUpdate {
                control_url: Some("headscale.example.com".into()),
                ..TailnetConfigUpdate::default()
            })
            .is_err()
        );
        assert!(
            cfg.apply_update(TailnetConfigUpdate {
                dialer_proxy: Some("TAILSCALE".into()),
                ..TailnetConfigUpdate::default()
            })
            .is_err()
        );
        assert!(
            cfg.apply_update(TailnetConfigUpdate {
                inbound: Some(TailnetInboundPorts {
                    tcp: vec![1, 22],
                    udp: vec![],
                }),
                ..TailnetConfigUpdate::default()
            })
            .is_err()
        );
        assert!(
            cfg.apply_update(TailnetConfigUpdate {
                auth_key: AuthKeyUpdate::Set("bad key".into()),
                ..TailnetConfigUpdate::default()
            })
            .is_err()
        );
    }

    #[test]
    fn yaml_section_and_ipc_inbound_match_upstream_keys() {
        let mut cfg = PersistedTailnetConfig::default();
        cfg.apply_update(TailnetConfigUpdate {
            enable: Some(true),
            hostname: Some("edge-01".into()),
            ephemeral: Some(true),
            accept_routes: Some(true),
            exit_node_allow_lan_access: Some(true),
            control_url: Some("https://hs.example.com:8443".into()),
            dialer_proxy: Some("PROXY".into()),
            interface_name: Some("eth0".into()),
            routing_mark: Some(42),
            inbound: Some(TailnetInboundPorts {
                tcp: vec![22],
                udp: vec![41641],
            }),
            ..TailnetConfigUpdate::default()
        })
        .expect("valid update");

        let yaml = cfg.to_yaml_section_json();
        assert_eq!(yaml["enable"], true);
        assert_eq!(yaml["hostname"], "edge-01");
        assert_eq!(yaml["ephemeral"], true);
        assert_eq!(yaml["accept-routes"], true);
        assert_eq!(yaml["exit-node-allow-lan-access"], true);
        assert_eq!(yaml["control-url"], "https://hs.example.com:8443");
        assert_eq!(yaml["dialer-proxy"], "PROXY");
        assert_eq!(yaml["interface-name"], "eth0");
        assert_eq!(yaml["routing-mark"], 42);
        assert!(yaml.get("auth-key").is_none());

        let inbound = cfg.to_ipc_inbound().expect("inbound present");
        assert_eq!(inbound.tcp, vec![22]);
        assert_eq!(inbound.udp, vec![41641]);
    }

    #[test]
    fn keep_preserves_and_clear_removes_auth_key() {
        let mut cfg = PersistedTailnetConfig::default();
        cfg.apply_update(TailnetConfigUpdate {
            auth_key: AuthKeyUpdate::Set("tskey-auth-abc".into()),
            ..TailnetConfigUpdate::default()
        })
        .expect("set key");
        assert_eq!(cfg.auth_key, "tskey-auth-abc");

        cfg.apply_update(TailnetConfigUpdate {
            hostname: Some("node-2".into()),
            auth_key: AuthKeyUpdate::Keep,
            ..TailnetConfigUpdate::default()
        })
        .expect("keep key");
        assert_eq!(cfg.auth_key, "tskey-auth-abc");

        cfg.apply_update(TailnetConfigUpdate {
            auth_key: AuthKeyUpdate::Clear,
            ..TailnetConfigUpdate::default()
        })
        .expect("clear key");
        assert!(cfg.auth_key.is_empty());
    }
}
