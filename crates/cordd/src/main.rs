use anyhow::{Context, Result};
use clap::Parser;
use cordtui_cordd::cli::{Cli, CorddPaths};
use cordtui_cordd::core_manager::{
    CoreManager, spawn_geo_updater, spawn_ledger_flusher, spawn_subscription_updater,
};
use cordtui_cordd::hub::DaemonHub;
use cordtui_cordd::server::CtlServer;
use tokio_util::sync::CancellationToken;
use tracing::{info, warn};
use tracing_subscriber::EnvFilter;

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();
    init_tracing(&cli.log_level);

    let paths = CorddPaths::from_cli(&cli);
    info!(
        config_dir = %paths.store.config_dir.display(),
        state_dir = %paths.store.state_dir.display(),
        ctl_socket = %paths.ctl_socket.display(),
        core_socket = %paths.core_socket.display(),
        "starting cordd daemon"
    );

    // 先建立状态目录的单写者约束。重复启动的进程不能恢复正在提交的事务。
    use rustix::fs::{FlockOperation, Mode, OFlags, flock, open};
    std::fs::create_dir_all(&paths.store.state_dir)?;
    let owner = open(
        paths.store.state_dir.join(".cordd.lock"),
        OFlags::RDWR | OFlags::CREATE | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::RUSR | Mode::WUSR,
    )?;
    flock(&owner, FlockOperation::NonBlockingLockExclusive)
        .context("Another cordd instance owns this state directory")?;
    if cordtui_profile_store::ConfigTransaction::recover(paths.store.clone()).await? {
        warn!("rolled back an interrupted configuration change");
    }
    let hub = DaemonHub::new_with_default_interval(
        paths.clone(),
        cli.concord_bin.clone(),
        cli.update_interval_secs,
    );
    let ctl_server = CtlServer::bind(&paths.ctl_socket, hub.clone())
        .await
        .with_context(|| {
            format!(
                "failed to bind control socket {}",
                paths.ctl_socket.display()
            )
        })?;

    let shutdown = CancellationToken::new();
    let flusher = spawn_ledger_flusher(hub.clone(), shutdown.clone());
    let updater = spawn_subscription_updater(
        hub.clone(),
        hub.subscribe_update_interval(),
        shutdown.clone(),
    );
    let geo_updater = spawn_geo_updater(hub.clone(), hub.subscribe_settings(), shutdown.clone());

    let core_manager = CoreManager::new(cli.concord_bin.clone(), hub.clone(), shutdown.clone());
    let core_task = tokio::spawn(core_manager.run());
    let server_task = tokio::spawn(ctl_server.serve(shutdown.clone()));

    wait_for_shutdown_signal().await;
    info!("received shutdown signal; draining cordd gracefully");
    shutdown.cancel();

    // 1. 立即原子落盘 24h TrafficLedger
    if let Err(err) = hub.ledger().flush_now().await {
        warn!(error = %err, "failed to flush traffic ledger during shutdown");
    }

    // 2. 等待控制面 socket 服务、Concord 子进程与后台任务优雅退出
    let _ = server_task.await;
    let _ = core_task.await;
    let _ = flusher.await;
    let _ = updater.await;
    let _ = geo_updater.await;

    // 3. 兜底再落一次账本，避免收尾瞬间流样本丢失
    if let Err(err) = hub.ledger().flush_if_dirty().await {
        warn!(error = %err, "final traffic ledger flush failed");
    }

    info!("cordd exited cleanly");
    Ok(())
}

fn init_tracing(level: &str) {
    let filter = EnvFilter::try_from_default_env()
        .or_else(|_| EnvFilter::try_new(level))
        .unwrap_or_else(|_| EnvFilter::new("info"));
    let _ = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_target(true)
        .try_init();
}

#[cfg(unix)]
async fn wait_for_shutdown_signal() {
    use tokio::signal::unix::{SignalKind, signal};
    match signal(SignalKind::terminate()) {
        Ok(mut sigterm) => {
            tokio::select! {
                _ = sigterm.recv() => {}
                _ = tokio::signal::ctrl_c() => {}
            }
        }
        Err(_) => {
            let _ = tokio::signal::ctrl_c().await;
        }
    }
}

#[cfg(not(unix))]
async fn wait_for_shutdown_signal() {
    let _ = tokio::signal::ctrl_c().await;
}
