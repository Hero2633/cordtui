//! 持久化边界覆盖一次完整的用户操作。校验、落盘、内核确认、失败回滚都在同一写锁下。
use std::sync::atomic::Ordering;

use cordtui_domain::{ConfigOverrides, GeneralPatch, ProxyGroupType};
use cordtui_profile_store::{ConfigFile, ConfigTransaction};

use super::*;

fn rejected(code: &str, message: impl Into<String>) -> BackendError {
    BackendError::Rejected {
        status: Some(409),
        code: Some(code.into()),
        message: message.into(),
    }
}

impl DaemonHub {
    pub(super) async fn controlled_request(
        &self,
        request: CtlRequest,
    ) -> Result<CtlResponse, BackendError> {
        use ConfigFile::*;
        use CtlRequest::*;
        let changes_bindings = matches!(
            &request,
            ProfileNodeSyncSave { .. }
                | ProfileNodeSyncRun { .. }
                | ProfileDeleteConfirmed { .. }
                | ProfileDelete { .. }
                | BackupRestore { .. }
        );
        let files = match &request {
            ProfileActivate { .. } | ProfileBuildActiveConfig { .. } => vec![Active, Index],
            ProfileDelete { id } | ProfileDeleteConfirmed { id, .. } => {
                vec![Source(id.clone()), Active, Index]
            }
            ProfileUpdate { id } => {
                let _download = self.subscription_update.lock().await;
                let updated = self.update_source(id).await?;
                for target in self.sync_updated_sources(&[id.clone()].into()).await? {
                    if target.error.is_some() {
                        return Err(rejected(
                            "node_sync_failed",
                            "Subscription updated, but local node sync failed. Check the local profile",
                        ));
                    }
                }
                return Ok(CtlResponse::Profile(updated));
            }
            ProfileUpdateBatch { ids } => {
                return self
                    .update_subscriptions(ids)
                    .await
                    .map(CtlResponse::ProfileUpdateBatch);
            }
            ProfileNodeSyncSave { id, .. } | ProfileNodeSyncRun { id, .. } => {
                vec![Source(id.clone()), Active, Index]
            }
            ProfileImportUrl { name, url } => {
                let import = self.profile_store.prepare_import(name, url).await?;
                let _guard = self.control.write().await;
                let entry = self.profile_store.commit_import(import).await?;
                self.notify_change();
                return Ok(CtlResponse::Profile(entry));
            }
            SetTailnetExitNode { .. } | UpdateTailnetConfig { .. } => vec![Tailnet],
            PatchGeneral { .. } => vec![Overrides, Active],
            SaveConfigOverrides { .. }
            | SaveRawOverridesYaml { .. }
            | ImportProviderYaml { .. }
            | SetGeoUrlOverride { .. }
            | UpdateMitmConfig { .. } => vec![Overrides, Active, Index],
            SelectProxy { .. }
            | UnfixProxy { .. }
            | SetDaemonSettings { .. }
            | ChangeDaemonSetting { .. }
            | ProfileUpdateMeta { .. }
            | ProfileReorder { .. }
            | ProfileSaveExtension { .. }
            | ProfileExtension {
                content: Some(_), ..
            }
            | ProfileImportLocalFile { .. }
            | ReloadConfig { .. }
            | StartEngine
            | StopEngine
            | BackupRestore { .. }
            | SetMitmCapture { .. }
            | MitmTrustCheck => vec![],
            General
            | Proxies
            | ProfileList
            | ProfileDeletePreview { .. }
            | ProfileNodeSyncGet { .. }
            | ProfileNodeSyncSources { .. }
            | ProfileNodeSyncPreview { .. }
            | RuntimeInfo
            | GetConfigOverrides
            | GetDaemonSettings
            | ProfilePreview { .. }
            | ProfileValidate { .. }
            | ProfileExportYaml { .. }
            | BackupExport { .. }
            | ProfileExtension { .. }
            | ProfileLinks { .. }
            | GeoStatus
            | TailnetConfig
            | MitmConfig => {
                let _guard = self.control.read().await;
                return self.dispatch_request(request).await;
            }
            _ => return self.dispatch_request(request).await,
        };
        let _guard = self.control.write().await;
        let result = if files.is_empty() {
            self.dispatch_request(request).await
        } else {
            self.change_config(files, self.dispatch_request(request))
                .await
        };
        if changes_bindings && result.is_ok() {
            self.refresh_missing_nodes().await;
        }
        self.notify_change();
        result
    }

    pub(super) async fn change_config<T>(
        &self,
        files: Vec<ConfigFile>,
        operation: impl Future<Output = Result<T, BackendError>>,
    ) -> Result<T, BackendError> {
        let paths = self.paths.store.clone();
        let tailnet = files
            .iter()
            .any(|f| matches!(f, ConfigFile::Tailnet))
            .then(|| self.tailnet_store.snapshot());
        let transaction = ConfigTransaction::begin(paths.clone(), files).await?;
        let before = self.apply_count.load(Ordering::Relaxed);
        let result = match operation.await {
            Ok(response) => transaction.commit().await.map(|()| response),
            Err(err) => Err(err),
        };
        if result.is_err() {
            if !ConfigTransaction::recover(paths).await? {
                return Err(BackendError::Internal {
                    message:
                        "Configuration commit could not be confirmed. Check status and storage"
                            .into(),
                });
            }
            if let Some(previous) = tailnet {
                self.tailnet_store.restore_snapshot(previous);
            }
            if let Ok(cfg) = self.read_overrides().await {
                *self.preferences.write().unwrap_or_else(|e| e.into_inner()) = cfg.general;
            }
            if self.apply_count.load(Ordering::Relaxed) != before {
                // 部分服务（如端口监听）失败时，内核仍可能已经接受配置。
                let client = self.require_client().await?;
                let checks = self.mirror.read().await.checks_profile_sha256;
                let restored = self.apply_startup_config(&client, checks, false).await?;
                self.verify_listeners(&client).await?;
                self.mirror.write().await.last_applied_sha256 = restored;
                self.read_general(&client).await?;
                self.reload_profile_catalog(&client).await?;
                self.probes.invalidate().await;
            }
        }
        result
    }

    pub(super) async fn activate(&self, id: &str) -> Result<CtlResponse, BackendError> {
        let (path, digest, report) = self
            .profile_store
            .build_active_config_with_sha256(id)
            .await?;
        self.apply_active_config_path(&path, Some(digest)).await?;
        Ok(CtlResponse::ActiveConfig {
            source: ConfigReloadSource::Path(path),
            report,
        })
    }

    pub(super) async fn read_overrides(&self) -> Result<ConfigOverrides, BackendError> {
        let dir = self.paths.store.config_dir.clone();
        tokio::task::spawn_blocking(move || cordtui_profile_store::read_config_overrides_file(&dir))
            .await
            .map_err(|_| BackendError::Internal {
                message: "configuration read task failed".into(),
            })?
            .map_err(Into::into)
    }

    pub(super) async fn check_extension(
        &self,
        id: &str,
        expected: &str,
    ) -> Result<(), BackendError> {
        if self.profile_store.profile_extension(id, None).await? != expected {
            return Err(rejected(
                "stale_extension",
                "Extension changed in another client. Reopen and retry",
            ));
        }
        Ok(())
    }

    pub(super) async fn check_overrides(&self, expected: &str) -> Result<(), BackendError> {
        if self.read_overrides().await?.raw_yaml != expected {
            return Err(rejected(
                "stale_overrides",
                "Overrides changed in another client. Refresh and retry",
            ));
        }
        Ok(())
    }

    pub(super) async fn reload_overrides(
        &self,
        auth: Option<&[String]>,
    ) -> Result<(bool, Option<String>), BackendError> {
        let Some(active) = self
            .profile_store
            .list_profiles()
            .await?
            .into_iter()
            .find(|p| p.active)
        else {
            return Ok((
                false,
                Some("No active profile. Saved for next activation".into()),
            ));
        };
        self.activate(&active.id).await.map_err(|e| {
            rejected(
                "reload_failed",
                cordtui_domain::redact_auth_secrets(&e.to_string(), auth),
            )
        })?;
        Ok((true, None))
    }

    pub(super) async fn read_general(
        &self,
        client: &IpcClient,
    ) -> Result<GeneralConfig, BackendError> {
        let state = client
            .config_general()
            .await
            .map_err(ipc_error_to_backend)?;
        let mut m = self.mirror.write().await;
        if state.seq >= m.config_seq {
            m.general = general_from_ipc(&state);
            m.config_seq = state.seq;
            m.fell_back = state.fell_back;
        }
        Ok(m.general.clone())
    }

    // 策略组变化和测速只更新内核运行数据，不在每次代理推送时读磁盘。
    pub(super) async fn read_catalog(
        &self,
        client: &IpcClient,
    ) -> Result<ProxyCatalog, BackendError> {
        let mut catalog = fetch_proxy_catalog(client).await?;
        let mut m = self.mirror.write().await;
        catalog.missing_nodes = std::mem::take(&mut m.proxies.missing_nodes);
        m.proxies = catalog.clone();
        Ok(catalog)
    }

    pub(super) async fn reload_profile_catalog(
        &self,
        client: &IpcClient,
    ) -> Result<(), BackendError> {
        let (mut catalog, missing) = tokio::try_join!(
            fetch_proxy_catalog(client),
            self.profile_store.active_missing_nodes()
        )?;
        catalog.missing_nodes = missing;
        self.mirror.write().await.proxies = catalog.clone();
        self.proxies_slot
            .send(CtlStreamEvent::Data { payload: catalog });
        Ok(())
    }

    pub(super) async fn reload_catalog(
        &self,
        client: &IpcClient,
    ) -> Result<ProxyCatalog, BackendError> {
        let catalog = self.read_catalog(client).await?;
        self.proxies_slot.send(CtlStreamEvent::Data {
            payload: catalog.clone(),
        });
        Ok(catalog)
    }

    pub(super) async fn verify_engine(
        &self,
        client: &IpcClient,
        running: bool,
    ) -> Result<(), BackendError> {
        self.verify_listeners(client).await?;
        if (self.mirror.read().await.engine_state == "running") != running {
            return Err(rejected(
                "engine_mismatch",
                "Concord did not enter the requested engine state",
            ));
        }
        Ok(())
    }

    pub(super) async fn verify_listeners(&self, client: &IpcClient) -> Result<(), BackendError> {
        let mut stream = client
            .engine_state(&ipc::EngineStateParams::default())
            .await
            .map_err(ipc_error_to_backend)?;
        let snapshot = stream
            .take_snapshot()
            .ok_or_else(|| BackendError::Protocol {
                message: "Missing Concord engine.state snapshot".into(),
            })?;
        let failed = snapshot
            .faults
            .first()
            .map(|f| format!("{:?} ({:?})", f.service, f.reason));
        self.update_engine_status(snapshot).await;
        if let Some(failure) = failed {
            return Err(rejected(
                "listener_fault",
                format!("Concord could not start {failure}"),
            ));
        }
        Ok(())
    }

    pub(super) async fn patch_and_save(
        &self,
        patch: GeneralPatch,
    ) -> Result<CtlResponse, BackendError> {
        if patch.is_empty() {
            return Ok(CtlResponse::Ack);
        }
        let client = self.require_client().await?;
        let previous = self.read_general(&client).await?;
        // Concord 内置的 fallback 会拒绝全部连接。此时打开 TUN 会把管理流量导入不可用入口。
        if !self.paths.store.active_config_path.is_file() || self.mirror.read().await.fell_back {
            let mut remaining = patch.clone();
            if remaining.mixed_port == Some(0) {
                remaining.mixed_port = None;
            }
            if remaining.tun.as_ref().is_some_and(|tun| {
                tun.enable == Some(false) && tun.device.is_none() && tun.auto_route.is_none()
            }) {
                remaining.tun = None;
            }
            if !remaining.is_empty() {
                return Err(rejected(
                    "no_active_profile",
                    "Activate a valid profile first, or save overrides for the next activation",
                ));
            }
        }
        let saved = cordtui_profile_store::persist_general_patch(
            self.paths.store.clone(),
            self.profile_store.config().concord_bin.clone(),
            patch.clone(),
        )
        .await?;
        self.apply_count.fetch_add(1, Ordering::Relaxed);
        let active = &self.paths.store.active_config_path;
        if active.is_file() {
            self.stage_config_into_state_dir(active, None).await?;
        }
        client
            .config_patch(&patch_to_ipc(&patch, previous.tun.enable))
            .await
            .map_err(ipc_error_to_backend)?;
        let actual = self.read_general(&client).await?;
        let mut expected = actual.clone();
        expected.apply_patch(&patch);
        if expected != actual {
            return Err(rejected(
                "patch_mismatch",
                "Concord did not apply the requested values",
            ));
        }
        self.verify_listeners(&client).await?;
        *self.preferences.write().unwrap_or_else(|e| e.into_inner()) = saved.general;
        // patch 后内核的 replay 基线可能不同于新文件，下一次重启使用 whole。
        self.mirror.write().await.last_applied_sha256 = None;
        self.probes.invalidate().await;
        Ok(CtlResponse::Ack)
    }

    pub(super) async fn select_and_save(
        &self,
        group: String,
        proxy: String,
    ) -> Result<CtlResponse, BackendError> {
        let client = self.require_client().await?;
        let catalog = client.proxy_groups().await.map_err(ipc_error_to_backend)?;
        let current = catalog
            .groups
            .iter()
            .find(|g| g.name == group)
            .ok_or_else(|| rejected("missing_group", "Proxy group is no longer available"))?;
        let kind = ProxyGroupType::from_raw(&current.group_type);
        if !kind.supports_manual_select() || (proxy.is_empty() && !kind.supports_unfix()) {
            return Err(rejected(
                "unsupported_selection",
                "This group does not support the requested selection",
            ));
        }
        let previous = if kind == ProxyGroupType::Selector {
            &current.now
        } else {
            &current.fixed
        };
        let change = ipc::ProxySelectParams {
            group: group.clone(),
            proxy: proxy.clone(),
        };
        // 内核可能已记录本次选择，索引确认之前崩溃应按磁盘选择重新应用 whole。
        self.mirror.write().await.last_applied_sha256 = None;
        client
            .proxy_select(&change)
            .await
            .map_err(ipc_error_to_backend)?;
        let result = async {
            let updated = self.reload_catalog(&client).await?;
            let selected = updated
                .groups
                .iter()
                .find(|g| g.name == group)
                .ok_or_else(|| rejected("missing_group", "Proxy group disappeared"))?;
            let confirmed = if kind == ProxyGroupType::Selector {
                &selected.now
            } else {
                &selected.fixed
            };
            if confirmed.as_deref().unwrap_or_default() != proxy {
                return Err(rejected(
                    "selection_mismatch",
                    "Concord did not retain the selected proxy",
                ));
            }
            self.profile_store
                .save_selection(&group, kind, &proxy)
                .await
        }
        .await;
        if let Err(err) = result {
            let undo = ipc::ProxySelectParams {
                group,
                proxy: previous.clone().unwrap_or_default(),
            };
            client
                .proxy_select(&undo)
                .await
                .map_err(ipc_error_to_backend)?;
            self.reload_catalog(&client).await?;
            self.probes.invalidate().await;
            return Err(err);
        }
        self.probes.invalidate().await;
        if !proxy.is_empty() && self.preferences().close_connections == Some(true) {
            client
                .connection_close(&ipc::ConnectionCloseParams {
                    ids: None,
                    all: true,
                })
                .await
                .map_err(|_| {
                    rejected(
                        "connections_open",
                        "Selection saved, but existing connections could not be closed",
                    )
                })?;
        }
        Ok(CtlResponse::Ack)
    }
}
