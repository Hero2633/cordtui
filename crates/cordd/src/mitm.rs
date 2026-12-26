//! `cordd` 侧 MITM 系统信任库只读检测、CA PEM 安全导出与模块/校验转换工具。
//!
//! 安全边界：
//! - 信任库检测仅以只读方式扫描 Linux 常见 CA Bundle，不执行提权脚本或修改系统目录；
//! - CA 导出拒绝空路径、`..` 路径穿越与符号链接目标；
//! - 上游 Concord IPC 不提供 CA 删除接口，因此移除动作仅返回发行版对应手动命令引导。

use std::path::{Component, Path, PathBuf};

use cordtui_concord_ipc::types as ipc;
use cordtui_domain::{
    BackendError, MitmBodyPreview, MitmCaInfo, MitmExchangeAction, MitmExchangeDetail,
    MitmExchangeRoute, MitmModuleResourceStatus, MitmModuleStatus, MitmScriptRunResult,
    MitmTrustCheck, MitmTrustState, MitmValidationIssue,
};

use crate::ledger::atomic_write_private_file;

/// 常见 Linux CA 根证书汇总包路径（与 Go/OpenSSL/FlClash Linux 探测范围对齐）。
const LINUX_CA_BUNDLES: &[&str] = &[
    "/etc/ssl/certs/ca-certificates.crt",
    "/etc/pki/tls/certs/ca-bundle.crt",
    "/etc/ssl/ca-bundle.pem",
    "/etc/pki/tls/cacert.pem",
    "/etc/pki/ca-trust/extracted/pem/tls-ca-bundle.pem",
    "/etc/ssl/cert.pem",
];

/// 按发行版锚点目录生成安全的手动安装/移除命令引导（不自动执行提权）。
pub fn linux_trust_hints() -> (String, String) {
    if Path::new("/etc/pki/ca-trust/source/anchors").is_dir() {
        (
            "sudo install -m 0644 <ca.pem> /etc/pki/ca-trust/source/anchors/cordtui-mitm-ca.crt && sudo update-ca-trust extract".into(),
            "sudo rm -f /etc/pki/ca-trust/source/anchors/cordtui-mitm-ca.crt && sudo update-ca-trust extract".into(),
        )
    } else if Path::new("/etc/ca-certificates/trust-source/anchors").is_dir() {
        (
            "sudo install -m 0644 <ca.pem> /etc/ca-certificates/trust-source/anchors/cordtui-mitm-ca.crt && sudo update-ca-trust extract".into(),
            "sudo rm -f /etc/ca-certificates/trust-source/anchors/cordtui-mitm-ca.crt && sudo update-ca-trust extract".into(),
        )
    } else if Path::new("/etc/pki/trust/anchors").is_dir() {
        (
            "sudo install -m 0644 <ca.pem> /etc/pki/trust/anchors/cordtui-mitm-ca.crt && sudo update-ca-certificates".into(),
            "sudo rm -f /etc/pki/trust/anchors/cordtui-mitm-ca.crt && sudo update-ca-certificates".into(),
        )
    } else {
        (
            "sudo install -m 0644 <ca.pem> /usr/local/share/ca-certificates/cordtui-mitm-ca.crt && sudo update-ca-certificates".into(),
            "sudo rm -f /usr/local/share/ca-certificates/cordtui-mitm-ca.crt && sudo update-ca-certificates".into(),
        )
    }
}

/// 归一化 PEM 正文 Base64 字符序列，屏蔽换行宽度与 CRLF/LF 差异。
fn normalize_pem_body(pem: &str) -> String {
    pem.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with("-----"))
        .collect()
}

/// 只读检查指定 CA PEM 是否已出现在系统 CA Bundle 列表中。
pub fn check_ca_trust_in_bundles(ca: Option<&MitmCaInfo>, bundle_paths: &[&str]) -> MitmTrustCheck {
    let (install_hint, remove_hint) = linux_trust_hints();
    let Some(ca) = ca else {
        return MitmTrustCheck {
            state: MitmTrustState::NotGenerated,
            checked_bundles: Vec::new(),
            matched_bundle: None,
            install_hint,
            remove_hint,
            detail: Some("no MITM CA generated yet".into()),
        };
    };
    let Some(pem) = ca.pem.as_deref().filter(|p| !p.trim().is_empty()) else {
        return MitmTrustCheck {
            state: MitmTrustState::Unknown,
            checked_bundles: Vec::new(),
            matched_bundle: None,
            install_hint,
            remove_hint,
            detail: Some("core returned CA metadata without PEM body".into()),
        };
    };

    let needle = normalize_pem_body(pem);
    if needle.is_empty() {
        return MitmTrustCheck {
            state: MitmTrustState::Unknown,
            checked_bundles: Vec::new(),
            matched_bundle: None,
            install_hint,
            remove_hint,
            detail: Some("CA PEM body is empty".into()),
        };
    }

    let mut checked = Vec::new();
    let mut matched = None;
    for path_str in bundle_paths {
        let path = Path::new(path_str);
        if !path.is_file() {
            continue;
        }
        checked.push((*path_str).to_owned());
        if let Ok(content) = std::fs::read_to_string(path) {
            if bundle_contains_cert(&content, &needle) {
                matched = Some((*path_str).to_owned());
                break;
            }
        }
    }

    let (state, detail) = match &matched {
        Some(bundle) => (
            MitmTrustState::Trusted,
            Some(format!("CA certificate found in {bundle}")),
        ),
        None if checked.is_empty() => (
            MitmTrustState::Unknown,
            Some("no standard Linux CA bundle file found".into()),
        ),
        None => (
            MitmTrustState::NotInstalled,
            Some("CA certificate not found in checked system CA bundles".into()),
        ),
    };

    MitmTrustCheck {
        state,
        checked_bundles: checked,
        matched_bundle: matched,
        install_hint,
        remove_hint,
        detail,
    }
}

fn bundle_contains_cert(bundle_pem: &str, needle_body: &str) -> bool {
    let mut current = String::new();
    let mut inside = false;
    for raw_line in bundle_pem.lines() {
        let line = raw_line.trim();
        if line.starts_with("-----BEGIN CERTIFICATE-----") {
            current.clear();
            inside = true;
            continue;
        }
        if line.starts_with("-----END CERTIFICATE-----") {
            if inside && current == needle_body {
                return true;
            }
            inside = false;
            current.clear();
            continue;
        }
        if inside && !line.is_empty() {
            current.push_str(line);
        }
    }
    false
}

/// 扫描默认 Linux CA Bundle 列表并返回信任检查结果。
pub fn check_linux_ca_trust(ca: Option<&MitmCaInfo>) -> MitmTrustCheck {
    check_ca_trust_in_bundles(ca, LINUX_CA_BUNDLES)
}

/// 安全导出 CA PEM 到目标文件：拒绝空路径、`..` 穿越与符号链接。
pub fn export_ca_pem(raw_path: &str, pem: &str) -> Result<PathBuf, BackendError> {
    let trimmed = raw_path.trim();
    if trimmed.is_empty() {
        return Err(BackendError::Rejected {
            status: Some(400),
            code: None,
            message: "export path must not be empty".into(),
        });
    }
    let path = PathBuf::from(trimmed);
    if path.components().any(|c| matches!(c, Component::ParentDir)) {
        return Err(BackendError::Rejected {
            status: Some(400),
            code: None,
            message: "export path must not contain '..' traversal".into(),
        });
    }
    if pem.trim().is_empty() {
        return Err(BackendError::Rejected {
            status: Some(400),
            code: None,
            message: "no CA PEM available to export".into(),
        });
    }

    // 根证书 PEM 属于公开证书材料（不含私钥），使用 0644 便于管理员安装到系统信任库。
    atomic_write_private_file(&path, pem.as_bytes(), 0o644).map_err(|err| {
        BackendError::Internal {
            message: format!("failed to export CA PEM to '{}': {err}", path.display()),
        }
    })?;
    Ok(path)
}

pub fn validate_result_to_domain(res: &ipc::MitmValidateResult) -> Vec<MitmValidationIssue> {
    let mut out = Vec::new();
    for (list, issues) in &res.issues {
        for issue in issues {
            let kind = serde_json::to_value(issue.kind)
                .ok()
                .and_then(|v| v.as_str().map(ToOwned::to_owned))
                .unwrap_or_else(|| "invalid".into());
            out.push(MitmValidationIssue {
                list: list.clone(),
                index: issue.index,
                kind,
                message: issue.message.clone(),
            });
        }
    }
    out
}

pub fn module_status_from_ipc(list: &ipc::MitmModuleStatusList) -> Vec<MitmModuleStatus> {
    list.modules
        .iter()
        .map(|m| {
            let problem = m.problem.as_ref().map(|p| match p {
                ipc::MitmModuleProblem::Unreadable { detail } => format!("unreadable: {detail}"),
                ipc::MitmModuleProblem::Duplicate => "duplicate module name".into(),
            });
            let off_reason = m.off.map(|o| match o {
                ipc::MitmModuleOff::Requirement => "requirement not satisfied".into(),
                ipc::MitmModuleOff::RequirementUnreadable => "requirement unreadable".into(),
            });
            let resources = m
                .resources
                .iter()
                .map(|r| {
                    let kind = serde_json::to_value(r.kind)
                        .ok()
                        .and_then(|v| v.as_str().map(ToOwned::to_owned))
                        .unwrap_or_else(|| "other".into());
                    let state = serde_json::to_value(r.state)
                        .ok()
                        .and_then(|v| v.as_str().map(ToOwned::to_owned))
                        .unwrap_or_else(|| "missing".into());
                    let error = r.error.as_ref().map(|e| {
                        if let Some(status) = e.status {
                            format!("HTTP {status}: {}", e.detail)
                        } else {
                            e.detail.clone()
                        }
                    });
                    MitmModuleResourceStatus {
                        url: r.url.clone(),
                        kind,
                        state,
                        file: r.file.clone(),
                        error,
                        lines: r.lines.clone(),
                    }
                })
                .collect();
            let refused_rules = m
                .refused_rules
                .iter()
                .map(|r| format!("L{}: {}", r.line, r.detail))
                .collect();

            MitmModuleStatus {
                name: m.name.clone(),
                enabled: m.enabled,
                in_force: m.in_force,
                problem,
                off_reason,
                resources,
                refused_rules,
            }
        })
        .collect()
}

pub fn script_result_from_ipc(name: &str, res: &ipc::MitmScriptResult) -> MitmScriptRunResult {
    MitmScriptRunResult {
        name: name.to_owned(),
        logs: res.result.logs.clone(),
        result: res.result.result.clone(),
        error: res.result.error.clone(),
    }
}

pub fn exchange_detail_from_ipc(ex: &ipc::MitmExchange) -> MitmExchangeDetail {
    let flatten_headers = |map: &std::collections::BTreeMap<String, Vec<String>>| {
        let mut out = Vec::new();
        for (k, vals) in map {
            out.push((k.clone(), vals.join(", ")));
        }
        out
    };
    let request_headers = flatten_headers(&ex.request_header);
    let response_headers = ex
        .response_header
        .as_ref()
        .map(flatten_headers)
        .unwrap_or_default();
    let actions = ex
        .actions
        .iter()
        .map(|a| MitmExchangeAction {
            kind: a.kind.clone(),
            phase: (!a.phase.is_empty()).then(|| a.phase.clone()),
            detail: (!a.detail.is_empty()).then(|| a.detail.clone()),
            module: (!a.module.is_empty()).then(|| a.module.clone()),
        })
        .collect();
    let route = ex.route.as_ref().map(|r| MitmExchangeRoute {
        rule: (!r.rule.is_empty()).then(|| r.rule.clone()),
        rule_payload: (!r.rule_payload.is_empty()).then(|| r.rule_payload.clone()),
        chains: r.chains.clone(),
    });

    MitmExchangeDetail {
        id: ex.id,
        method: ex.method.clone(),
        url: ex.url.clone(),
        original_url: (!ex.original_url.is_empty()).then(|| ex.original_url.clone()),
        host: ex.host.clone(),
        path: ex.path.clone(),
        proto: ex.proto.clone(),
        status: (ex.status > 0)
            .then(|| u16::try_from(ex.status).ok())
            .flatten(),
        reason: (!ex.reason.is_empty()).then(|| ex.reason.clone()),
        duration_ms: (ex.duration >= 0)
            .then(|| u32::try_from(ex.duration).ok())
            .flatten(),
        ttfb_ms: (ex.ttfb >= 0)
            .then(|| u32::try_from(ex.ttfb).ok())
            .flatten(),
        request_size: u64::try_from(ex.request_size).unwrap_or(0),
        response_size: u64::try_from(ex.response_size).unwrap_or(0),
        content_type: (!ex.content_type.is_empty()).then(|| ex.content_type.clone()),
        rewritten: ex.rewritten,
        connection_id: ex.connection_id,
        process: ex
            .app
            .as_ref()
            .filter(|a| !a.process.is_empty())
            .map(|a| a.process.clone()),
        error: (!ex.error.is_empty()).then(|| ex.error.clone()),
        start: (!ex.start.is_empty()).then(|| ex.start.clone()),
        request_headers,
        response_headers,
        actions,
        route,
    }
}

/// 预览正文最大字节数（4 KiB），防止巨型响应体撑爆 TUI 渲染内存。
const BODY_PREVIEW_MAX_BYTES: usize = 4096;

/// 零依赖标准 Base64 解码（忽略空白字符，非法字符返回 `None`）。
fn decode_base64_standard(input: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(input.len() * 3 / 4);
    let mut buf = [0u8; 4];
    let mut len = 0usize;
    let mut pad = 0usize;

    for b in input.bytes() {
        if b.is_ascii_whitespace() {
            continue;
        }
        if b == b'=' {
            pad += 1;
            buf[len] = 0;
            len += 1;
        } else {
            if pad > 0 {
                return None;
            }
            let val = match b {
                b'A'..=b'Z' => b - b'A',
                b'a'..=b'z' => b - b'a' + 26,
                b'0'..=b'9' => b - b'0' + 52,
                b'+' => 62,
                b'/' => 63,
                _ => return None,
            };
            buf[len] = val;
            len += 1;
        }
        if len == 4 {
            out.push((buf[0] << 2) | (buf[1] >> 4));
            if pad < 2 {
                out.push((buf[1] << 4) | (buf[2] >> 2));
            }
            if pad == 0 {
                out.push((buf[2] << 6) | buf[3]);
            }
            len = 0;
            pad = 0;
        }
    }
    if len != 0 {
        return None;
    }
    Some(out)
}

pub fn body_preview_from_ipc(body: &ipc::MitmBody) -> MitmBodyPreview {
    let raw = decode_base64_standard(&body.data).unwrap_or_default();
    let size_bytes = raw.len();
    let encoding = (!body.encoding.is_empty()).then(|| body.encoding.clone());
    let slice_len = raw.len().min(BODY_PREVIEW_MAX_BYTES);
    let truncated = body.truncated || raw.len() > BODY_PREVIEW_MAX_BYTES;

    let sample = &raw[..slice_len];
    let is_binary = sample
        .iter()
        .any(|&b| b == 0 || (b < 0x09) || (b > 0x0D && b < 0x20));
    let text_preview = if is_binary {
        format!("<binary {size_bytes} bytes>")
    } else {
        match std::str::from_utf8(sample) {
            Ok(s) => s.to_owned(),
            Err(_) => String::from_utf8_lossy(sample).into_owned(),
        }
    };

    MitmBodyPreview {
        text_preview,
        size_bytes,
        truncated,
        encoding,
        is_binary,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trust_check_detects_matching_cert_across_line_wraps() {
        let dir =
            std::env::temp_dir().join(format!("cordtui-mitm-trust-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create temp dir");
        let bundle = dir.join("bundle.crt");
        std::fs::write(
            &bundle,
            "-----BEGIN CERTIFICATE-----\nQUJD\nREVG\n-----END CERTIFICATE-----\n",
        )
        .expect("write bundle");

        let ca = MitmCaInfo {
            installed: true,
            pem: Some("-----BEGIN CERTIFICATE-----\nQUJDREVG\n-----END CERTIFICATE-----\n".into()),
            ..MitmCaInfo::default()
        };
        let bundle_str = bundle.to_string_lossy().to_string();
        let res = check_ca_trust_in_bundles(Some(&ca), &[&bundle_str]);
        assert_eq!(res.state, MitmTrustState::Trusted);
        assert_eq!(res.matched_bundle.as_deref(), Some(bundle_str.as_str()));

        let other = MitmCaInfo {
            installed: true,
            pem: Some("-----BEGIN CERTIFICATE-----\nWFla\n-----END CERTIFICATE-----\n".into()),
            ..MitmCaInfo::default()
        };
        let res_miss = check_ca_trust_in_bundles(Some(&other), &[&bundle_str]);
        assert_eq!(res_miss.state, MitmTrustState::NotInstalled);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn export_ca_rejects_traversal_and_empty_path() {
        assert!(export_ca_pem("", "PEM").is_err());
        assert!(export_ca_pem("../escape.pem", "PEM").is_err());
    }

    #[test]
    fn body_preview_decodes_utf8_and_flags_binary() {
        let text_body = ipc::MitmBody {
            data: "aGVsbG8gd29ybGQ=".into(),
            truncated: false,
            encoding: String::new(),
        };
        let preview = body_preview_from_ipc(&text_body);
        assert_eq!(preview.text_preview, "hello world");
        assert_eq!(preview.size_bytes, 11);
        assert!(!preview.is_binary);
        assert!(!preview.truncated);

        let bin_body = ipc::MitmBody {
            data: "AAECAw==".into(),
            truncated: true,
            encoding: "gzip".into(),
        };
        let bin_preview = body_preview_from_ipc(&bin_body);
        assert!(bin_preview.is_binary);
        assert!(bin_preview.truncated);
        assert_eq!(bin_preview.encoding.as_deref(), Some("gzip"));
    }
}
