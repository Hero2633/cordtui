//! 应用配置模型、可选 `app.toml` 读写（`0600` 权限保护）及 `CLI > env > app.toml > default` 合并逻辑。
//! 系统仅通过 `/run/cordtui/ctl.sock` 连接 `cordd`；`app.toml` 完全可选，不存在时直接使用安全默认值。

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use anyhow::{Context, Result, bail};
use cordtui_backend_daemon::{DEFAULT_DAEMON_SOCKET_SYSTEM, DaemonBackendConfig};
use cordtui_domain::{BackendCapabilities, ServiceProbeTarget, UiLanguage, default_service_probes};
use cordtui_tui::{TuiConfig, preferences::Preferences};

use crate::cli::Cli;

pub const DEFAULT_SYSTEM_DAEMON_SOCKET: &str = DEFAULT_DAEMON_SOCKET_SYSTEM;
pub const DEFAULT_CONCORD_BIN: &str = "concord";
pub const DEFAULT_REQUEST_TIMEOUT_MS: u64 = 10_000;
pub const DEFAULT_DELAY_TEST_TIMEOUT_MS: u32 = 5_000;
pub const DEFAULT_DELAY_TEST_CONCURRENCY: usize = 16;
pub const DEFAULT_LOG_BUFFER_CAPACITY: usize = 2_000;
pub const DEFAULT_MOUSE_ENABLED: bool = true;
pub const DEFAULT_PROBE_EXIT_IP: bool = true;
pub const DEFAULT_LOG_LEVEL: &str = "info";
pub const SYSTEM_APP_CONFIG_PATH: &str = "/etc/cordtui/app.toml";

static SAVE_TMP_SEQ: AtomicU64 = AtomicU64::new(0);

/// `[backend]` 合并后的运行配置（仅连接 `cordd` Unix Socket）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackendSettings {
    pub socket: PathBuf,
    pub concord_bin: PathBuf,
    pub request_timeout_ms: u64,
}

/// `[ui]` 合并后的运行配置。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiSettings {
    pub preferences: cordtui_tui::preferences::Preferences,
    pub delay_test_url: Option<String>,
    pub delay_test_timeout_ms: u32,
    pub delay_test_concurrency: usize,
    pub log_buffer_capacity: usize,
    pub mouse_enabled: bool,
    pub language: UiLanguage,
    pub probe_exit_ip: bool,
    pub service_probes: Vec<ServiceProbeTarget>,
}

/// `[logging]` 合并后的运行配置。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoggingSettings {
    pub file: PathBuf,
    pub level: String,
}

/// `crates/app` 解析完成后的完整运行时配置。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppConfig {
    pub config_path: Option<PathBuf>,
    pub backend: BackendSettings,
    pub ui: UiSettings,
    pub logging: LoggingSettings,
}

impl AppConfig {
    /// 基于给定环境构造零配置默认值（不依赖磁盘上存在 `app.toml`）。
    pub fn default_for_env(env: &EnvVars) -> Self {
        Self {
            config_path: None,
            backend: BackendSettings {
                socket: PathBuf::from(DEFAULT_SYSTEM_DAEMON_SOCKET),
                concord_bin: PathBuf::from(DEFAULT_CONCORD_BIN),
                request_timeout_ms: DEFAULT_REQUEST_TIMEOUT_MS,
            },
            ui: UiSettings {
                preferences: Default::default(),
                delay_test_url: None,
                delay_test_timeout_ms: DEFAULT_DELAY_TEST_TIMEOUT_MS,
                delay_test_concurrency: DEFAULT_DELAY_TEST_CONCURRENCY,
                log_buffer_capacity: DEFAULT_LOG_BUFFER_CAPACITY,
                mouse_enabled: DEFAULT_MOUSE_ENABLED,
                language: UiLanguage::ZhCn,
                probe_exit_ip: DEFAULT_PROBE_EXIT_IP,
                service_probes: default_service_probes(),
            },
            logging: LoggingSettings {
                file: default_log_file_path(env),
                level: DEFAULT_LOG_LEVEL.to_owned(),
            },
        }
    }

    /// 校验当前配置是否合法。
    pub fn ensure_valid(&self) -> Result<()> {
        if self.backend.socket.as_os_str().is_empty() {
            bail!("a non-empty [backend].socket path is required");
        }
        Ok(())
    }

    pub fn to_daemon_backend_config(&self) -> DaemonBackendConfig {
        DaemonBackendConfig {
            socket_path: self.backend.socket.clone(),
            request_timeout_ms: self.backend.request_timeout_ms,
            fallback_capabilities: BackendCapabilities::daemon_native(),
        }
    }

    pub fn to_tui_config(&self) -> TuiConfig {
        TuiConfig {
            preferences: self.ui.preferences.clone(),
            persist: Some(save_preferences),
            check_release: Some(crate::release::check),
            release_checks: crate::release::cached(),
            mouse_enabled: self.ui.mouse_enabled,
            delay_test_url: self.ui.delay_test_url.clone(),
            delay_test_timeout_ms: self.ui.delay_test_timeout_ms,
            delay_test_concurrency: self.ui.delay_test_concurrency,
            log_buffer_capacity: self.ui.log_buffer_capacity,
            language: self.ui.language,
            probe_exit_ip: self.ui.probe_exit_ip,
            service_probes: self.ui.service_probes.clone(),
        }
    }

    /// 序列化为 `app.toml` 文本内容（保留清晰分节结构）。
    pub fn to_toml_string(&self) -> Result<String> {
        let mut root = toml::Table::new();

        let mut backend = toml::Table::new();
        backend.insert(
            "socket".to_owned(),
            toml::Value::String(self.backend.socket.to_string_lossy().into_owned()),
        );
        backend.insert(
            "concord_bin".to_owned(),
            toml::Value::String(self.backend.concord_bin.to_string_lossy().into_owned()),
        );
        backend.insert(
            "request_timeout_ms".to_owned(),
            toml::Value::Integer(
                i64::try_from(self.backend.request_timeout_ms).unwrap_or(i64::MAX),
            ),
        );
        root.insert("backend".to_owned(), toml::Value::Table(backend));

        let mut ui = toml::Table::new();
        ui.insert(
            "preferences".into(),
            preference_value(&self.ui.preferences)?,
        );
        if let Some(url) = self.ui.delay_test_url.as_deref() {
            ui.insert(
                "delay_test_url".to_owned(),
                toml::Value::String(url.to_owned()),
            );
        }
        ui.insert(
            "delay_test_timeout_ms".to_owned(),
            toml::Value::Integer(i64::from(self.ui.delay_test_timeout_ms)),
        );
        ui.insert(
            "delay_test_concurrency".to_owned(),
            toml::Value::Integer(i64::try_from(self.ui.delay_test_concurrency).unwrap_or(i64::MAX)),
        );
        ui.insert(
            "log_buffer_capacity".to_owned(),
            toml::Value::Integer(i64::try_from(self.ui.log_buffer_capacity).unwrap_or(i64::MAX)),
        );
        ui.insert(
            "mouse_enabled".to_owned(),
            toml::Value::Boolean(self.ui.mouse_enabled),
        );
        ui.insert(
            "language".to_owned(),
            toml::Value::String(self.ui.language.as_str().to_owned()),
        );
        ui.insert(
            "probe_exit_ip".to_owned(),
            toml::Value::Boolean(self.ui.probe_exit_ip),
        );
        if self.ui.service_probes != default_service_probes() {
            let probes = self
                .ui
                .service_probes
                .iter()
                .map(|probe| {
                    let mut entry = toml::Table::new();
                    entry.insert("name".to_owned(), toml::Value::String(probe.name.clone()));
                    entry.insert("url".to_owned(), toml::Value::String(probe.url.clone()));
                    toml::Value::Table(entry)
                })
                .collect();
            ui.insert("service_probes".to_owned(), toml::Value::Array(probes));
        }
        root.insert("ui".to_owned(), toml::Value::Table(ui));

        let mut logging = toml::Table::new();
        logging.insert(
            "file".to_owned(),
            toml::Value::String(self.logging.file.to_string_lossy().into_owned()),
        );
        logging.insert(
            "level".to_owned(),
            toml::Value::String(self.logging.level.clone()),
        );
        root.insert("logging".to_owned(), toml::Value::Table(logging));

        Ok(root.to_string())
    }
}

/// 进程环境变量快照，测试可直接构造以验证优先级合并而不污染全局 env。
#[derive(Debug, Clone, Default)]
pub struct EnvVars {
    pub xdg_config_home: Option<PathBuf>,
    pub xdg_state_home: Option<PathBuf>,
    pub home: Option<PathBuf>,
    pub config: Option<PathBuf>,
    pub socket: Option<PathBuf>,
    pub concord_bin: Option<PathBuf>,
    pub request_timeout_ms: Option<String>,
    pub delay_test_url: Option<String>,
    pub delay_test_timeout_ms: Option<String>,
    pub delay_test_concurrency: Option<String>,
    pub log_buffer_capacity: Option<String>,
    pub mouse_enabled: Option<String>,
    pub language: Option<String>,
    pub log_file: Option<PathBuf>,
    pub log_level: Option<String>,
}

impl EnvVars {
    pub fn from_process() -> Self {
        Self {
            xdg_config_home: env_path("XDG_CONFIG_HOME"),
            xdg_state_home: env_path("XDG_STATE_HOME"),
            home: env_path("HOME"),
            config: env_path("CORDTUI_CONFIG"),
            socket: env_path("CORDTUI_SOCKET"),
            concord_bin: env_path("CORDTUI_CONCORD_BIN"),
            request_timeout_ms: env_string("CORDTUI_REQUEST_TIMEOUT_MS"),
            delay_test_url: env_string("CORDTUI_DELAY_TEST_URL"),
            delay_test_timeout_ms: env_string("CORDTUI_DELAY_TEST_TIMEOUT_MS"),
            delay_test_concurrency: env_string("CORDTUI_DELAY_TEST_CONCURRENCY"),
            log_buffer_capacity: env_string("CORDTUI_LOG_BUFFER_CAPACITY"),
            mouse_enabled: env_string("CORDTUI_MOUSE_ENABLED"),
            language: env_string("CORDTUI_LANGUAGE"),
            log_file: env_path("CORDTUI_LOG_FILE"),
            log_level: env_string("CORDTUI_LOG_LEVEL"),
        }
    }
}

/// 从可选 `app.toml` 解析得到的原始字段集合。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FileConfig {
    pub preferences: Option<cordtui_tui::preferences::Preferences>,
    pub socket: Option<PathBuf>,
    pub concord_bin: Option<PathBuf>,
    pub request_timeout_ms: Option<u64>,
    pub delay_test_url: Option<String>,
    pub delay_test_timeout_ms: Option<u32>,
    pub delay_test_concurrency: Option<usize>,
    pub log_buffer_capacity: Option<usize>,
    pub mouse_enabled: Option<bool>,
    pub language: Option<String>,
    pub probe_exit_ip: Option<bool>,
    pub service_probes: Option<Vec<ServiceProbeTarget>>,
    pub log_file: Option<PathBuf>,
    pub log_level: Option<String>,
}

/// 加载并合并配置（使用当前进程环境变量，并启用 `/etc/cordtui/app.toml` 可选回退）。
pub fn load_config(cli: &Cli) -> Result<AppConfig> {
    let env = EnvVars::from_process();
    load_config_with_env(cli, &env, Some(Path::new(SYSTEM_APP_CONFIG_PATH)))
}

/// 可测试的配置加载入口：允许注入自定义 `EnvVars` 与系统回退配置路径。
pub fn load_config_with_env(
    cli: &Cli,
    env: &EnvVars,
    system_fallback_path: Option<&Path>,
) -> Result<AppConfig> {
    let resolved_path = resolve_config_file_path(cli, env, system_fallback_path)?;
    let file_cfg = match resolved_path.as_deref() {
        Some(path) => {
            let raw = fs::read_to_string(path)
                .with_context(|| format!("failed to read config file '{}'", path.display()))?;
            parse_app_toml(&raw)
                .with_context(|| format!("failed to parse config file '{}'", path.display()))?
        }
        None => FileConfig::default(),
    };

    let mut file_cfg = file_cfg;
    let prefs = default_user_config_path(env).with_file_name("preferences.toml");
    if prefs.is_file() {
        let raw = fs::read_to_string(prefs)?;
        file_cfg.preferences = Some(parse_preferences(&raw.parse::<toml::Table>()?)?);
    }
    merge_config(cli, env, &file_cfg, resolved_path)
}

/// 计算用户默认可选 `app.toml` 路径：`$XDG_CONFIG_HOME/cordtui/app.toml` 回退 `$HOME/.config/cordtui/app.toml`。
pub fn default_user_config_path(env: &EnvVars) -> PathBuf {
    match (&env.xdg_config_home, &env.home) {
        (Some(xdg), _) if !xdg.as_os_str().is_empty() => xdg.join("cordtui").join("app.toml"),
        (_, Some(home)) if !home.as_os_str().is_empty() => {
            home.join(".config").join("cordtui").join("app.toml")
        }
        _ => PathBuf::from(".config").join("cordtui").join("app.toml"),
    }
}

/// 计算默认 TUI 日志文件路径：`$XDG_STATE_HOME/cordtui/cordtui.log` 回退 `$HOME/.local/state/cordtui/cordtui.log`。
pub fn default_log_file_path(env: &EnvVars) -> PathBuf {
    match (&env.xdg_state_home, &env.home) {
        (Some(xdg), _) if !xdg.as_os_str().is_empty() => xdg.join("cordtui").join("cordtui.log"),
        (_, Some(home)) if !home.as_os_str().is_empty() => home
            .join(".local")
            .join("state")
            .join("cordtui")
            .join("cordtui.log"),
        _ => PathBuf::from(".local")
            .join("state")
            .join("cordtui")
            .join("cordtui.log"),
    }
}

/// 解析 `app.toml` 文本内容，对未知字段宽容忽略，对错误类型字段给出明确提示。
pub fn parse_app_toml(raw: &str) -> Result<FileConfig> {
    let root: toml::Table = raw
        .parse()
        .context("invalid TOML syntax in configuration file")?;
    let mut cfg = FileConfig::default();

    if let Some(backend) = optional_table(&root, "backend")? {
        cfg.socket = optional_non_empty_string(backend, "backend", "socket")?.map(PathBuf::from);
        cfg.concord_bin =
            optional_non_empty_string(backend, "backend", "concord_bin")?.map(PathBuf::from);
        cfg.request_timeout_ms = optional_u64(backend, "backend", "request_timeout_ms")?;
    }

    if let Some(ui) = optional_table(&root, "ui")? {
        if let Some(prefs) = optional_table(ui, "preferences")? {
            cfg.preferences = Some(parse_preferences(prefs)?);
        }
        cfg.delay_test_url = optional_string_allow_empty(ui, "ui", "delay_test_url")?;
        cfg.delay_test_timeout_ms = optional_u32(ui, "ui", "delay_test_timeout_ms")?;
        cfg.delay_test_concurrency = optional_usize(ui, "ui", "delay_test_concurrency")?;
        cfg.log_buffer_capacity = optional_usize(ui, "ui", "log_buffer_capacity")?;
        cfg.mouse_enabled = optional_bool(ui, "ui", "mouse_enabled")?;
        cfg.language = optional_non_empty_string(ui, "ui", "language")?;
        cfg.probe_exit_ip = optional_bool(ui, "ui", "probe_exit_ip")?;
        cfg.service_probes = optional_service_probes(ui, "ui", "service_probes")?;
    }

    if let Some(logging) = optional_table(&root, "logging")? {
        cfg.log_file = optional_non_empty_string(logging, "logging", "file")?.map(PathBuf::from);
        cfg.log_level = optional_non_empty_string(logging, "logging", "level")?;
    }

    Ok(cfg)
}

// 旧客户端会在启动前校验 theme，连 status 命令也会读取它。
fn legacy_theme(palette: cordtui_tui::preferences::Palette) -> cordtui_tui::preferences::Palette {
    use cordtui_tui::preferences::Palette;
    match palette {
        Palette::Obsidian | Palette::Ember => Palette::Amber,
        Palette::Aurora => Palette::Ocean,
        other => other,
    }
}

fn parse_preferences(table: &toml::Table) -> Result<cordtui_tui::preferences::Preferences> {
    use cordtui_tui::preferences::Palette;
    let read_theme = |key: &str| -> Result<Option<Palette>> {
        optional_non_empty_string(table, "preferences", key)?
            .map(|name| {
                Palette::ALL
                    .into_iter()
                    .find(|p| p.label().eq_ignore_ascii_case(&name))
                    .context("unknown theme")
            })
            .transpose()
    };
    let theme = read_theme("theme")?;
    let palette = read_theme("modern_theme")?
        .filter(|p| theme.is_none_or(|t| t == legacy_theme(*p)))
        .or(theme)
        .unwrap_or_default();
    let mut prefs = Preferences {
        palette,
        language: optional_non_empty_string(table, "preferences", "language")?
            .map(|s| s.parse())
            .transpose()?,
        show_region_code: optional_bool(table, "preferences", "show_region_code")?.unwrap_or(false),
        disable_auto_check: !optional_bool(table, "preferences", "auto_check_updates")?
            .unwrap_or(true),
        today: optional_bool(table, "preferences", "today")?.unwrap_or(false),
        ..Default::default()
    };
    if let Some(value) = table.get("density") {
        prefs.density = value
            .clone()
            .try_into()
            .context("invalid preferences.density")?;
    }
    if let Some(value) = table.get("refresh_mode") {
        prefs.refresh_mode = value
            .clone()
            .try_into()
            .context("invalid preferences.refresh_mode")?;
    }
    if let Some(proxies) = table.get("proxies") {
        prefs.proxies = proxies
            .clone()
            .try_into()
            .context("invalid [preferences.proxies]")?;
    }
    if let Some(keys) = optional_table(table, "shortcuts")? {
        for (cmd, value) in keys {
            prefs
                .bind(cmd, value.as_str().context("expected shortcut string")?)
                .map_err(anyhow::Error::msg)?;
        }
    }
    Ok(prefs)
}
fn preference_value(p: &cordtui_tui::preferences::Preferences) -> Result<toml::Value> {
    let mut table = toml::Table::new();
    let fallback = legacy_theme(p.palette);
    table.insert("theme".into(), fallback.label().into());
    if fallback != p.palette {
        table.insert("modern_theme".into(), p.palette.label().into());
    }
    table.insert("auto_check_updates".into(), (!p.disable_auto_check).into());
    table.insert("today".into(), p.today.into());
    table.insert("density".into(), toml::Value::try_from(p.density)?);
    table.insert(
        "refresh_mode".into(),
        toml::Value::try_from(p.refresh_mode)?,
    );
    if let Some(language) = p.language {
        table.insert("language".into(), language.as_str().into());
    }
    table.insert("show_region_code".into(), p.show_region_code.into());
    table.insert(
        "shortcuts".into(),
        toml::Value::Table(
            p.shortcuts
                .iter()
                .map(|(k, v)| (k.clone(), v.clone().into()))
                .collect(),
        ),
    );
    table.insert("proxies".into(), toml::Value::try_from(&p.proxies)?);
    Ok(toml::Value::Table(table))
}
fn save_preferences(before: &Preferences, next: &Preferences) -> Result<(), String> {
    let path =
        default_user_config_path(&EnvVars::from_process()).with_file_name("preferences.toml");
    update_preferences(&path, before, next).map_err(|e| e.to_string())
}

fn update_preferences(path: &Path, before: &Preferences, next: &Preferences) -> Result<()> {
    let dir = path.parent().context("Missing preferences directory")?;
    ensure_private_dir(dir)?;
    // 被替换文件的锁不会随 rename 转移，锁定稳定的父目录再合并本客户端的变更。
    let lock = fs::File::open(dir)?;
    rustix::fs::flock(&lock, rustix::fs::FlockOperation::LockExclusive)?;
    let read = match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_file() => Some(fs::read_to_string(path)?.parse::<toml::Table>()?),
        Ok(_) => bail!("Expected a regular preferences file"),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(e.into()),
    };
    let next_value = preference_value(next)?;
    let value = if let Some(existing) = read {
        parse_preferences(&existing)?;
        let mut merged = toml::Value::Table(existing);
        merge_preference_changes(&mut merged, &preference_value(before)?, &next_value);
        let table = merged.as_table_mut().context("invalid preferences")?;
        if before.palette != next.palette {
            // 旧主题别名与实际色板必须成对更新。
            for key in ["theme", "modern_theme"] {
                table.remove(key);
                if let Some(v) = next_value.get(key) {
                    table.insert(key.into(), v.clone());
                }
            }
        }
        parse_preferences(table)?;
        merged
    } else {
        next_value
    };
    save_private_file(path, &toml::to_string(&value)?)
}

fn merge_preference_changes(current: &mut toml::Value, previous: &toml::Value, next: &toml::Value) {
    if previous == next {
        return;
    }
    if let (Some(values), Some(before), Some(after)) =
        (current.as_table_mut(), previous.as_table(), next.as_table())
    {
        for key in before.keys().filter(|k| !after.contains_key(*k)) {
            values.remove(key);
        }
        for (key, value) in after {
            match (values.get_mut(key), before.get(key)) {
                (Some(now), Some(old)) => merge_preference_changes(now, old, value),
                (_, old) if old != Some(value) => {
                    values.insert(key.clone(), value.clone());
                }
                _ => {}
            }
        }
    } else {
        current.clone_from(next);
    }
}

/// 将 `AppConfig` 原子写入磁盘并限制权限为 `0600`。
pub fn save_app_config(path: &Path, config: &AppConfig) -> Result<()> {
    save_private_file(path, &config.to_toml_string()?)
}
pub(crate) fn save_private_file(path: &Path, content: &str) -> Result<()> {
    let parent = path.parent().filter(|p| !p.as_os_str().is_empty());
    if let Some(dir) = parent {
        ensure_private_dir(dir)?;
    }

    if let Ok(meta) = fs::symlink_metadata(path) {
        if meta.file_type().is_symlink() {
            bail!(
                "refusing to overwrite symlink config file '{}'",
                path.display()
            );
        }
    }

    let tmp_dir = parent.unwrap_or_else(|| Path::new("."));
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("app.toml");
    let pid = std::process::id();
    let seq = SAVE_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp_path = tmp_dir.join(format!(".{file_name}.tmp.{pid}.{seq}"));

    let write_res = (|| -> Result<()> {
        let mut file = create_private_file(&tmp_path)?;
        file.write_all(content.as_bytes())
            .with_context(|| format!("failed to write temporary file '{}'", tmp_path.display()))?;
        file.sync_all()
            .with_context(|| format!("failed to sync temporary file '{}'", tmp_path.display()))?;
        enforce_mode_0600(&tmp_path)?;
        fs::rename(&tmp_path, path).with_context(|| {
            format!(
                "failed to persist config file from '{}' to '{}'",
                tmp_path.display(),
                path.display()
            )
        })?;
        fs::File::open(tmp_dir)?.sync_all()?;
        Ok(())
    })();

    if write_res.is_err() {
        let _ = fs::remove_file(&tmp_path);
    }
    write_res
}

fn resolve_config_file_path(
    cli: &Cli,
    env: &EnvVars,
    system_fallback_path: Option<&Path>,
) -> Result<Option<PathBuf>> {
    // 显式指定路径（CLI > CORDTUI_CONFIG）不存在时必须显式报错，防止静默跳过错误路径。
    if let Some(explicit) = cli.config.as_ref().or(env.config.as_ref()) {
        if !explicit.exists() {
            bail!(
                "specified config file '{}' does not exist",
                explicit.display()
            );
        }
        return Ok(Some(explicit.clone()));
    }

    let user_path = default_user_config_path(env);
    if user_path.exists() {
        return Ok(Some(user_path));
    }

    if let Some(sys_path) = system_fallback_path {
        if sys_path.exists() {
            return Ok(Some(sys_path.to_path_buf()));
        }
    }

    Ok(None)
}

fn merge_config(
    cli: &Cli,
    env: &EnvVars,
    file: &FileConfig,
    config_path: Option<PathBuf>,
) -> Result<AppConfig> {
    let socket = cli
        .socket
        .clone()
        .or_else(|| env.socket.clone())
        .or_else(|| file.socket.clone())
        .unwrap_or_else(|| PathBuf::from(DEFAULT_SYSTEM_DAEMON_SOCKET));

    let concord_bin = cli
        .concord_bin
        .clone()
        .or_else(|| env.concord_bin.clone())
        .or_else(|| file.concord_bin.clone())
        .unwrap_or_else(|| PathBuf::from(DEFAULT_CONCORD_BIN));

    let request_timeout_ms = match env.request_timeout_ms.as_deref() {
        Some(raw) => parse_positive_u64(raw, "CORDTUI_REQUEST_TIMEOUT_MS")?,
        None => match file.request_timeout_ms {
            Some(0) => bail!("invalid [backend].request_timeout_ms: must be greater than 0"),
            Some(v) => v,
            None => DEFAULT_REQUEST_TIMEOUT_MS,
        },
    };

    let delay_test_url = env
        .delay_test_url
        .as_deref()
        .or(file.delay_test_url.as_deref())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned);

    let delay_test_timeout_ms = match env.delay_test_timeout_ms.as_deref() {
        Some(raw) => parse_positive_u32(raw, "CORDTUI_DELAY_TEST_TIMEOUT_MS")?,
        None => match file.delay_test_timeout_ms {
            Some(0) => bail!("invalid [ui].delay_test_timeout_ms: must be greater than 0"),
            Some(v) => v,
            None => DEFAULT_DELAY_TEST_TIMEOUT_MS,
        },
    };

    let delay_test_concurrency = match env.delay_test_concurrency.as_deref() {
        Some(raw) => parse_positive_usize(raw, "CORDTUI_DELAY_TEST_CONCURRENCY")?,
        None => match file.delay_test_concurrency {
            Some(0) => bail!("invalid [ui].delay_test_concurrency: must be greater than 0"),
            Some(v) => v,
            None => DEFAULT_DELAY_TEST_CONCURRENCY,
        },
    };

    let log_buffer_capacity = match env.log_buffer_capacity.as_deref() {
        Some(raw) => parse_positive_usize(raw, "CORDTUI_LOG_BUFFER_CAPACITY")?,
        None => match file.log_buffer_capacity {
            Some(0) => bail!("invalid [ui].log_buffer_capacity: must be greater than 0"),
            Some(v) => v,
            None => DEFAULT_LOG_BUFFER_CAPACITY,
        },
    };

    let mouse_enabled = if cli.no_mouse {
        false
    } else if let Some(raw) = env.mouse_enabled.as_deref() {
        parse_bool(raw, "CORDTUI_MOUSE_ENABLED")?
    } else {
        file.mouse_enabled.unwrap_or(DEFAULT_MOUSE_ENABLED)
    };

    let preferred = file
        .preferences
        .as_ref()
        .and_then(|p| p.language)
        .map(|lang| lang.as_str());
    let language = match env
        .language
        .as_deref()
        .or(preferred)
        .or(file.language.as_deref())
    {
        Some(raw) => raw.parse::<UiLanguage>().map_err(|_| {
            anyhow::anyhow!("invalid UI language '{raw}': expected 'zh-CN' or 'en-US'")
        })?,
        None => UiLanguage::ZhCn,
    };

    let probe_exit_ip = file.probe_exit_ip.unwrap_or(DEFAULT_PROBE_EXIT_IP);
    let service_probes = file
        .service_probes
        .clone()
        .unwrap_or_else(default_service_probes);

    let log_file = cli
        .log_file
        .clone()
        .or_else(|| env.log_file.clone())
        .or_else(|| file.log_file.clone())
        .unwrap_or_else(|| default_log_file_path(env));

    let log_level = cli
        .log_level
        .clone()
        .or_else(|| env.log_level.clone())
        .or_else(|| file.log_level.clone())
        .unwrap_or_else(|| DEFAULT_LOG_LEVEL.to_owned());

    Ok(AppConfig {
        config_path,
        backend: BackendSettings {
            socket,
            concord_bin,
            request_timeout_ms,
        },
        ui: UiSettings {
            preferences: file.preferences.clone().unwrap_or_default(),
            delay_test_url,
            delay_test_timeout_ms,
            delay_test_concurrency,
            log_buffer_capacity,
            mouse_enabled,
            language,
            probe_exit_ip,
            service_probes,
        },
        logging: LoggingSettings {
            file: log_file,
            level: log_level,
        },
    })
}

fn env_string(key: &str) -> Option<String> {
    std::env::var(key).ok().filter(|v| !v.is_empty())
}

fn env_path(key: &str) -> Option<PathBuf> {
    std::env::var_os(key)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
}

fn optional_table<'a>(root: &'a toml::Table, section: &str) -> Result<Option<&'a toml::Table>> {
    match root.get(section) {
        None => Ok(None),
        Some(toml::Value::Table(tbl)) => Ok(Some(tbl)),
        Some(_) => bail!("invalid [{section}]: expected TOML table"),
    }
}

fn optional_non_empty_string(
    table: &toml::Table,
    section: &str,
    key: &str,
) -> Result<Option<String>> {
    match table.get(key) {
        None => Ok(None),
        Some(toml::Value::String(val)) => {
            let trimmed = val.trim();
            Ok((!trimmed.is_empty()).then(|| trimmed.to_owned()))
        }
        Some(_) => bail!("invalid [{section}].{key}: expected string"),
    }
}

fn optional_string_allow_empty(
    table: &toml::Table,
    section: &str,
    key: &str,
) -> Result<Option<String>> {
    match table.get(key) {
        None => Ok(None),
        Some(toml::Value::String(val)) => Ok(Some(val.clone())),
        Some(_) => bail!("invalid [{section}].{key}: expected string"),
    }
}

fn optional_u64(table: &toml::Table, section: &str, key: &str) -> Result<Option<u64>> {
    match table.get(key) {
        None => Ok(None),
        Some(toml::Value::Integer(val)) => u64::try_from(*val).map(Some).map_err(|_| {
            anyhow::anyhow!("invalid [{section}].{key}: expected non-negative integer")
        }),
        Some(_) => bail!("invalid [{section}].{key}: expected integer"),
    }
}

fn optional_u32(table: &toml::Table, section: &str, key: &str) -> Result<Option<u32>> {
    match table.get(key) {
        None => Ok(None),
        Some(toml::Value::Integer(val)) => u32::try_from(*val)
            .map(Some)
            .map_err(|_| anyhow::anyhow!("invalid [{section}].{key}: expected u32 integer")),
        Some(_) => bail!("invalid [{section}].{key}: expected integer"),
    }
}

fn optional_usize(table: &toml::Table, section: &str, key: &str) -> Result<Option<usize>> {
    match table.get(key) {
        None => Ok(None),
        Some(toml::Value::Integer(val)) => usize::try_from(*val).map(Some).map_err(|_| {
            anyhow::anyhow!("invalid [{section}].{key}: expected non-negative integer")
        }),
        Some(_) => bail!("invalid [{section}].{key}: expected integer"),
    }
}

fn optional_bool(table: &toml::Table, section: &str, key: &str) -> Result<Option<bool>> {
    match table.get(key) {
        None => Ok(None),
        Some(toml::Value::Boolean(val)) => Ok(Some(*val)),
        Some(_) => bail!("invalid [{section}].{key}: expected boolean"),
    }
}

fn optional_service_probes(
    table: &toml::Table,
    section: &str,
    key: &str,
) -> Result<Option<Vec<ServiceProbeTarget>>> {
    let Some(raw) = table.get(key) else {
        return Ok(None);
    };
    let toml::Value::Array(items) = raw else {
        bail!("invalid [{section}].{key}: expected array of tables with name and url");
    };
    let mut out = Vec::with_capacity(items.len());
    for (idx, item) in items.iter().enumerate() {
        let toml::Value::Table(entry) = item else {
            bail!("invalid [{section}].{key}[{idx}]: expected table with name and url");
        };
        let name = optional_non_empty_string(entry, section, "name")?.ok_or_else(|| {
            anyhow::anyhow!("invalid [{section}].{key}[{idx}].name: must be a non-empty string")
        })?;
        let url = optional_non_empty_string(entry, section, "url")?.ok_or_else(|| {
            anyhow::anyhow!("invalid [{section}].{key}[{idx}].url: must be a non-empty string")
        })?;
        out.push(ServiceProbeTarget { name, url });
    }
    Ok(Some(out))
}

fn parse_positive_u64(raw: &str, name: &str) -> Result<u64> {
    let parsed: u64 = raw
        .trim()
        .parse()
        .with_context(|| format!("invalid {name}: expected positive integer"))?;
    if parsed == 0 {
        bail!("invalid {name}: must be greater than 0");
    }
    Ok(parsed)
}

fn parse_positive_u32(raw: &str, name: &str) -> Result<u32> {
    let parsed: u32 = raw
        .trim()
        .parse()
        .with_context(|| format!("invalid {name}: expected positive integer"))?;
    if parsed == 0 {
        bail!("invalid {name}: must be greater than 0");
    }
    Ok(parsed)
}

fn parse_positive_usize(raw: &str, name: &str) -> Result<usize> {
    let parsed: usize = raw
        .trim()
        .parse()
        .with_context(|| format!("invalid {name}: expected positive integer"))?;
    if parsed == 0 {
        bail!("invalid {name}: must be greater than 0");
    }
    Ok(parsed)
}

fn parse_bool(raw: &str, name: &str) -> Result<bool> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "1" | "true" | "yes" | "on" => Ok(true),
        "0" | "false" | "no" | "off" => Ok(false),
        _ => bail!("invalid {name}: expected boolean (true/false/1/0/on/off)"),
    }
}

fn ensure_private_dir(dir: &Path) -> Result<()> {
    if !dir.exists() {
        fs::create_dir_all(dir)
            .with_context(|| format!("failed to create config directory '{}'", dir.display()))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(dir, fs::Permissions::from_mode(0o700));
        }
    }
    Ok(())
}

fn create_private_file(path: &Path) -> Result<fs::File> {
    let mut opts = OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    opts.open(path).with_context(|| {
        format!(
            "failed to create temporary config file '{}'",
            path.display()
        )
    })
}

fn enforce_mode_0600(path: &Path) -> Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o600))
            .with_context(|| format!("failed to set 0600 permissions on '{}'", path.display()))?;
    }
    #[cfg(not(unix))]
    {
        let _ = path;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;

    #[test]
    fn preferences_merge_independent_clients_and_keep_unknown_keys() {
        use cordtui_tui::preferences::Palette;
        let dir = std::env::temp_dir().join(format!("cordtui-prefs-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("preferences.toml");
        fs::write(&path, "future_key=5\n").unwrap();
        let base = Preferences::default();
        let mut a = base.clone();
        a.palette = Palette::Jade;
        a.density = cordtui_tui::preferences::Density::Compact;
        a.language = Some(UiLanguage::EnUs);
        a.bind("proxies", "F7").unwrap();
        let mut b = base.clone();
        b.proxies.hide_timeout_proxies = true;
        b.show_region_code = true;
        b.refresh_mode = cordtui_tui::preferences::RefreshMode::Economy;
        std::thread::scope(|scope| {
            scope.spawn(|| update_preferences(&path, &base, &a).unwrap());
            scope.spawn(|| update_preferences(&path, &base, &b).unwrap());
        });
        let table: toml::Table = fs::read_to_string(&path).unwrap().parse().unwrap();
        assert_eq!(table["future_key"].as_integer(), Some(5));
        let saved = parse_preferences(&table).unwrap();
        assert_eq!(saved.palette, Palette::Jade);
        assert_eq!(saved.density, a.density);
        assert_eq!(saved.refresh_mode, b.refresh_mode);
        assert_eq!(saved.language, Some(UiLanguage::EnUs));
        assert_eq!(saved.shortcuts, a.shortcuts);
        assert!(saved.show_region_code && saved.proxies.hide_timeout_proxies);
        fs::write(&path, "malformed=[").unwrap();
        assert!(update_preferences(&path, &base, &a).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), "malformed=[");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn daily_checks_default_on_and_can_be_disabled_independently() {
        let old = parse_preferences(&"today=true".parse().unwrap()).unwrap();
        assert!(!old.disable_auto_check);
        let off = parse_preferences(&"auto_check_updates=false".parse().unwrap()).unwrap();
        assert!(off.disable_auto_check);
        assert_eq!(
            parse_preferences(preference_value(&off).unwrap().as_table().unwrap()).unwrap(),
            off
        );
    }

    #[test]
    fn refresh_modes_round_trip_with_old_and_invalid_preferences() {
        use cordtui_tui::preferences::RefreshMode;
        let mut prefs = parse_preferences(&"theme='Ocean'".parse().unwrap()).unwrap();
        assert_eq!(prefs.refresh_mode, RefreshMode::Balanced);
        for mode in RefreshMode::ALL {
            prefs.refresh_mode = mode;
            let saved = preference_value(&prefs).unwrap();
            assert_eq!(parse_preferences(saved.as_table().unwrap()).unwrap(), prefs);
        }
        assert!(parse_preferences(&"refresh_mode='unknown'".parse().unwrap()).is_err());
    }

    #[test]
    fn density_round_trips_and_old_preferences_keep_comfortable_spacing() {
        use cordtui_tui::preferences::Density;
        let mut prefs = parse_preferences(&"theme='Ocean'".parse().unwrap()).unwrap();
        assert_eq!(prefs.density, Density::Comfortable);
        for d in Density::ALL {
            prefs.density = d;
            let saved = preference_value(&prefs).unwrap();
            assert_eq!(parse_preferences(saved.as_table().unwrap()).unwrap(), prefs);
        }
        assert!(parse_preferences(&"density='unknown'".parse().unwrap()).is_err());
    }

    #[test]
    fn proxy_preferences_round_trip_alongside_legacy_settings() {
        use cordtui_domain::ProxySortOrder;
        use cordtui_tui::{ProxiesLayout, ProxiesViewMode, ProxyCardSize};
        let old = "theme='Jade'\ntoday=true\n[shortcuts]\nproxies='F7'";
        let mut prefs = parse_preferences(&old.parse().unwrap()).unwrap();
        assert_eq!(prefs.proxies, Default::default());
        let view = &mut prefs.proxies;
        view.sort = ProxySortOrder::DelayAsc;
        view.view_mode = ProxiesViewMode::List;
        view.layout = ProxiesLayout::Loose;
        view.card_size = ProxyCardSize::Compact;
        view.hide_timeout_proxies = true;
        view.selected_group = Some("示例 / Sample".into());
        view.collapsed_groups.insert("Other".into());
        let encoded = toml::to_string(&preference_value(&prefs).unwrap()).unwrap();
        assert_eq!(parse_preferences(&encoded.parse().unwrap()).unwrap(), prefs);
        let partial =
            parse_app_toml("[ui.preferences.proxies]\nhide_timeout_proxies=true").unwrap();
        let view = partial.preferences.unwrap().proxies;
        assert!(view.hide_timeout_proxies);
        assert_eq!(view.layout, ProxiesLayout::Standard);
    }

    #[test]
    fn palettes_round_trip_including_legacy_names() {
        use cordtui_tui::preferences::Palette;
        assert_eq!(
            parse_preferences(&toml::Table::new()).unwrap().palette,
            Palette::Obsidian
        );
        for palette in Palette::ALL {
            let mut table = toml::Table::new();
            table.insert("theme".into(), palette.label().to_ascii_lowercase().into());
            let prefs = parse_preferences(&table).unwrap();
            assert_eq!(prefs.palette, palette);
            let saved = preference_value(&prefs).unwrap();
            let saved = saved.as_table().unwrap();
            assert!(matches!(
                saved["theme"].as_str(),
                Some("Amber" | "Ocean" | "Jade" | "OLED" | "Light")
            ));
            assert_eq!(parse_preferences(saved).unwrap().palette, palette);
            if legacy_theme(palette) == palette {
                assert!(!saved.contains_key("modern_theme"));
                assert_eq!(saved["theme"].as_str(), Some(palette.label()));
            }
        }
    }
    #[test]
    fn explicit_theme_changes_override_stale_modern_choices() {
        use cordtui_tui::preferences::Palette;
        let mut table: toml::Table = "theme='Jade'\nmodern_theme='Aurora'".parse().unwrap();
        assert_eq!(parse_preferences(&table).unwrap().palette, Palette::Jade);
        table.insert("theme".into(), "unknown".into());
        assert!(parse_preferences(&table).is_err());
    }
    #[test]
    fn zero_config_defaults_point_to_system_cordd_socket() {
        let cli = Cli::try_parse_from(["cordtui"]).unwrap();
        let cfg = load_config_with_env(&cli, &EnvVars::default(), None).unwrap();
        assert_eq!(cfg.config_path, None);
        assert_eq!(
            cfg.backend.socket,
            PathBuf::from(DEFAULT_SYSTEM_DAEMON_SOCKET)
        );
        assert_eq!(cfg.ui.language, UiLanguage::ZhCn);
        assert!(cfg.ui.probe_exit_ip);
        cfg.ensure_valid().unwrap();
    }

    #[test]
    fn merge_priority_is_cli_over_env_over_file_over_default() {
        let cli = Cli::try_parse_from(["cordtui", "--socket", "/tmp/cli-ctl.sock", "--no-mouse"])
            .unwrap();

        let env = EnvVars {
            socket: Some(PathBuf::from("/tmp/env-ctl.sock")),
            concord_bin: Some(PathBuf::from("/env/bin/concord")),
            request_timeout_ms: Some("15000".to_owned()),
            delay_test_concurrency: Some("24".to_owned()),
            log_level: Some("debug".to_owned()),
            ..EnvVars::default()
        };

        let file = parse_app_toml(
            r#"
[backend]
socket = "/tmp/file-ctl.sock"
concord_bin = "/file/bin/concord"
request_timeout_ms = 12000

[ui]
delay_test_url = "https://example.com/generate_204"
delay_test_timeout_ms = 3500
delay_test_concurrency = 8
log_buffer_capacity = 4096
mouse_enabled = true

[logging]
file = "/tmp/cordtui-file.log"
level = "warn"
"#,
        )
        .unwrap();

        let merged = merge_config(&cli, &env, &file, None).unwrap();
        assert_eq!(merged.backend.socket, PathBuf::from("/tmp/cli-ctl.sock"));
        assert_eq!(
            merged.backend.concord_bin,
            PathBuf::from("/env/bin/concord")
        );
        assert_eq!(merged.backend.request_timeout_ms, 15_000);
        assert_eq!(
            merged.ui.delay_test_url.as_deref(),
            Some("https://example.com/generate_204")
        );
        assert_eq!(merged.ui.delay_test_timeout_ms, 3500);
        assert_eq!(merged.ui.delay_test_concurrency, 24);
        assert_eq!(merged.ui.log_buffer_capacity, 4096);
        assert!(!merged.ui.mouse_enabled);
        assert_eq!(merged.logging.file, PathBuf::from("/tmp/cordtui-file.log"));
        assert_eq!(merged.logging.level, "debug");
    }

    #[test]
    fn ui_language_and_probe_settings_parse_merge_and_roundtrip() {
        let cli = Cli::try_parse_from(["cordtui"]).unwrap();

        let file = parse_app_toml(
            r#"
[ui]
language = "zh-CN"
probe_exit_ip = false

[[ui.service_probes]]
name = "Example"
url = "https://example.com/generate_204"
"#,
        )
        .unwrap();

        let env = EnvVars {
            language: Some("en_us".to_owned()),
            ..EnvVars::default()
        };
        let merged = merge_config(&cli, &env, &file, None).unwrap();
        assert_eq!(merged.ui.language, UiLanguage::EnUs);
        assert!(!merged.ui.probe_exit_ip);

        let serialized = merged.to_toml_string().unwrap();
        let reparsed = parse_app_toml(&serialized).unwrap();
        let roundtrip = merge_config(&cli, &EnvVars::default(), &reparsed, None).unwrap();
        assert_eq!(roundtrip.ui.language, UiLanguage::EnUs);
        assert!(!roundtrip.ui.probe_exit_ip);
        assert_eq!(roundtrip.ui.service_probes, merged.ui.service_probes);

        let bad_env = EnvVars {
            language: Some("jp-JP".to_owned()),
            ..EnvVars::default()
        };
        assert!(merge_config(&cli, &bad_env, &FileConfig::default(), None).is_err());
    }
}
