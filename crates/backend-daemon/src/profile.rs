//! 通过 `ctl.sock` 代理 `ProfileStore` 全部操作至 `cordd`，避免多终端并发直写磁盘导致状态漂移。

use std::path::{Path, PathBuf};
use std::time::Duration;

use async_trait::async_trait;
use cordtui_domain::{
    BackendError, ConfigReloadSource, CtlRequest, CtlResponse, ProfileEntry, ProfileExportResult,
    ProfilePatch, ProfilePreview, ProfileStore, ProfileValidationReport,
};

use crate::frame::{exchange_unary, unexpected_response};

/// 守护进程远程配置仓库代理，实现 `cordtui_domain::ProfileStore`。
#[derive(Debug, Clone)]
pub struct DaemonProfileStore {
    socket_path: PathBuf,
    request_timeout: Duration,
    slow_request_timeout: Duration,
}

impl DaemonProfileStore {
    pub fn new(socket_path: PathBuf, request_timeout: Duration) -> Self {
        let request_timeout = request_timeout.max(Duration::from_millis(1));
        let slow_request_timeout = request_timeout.max(Duration::from_millis(
            crate::DEFAULT_DAEMON_SLOW_REQUEST_TIMEOUT_MS,
        ));
        Self {
            socket_path,
            request_timeout,
            slow_request_timeout,
        }
    }

    /// 覆盖涉及远端下载或 `concord -t` 校验等慢操作的超时时长（至少 1ms）。
    pub fn with_slow_request_timeout(mut self, timeout: Duration) -> Self {
        self.slow_request_timeout = timeout.max(Duration::from_millis(1));
        self
    }

    pub fn request_timeout(&self) -> Duration {
        self.request_timeout
    }

    pub fn slow_request_timeout(&self) -> Duration {
        self.slow_request_timeout
    }

    pub fn socket_path(&self) -> &Path {
        &self.socket_path
    }
}

#[async_trait]
impl ProfileStore for DaemonProfileStore {
    async fn list_profiles(&self) -> Result<Vec<ProfileEntry>, BackendError> {
        match exchange_unary(
            &self.socket_path,
            self.request_timeout,
            CtlRequest::ProfileList,
        )
        .await?
        {
            CtlResponse::Profiles(entries) => Ok(entries),
            other => Err(unexpected_response("Profiles", &other)),
        }
    }

    async fn import_url(&self, name: &str, url: &str) -> Result<ProfileEntry, BackendError> {
        // 远端订阅下载（30s）叠加 `concord -t` 校验（30s），使用慢操作超时。
        match exchange_unary(
            &self.socket_path,
            self.slow_request_timeout,
            CtlRequest::ProfileImportUrl {
                name: name.to_owned(),
                url: url.to_owned(),
            },
        )
        .await?
        {
            CtlResponse::Profile(entry) => Ok(entry),
            other => Err(unexpected_response("Profile", &other)),
        }
    }

    async fn import_local_file(
        &self,
        name: &str,
        path: &Path,
    ) -> Result<ProfileEntry, BackendError> {
        // 本地导入需执行 `concord -t` 校验（上限 30s），使用慢操作超时。
        match exchange_unary(
            &self.socket_path,
            self.slow_request_timeout,
            CtlRequest::ProfileImportLocalFile {
                name: name.to_owned(),
                path: path.to_path_buf(),
            },
        )
        .await?
        {
            CtlResponse::Profile(entry) => Ok(entry),
            other => Err(unexpected_response("Profile", &other)),
        }
    }

    async fn update_profile(&self, id: &str) -> Result<ProfileEntry, BackendError> {
        match exchange_unary(
            &self.socket_path,
            self.slow_request_timeout,
            CtlRequest::ProfileUpdate { id: id.to_owned() },
        )
        .await?
        {
            CtlResponse::Profile(entry) => Ok(entry),
            other => Err(unexpected_response("Profile", &other)),
        }
    }

    async fn delete_profile(&self, id: &str) -> Result<(), BackendError> {
        match exchange_unary(
            &self.socket_path,
            self.request_timeout,
            CtlRequest::ProfileDelete { id: id.to_owned() },
        )
        .await?
        {
            CtlResponse::Ack => Ok(()),
            other => Err(unexpected_response("Ack", &other)),
        }
    }

    async fn validate_profile(&self, id: &str) -> Result<ProfileValidationReport, BackendError> {
        match exchange_unary(
            &self.socket_path,
            self.slow_request_timeout,
            CtlRequest::ProfileValidate { id: id.to_owned() },
        )
        .await?
        {
            CtlResponse::ProfileValidation(report) => Ok(report),
            other => Err(unexpected_response("ProfileValidation", &other)),
        }
    }

    async fn build_active_config(
        &self,
        id: &str,
    ) -> Result<(ConfigReloadSource, ProfileValidationReport), BackendError> {
        match exchange_unary(
            &self.socket_path,
            self.slow_request_timeout,
            CtlRequest::ProfileBuildActiveConfig { id: id.to_owned() },
        )
        .await?
        {
            CtlResponse::ActiveConfig { source, report } => Ok((source, report)),
            other => Err(unexpected_response("ActiveConfig", &other)),
        }
    }

    async fn activate_profile(
        &self,
        id: &str,
        _backend: &dyn cordtui_domain::CoreBackend,
    ) -> Result<(ConfigReloadSource, ProfileValidationReport), BackendError> {
        match exchange_unary(
            &self.socket_path,
            self.slow_request_timeout,
            CtlRequest::ProfileActivate { id: id.to_owned() },
        )
        .await?
        {
            CtlResponse::ActiveConfig { source, report } => Ok((source, report)),
            other => Err(unexpected_response("ActiveConfig", &other)),
        }
    }

    async fn update_profile_meta(
        &self,
        id: &str,
        patch: ProfilePatch,
    ) -> Result<ProfileEntry, BackendError> {
        match exchange_unary(
            &self.socket_path,
            self.request_timeout,
            CtlRequest::ProfileUpdateMeta {
                id: id.to_owned(),
                patch,
            },
        )
        .await?
        {
            CtlResponse::Profile(entry) => Ok(entry),
            other => Err(unexpected_response("Profile", &other)),
        }
    }

    async fn reorder_profiles(
        &self,
        ordered_ids: &[String],
    ) -> Result<Vec<ProfileEntry>, BackendError> {
        match exchange_unary(
            &self.socket_path,
            self.request_timeout,
            CtlRequest::ProfileReorder {
                ordered_ids: ordered_ids.to_vec(),
            },
        )
        .await?
        {
            CtlResponse::Profiles(entries) => Ok(entries),
            other => Err(unexpected_response("Profiles", &other)),
        }
    }

    async fn profile_extension(
        &self,
        id: &str,
        content: Option<String>,
    ) -> Result<String, BackendError> {
        match exchange_unary(
            &self.socket_path,
            self.slow_request_timeout,
            CtlRequest::ProfileExtension {
                id: id.into(),
                content,
            },
        )
        .await?
        {
            CtlResponse::ProfileText(text) => Ok(text),
            other => Err(unexpected_response("ProfileText", &other)),
        }
    }
    async fn profile_links(&self, id: &str) -> Result<String, BackendError> {
        match exchange_unary(
            &self.socket_path,
            self.slow_request_timeout,
            CtlRequest::ProfileLinks { id: id.into() },
        )
        .await?
        {
            CtlResponse::ProfileText(text) => Ok(text),
            other => Err(unexpected_response("ProfileText", &other)),
        }
    }
    async fn preview_profile(&self, id: &str) -> Result<ProfilePreview, BackendError> {
        match exchange_unary(
            &self.socket_path,
            self.request_timeout,
            CtlRequest::ProfilePreview { id: id.to_owned() },
        )
        .await?
        {
            CtlResponse::ProfilePreview(preview) => Ok(preview),
            other => Err(unexpected_response("ProfilePreview", &other)),
        }
    }

    async fn export_profile_yaml(
        &self,
        id: &str,
        dest_path: &Path,
    ) -> Result<ProfileExportResult, BackendError> {
        match exchange_unary(
            &self.socket_path,
            self.request_timeout,
            CtlRequest::ProfileExportYaml {
                id: id.to_owned(),
                path: dest_path.to_path_buf(),
            },
        )
        .await?
        {
            CtlResponse::ProfileExported(result) => Ok(result),
            other => Err(unexpected_response("ProfileExported", &other)),
        }
    }
}
