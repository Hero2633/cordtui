use std::path::PathBuf;

use cordtui_domain::BackendError;
use thiserror::Error;

/// `crates/profile-store` 内部结构化错误类型，最终通过 `From` 映射为领域 `BackendError`。
#[derive(Debug, Error)]
pub enum ProfileStoreError {
    #[error("profile not found: {id}")]
    NotFound { id: String },

    #[error("invalid profile store input: {message}")]
    InvalidInput { message: String },

    #[error("invalid YAML configuration: {message}")]
    InvalidYaml { message: String },

    #[error(
        "remote subscription returned non-YAML content (content-type={content_type:?}): {message}"
    )]
    NonYamlResponse {
        content_type: Option<String>,
        message: String,
    },

    #[error("local profile '{id}' has no source_url and cannot be updated remotely")]
    LocalProfileNotUpdatable { id: String },

    #[error("refusing to follow symlink at '{path}'")]
    SymlinkRejected { path: PathBuf },

    #[error("permission denied accessing '{path}': {message}")]
    PermissionDenied { path: PathBuf, message: String },

    #[error("concord -t validation failed (exit_code={exit_code:?}): {message}")]
    ValidationFailed {
        exit_code: Option<i32>,
        message: String,
    },

    #[error("failed to execute concord validator '{path}': {message}")]
    ValidatorUnavailable { path: PathBuf, message: String },

    #[error("failed to parse concord -t JSON output: {message}")]
    ValidatorProtocol { message: String },

    #[error("HTTP request failed with status {status}: {message}")]
    HttpStatus { status: u16, message: String },

    #[error("HTTP request timed out after {timeout_ms}ms")]
    HttpTimeout { timeout_ms: u64 },

    #[error("HTTP request failed: {message}")]
    HttpUnreachable { message: String },

    #[error("filesystem error at '{path:?}': {source}")]
    Io {
        path: Option<PathBuf>,
        #[source]
        source: std::io::Error,
    },

    #[error("failed to serialize or deserialize profile index JSON: {message}")]
    Json { message: String },
}

impl ProfileStoreError {
    // 解析器的原始错误可能包含令牌或密码。仅向客户端传递位置。
    pub(crate) fn yaml_syntax(err: serde_yaml_ng::Error) -> Self {
        Self::InvalidYaml {
            message: match err.location() {
                Some(at) => format!("invalid YAML at line {} column {}", at.line(), at.column()),
                None => "invalid YAML".into(),
            },
        }
    }

    pub(crate) fn from_io(path: impl Into<PathBuf>, source: std::io::Error) -> Self {
        let path = path.into();
        if source.kind() == std::io::ErrorKind::PermissionDenied {
            Self::PermissionDenied {
                message: source.to_string(),
                path,
            }
        } else {
            Self::Io {
                path: Some(path),
                source,
            }
        }
    }
}

impl From<ProfileStoreError> for BackendError {
    fn from(err: ProfileStoreError) -> Self {
        match err {
            ProfileStoreError::NotFound { id } => BackendError::Rejected {
                status: Some(404),
                code: Some("profile_not_found".into()),
                message: format!("profile '{id}' not found"),
            },
            ProfileStoreError::InvalidInput { message } => BackendError::Rejected {
                status: Some(400),
                code: Some("invalid_input".into()),
                message,
            },
            ProfileStoreError::InvalidYaml { message } => BackendError::Rejected {
                status: Some(422),
                code: Some("invalid_yaml".into()),
                message,
            },
            ProfileStoreError::NonYamlResponse {
                content_type,
                message,
            } => BackendError::Rejected {
                status: Some(422),
                code: Some("invalid_subscription_content".into()),
                message: match content_type {
                    Some(ct) => format!("{message} (content-type: {ct})"),
                    None => message,
                },
            },
            ProfileStoreError::LocalProfileNotUpdatable { id } => BackendError::Rejected {
                status: Some(400),
                code: Some("local_profile_not_updatable".into()),
                message: format!("local profile '{id}' cannot be updated from a remote URL"),
            },
            ProfileStoreError::SymlinkRejected { path } => BackendError::Rejected {
                status: None,
                code: Some("symlink_rejected".into()),
                message: format!("refusing to follow symlink at '{}'", path.display()),
            },
            ProfileStoreError::PermissionDenied { path, message } => BackendError::Rejected {
                status: Some(403),
                code: Some("permission_denied".into()),
                message: format!("permission denied at '{}': {message}", path.display()),
            },
            ProfileStoreError::ValidationFailed { exit_code, message } => BackendError::Rejected {
                status: None,
                code: Some("validation_failed".into()),
                message: match exit_code {
                    Some(code) => format!("concord -t failed (exit {code}): {message}"),
                    None => format!("concord -t failed: {message}"),
                },
            },
            ProfileStoreError::ValidatorUnavailable { path, message } => BackendError::Internal {
                message: format!("failed to run validator '{}': {message}", path.display()),
            },
            ProfileStoreError::ValidatorProtocol { message } => BackendError::Protocol { message },
            ProfileStoreError::HttpStatus { status, message } => {
                BackendError::from_http_status(status, None, message)
            }
            ProfileStoreError::HttpTimeout { timeout_ms } => BackendError::Timeout { timeout_ms },
            ProfileStoreError::HttpUnreachable { message } => BackendError::Unreachable { message },
            ProfileStoreError::Io { path, source } => BackendError::Internal {
                message: match path {
                    Some(p) => format!("I/O error at '{}': {source}", p.display()),
                    None => format!("I/O error: {source}"),
                },
            },
            ProfileStoreError::Json { message } => BackendError::Internal { message },
        }
    }
}
