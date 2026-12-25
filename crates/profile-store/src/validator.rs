use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use cordtui_domain::{ProfileValidationReport, ValidationWarning};
use serde::Deserialize;
use tokio::process::Command;

use crate::error::ProfileStoreError;

const VALIDATION_TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Debug, Deserialize)]
struct ConcordValidateOk {
    #[serde(default)]
    warnings: Vec<RawValidationWarning>,
}

#[derive(Debug, Deserialize)]
struct RawValidationWarning {
    #[serde(default)]
    level: String,
    #[serde(default)]
    code: String,
    #[serde(default)]
    path: String,
    #[serde(default)]
    message: String,
}

#[derive(Debug, Deserialize)]
struct ConcordValidateErr {
    error: String,
}

/// 异步执行 `<concord_bin> -t -c <config_path>` 并解析结构化 JSON 输出。
pub(crate) async fn run_concord_validate(
    concord_bin: &Path,
    config_path: &Path,
) -> Result<ProfileValidationReport, ProfileStoreError> {
    let mut command = Command::new(concord_bin);
    command
        .arg("-t")
        .arg("-c")
        .arg(config_path)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);

    let child = command
        .spawn()
        .map_err(|err| ProfileStoreError::ValidatorUnavailable {
            path: concord_bin.to_path_buf(),
            message: err.to_string(),
        })?;

    let output = tokio::time::timeout(VALIDATION_TIMEOUT, child.wait_with_output())
        .await
        .map_err(|_| ProfileStoreError::ValidationFailed {
            exit_code: None,
            message: format!(
                "concord -t timed out after {}s",
                VALIDATION_TIMEOUT.as_secs()
            ),
        })?
        .map_err(|err| ProfileStoreError::ValidatorUnavailable {
            path: concord_bin.to_path_buf(),
            message: err.to_string(),
        })?;

    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);

    if output.status.success() {
        parse_ok_output(&stdout)
    } else {
        let message = parse_error_output(&stdout, &stderr, output.status.code());
        Err(ProfileStoreError::ValidationFailed {
            exit_code: output.status.code(),
            message,
        })
    }
}

fn parse_ok_output(stdout: &str) -> Result<ProfileValidationReport, ProfileStoreError> {
    let trimmed = stdout.trim();
    if trimmed.is_empty() {
        return Ok(ProfileValidationReport::default());
    }

    let parsed = serde_json::from_str::<ConcordValidateOk>(trimmed).or_else(|primary_err| {
        trimmed
            .lines()
            .rev()
            .map(str::trim)
            .find(|line| !line.is_empty())
            .ok_or(primary_err)
            .and_then(serde_json::from_str::<ConcordValidateOk>)
    });

    let ok = parsed.map_err(|err| ProfileStoreError::ValidatorProtocol {
        message: format!("invalid JSON from concord -t: {err}"),
    })?;

    let warnings = ok
        .warnings
        .into_iter()
        .map(|w| ValidationWarning {
            level: w.level,
            code: w.code,
            path: w.path,
            message: w.message,
        })
        .collect();

    Ok(ProfileValidationReport { warnings })
}

fn parse_error_output(stdout: &str, stderr: &str, exit_code: Option<i32>) -> String {
    for stream in [stdout, stderr] {
        let trimmed = stream.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Ok(err) = serde_json::from_str::<ConcordValidateErr>(trimmed) {
            if !err.error.trim().is_empty() {
                return err.error;
            }
        }
        if let Some(last_line) = trimmed.lines().rev().map(str::trim).find(|l| !l.is_empty()) {
            if let Ok(err) = serde_json::from_str::<ConcordValidateErr>(last_line) {
                if !err.error.trim().is_empty() {
                    return err.error;
                }
            }
        }
    }

    let fallback = if !stderr.trim().is_empty() {
        stderr.trim()
    } else if !stdout.trim().is_empty() {
        stdout.trim()
    } else {
        ""
    };

    if !fallback.is_empty() {
        fallback.to_owned()
    } else {
        match exit_code {
            Some(code) => format!("validation failed with exit code {code}"),
            None => "validation process terminated by signal".into(),
        }
    }
}
