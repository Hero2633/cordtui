//! 通过 `ctl.sock` 代理 `ProfileStore` 全部操作至 `cordd`，避免多终端并发直写磁盘导致状态漂移。

use std::path::{Path, PathBuf};
use std::time::Duration;

use async_trait::async_trait;
use cordtui_domain::{
    BackendError, ConfigReloadSource, CtlRequest, CtlResponse, ProfileEntry, ProfileStore,
    ProfileValidationReport,
};

use crate::frame::{exchange_unary, unexpected_response};

/// 路线 2 守护进程远程配置仓库代理，实现 `cordtui_domain::ProfileStore`。
#[derive(Debug, Clone)]
pub struct DaemonProfileStore {
    socket_path: PathBuf,
    request_timeout: Duration,
}

impl DaemonProfileStore {
    pub fn new(socket_path: PathBuf, request_timeout: Duration) -> Self {
        Self {
            socket_path,
            request_timeout,
        }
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
        match exchange_unary(
            &self.socket_path,
            self.request_timeout,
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
        match exchange_unary(
            &self.socket_path,
            self.request_timeout,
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
            self.request_timeout,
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
            self.request_timeout,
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
            self.request_timeout,
            CtlRequest::ProfileBuildActiveConfig { id: id.to_owned() },
        )
        .await?
        {
            CtlResponse::ActiveConfig { source, report } => Ok((source, report)),
            other => Err(unexpected_response("ActiveConfig", &other)),
        }
    }
}
