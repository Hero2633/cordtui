//! 本地多订阅配置仓库、覆写合并与 `concord -t` 预校验模块。
//! 实现 `cordtui_domain::ProfileStore`，具体实现计划见 `docs/roadmap.md`（Phase 2 T8）。

use std::path::PathBuf;

/// 配置与运行态路径布局：
/// - 用户级部署：全部位于 `$XDG_CONFIG_HOME/cordtui/`
/// - 系统级 systemd 部署：`config_dir` 对应 `/etc/cordtui`，`state_dir` 对应 `/var/lib/cordtui`
#[derive(Debug, Clone)]
pub struct StorePaths {
    pub config_dir: PathBuf,
    pub state_dir: PathBuf,
    pub active_config_path: PathBuf,
}
