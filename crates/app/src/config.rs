//! 应用配置模型、`app.toml` 读写（`0600` 权限保护）及 `CLI > env > app.toml > default` 合并逻辑。

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use anyhow::{Context, Result, bail};
use cordtui_backend_daemon::{DEFAULT_DAEMON_SOCKET_SYSTEM, DaemonBackendConfig};
use cordtui_backend_rest::{RestBackendConfig, default_exit_ip_urls};
use cordtui_domain::{BackendCapabilities, ServiceProbeTarget, UiLanguage, default_service_probes};
use cordtui_profile_store::{ProfileStoreConfig, StorePaths};
use cordtui_tui::TuiConfig;

use crate::cli::Cli;

pub const DEFAULT_BACKEND_MODE: &str = "rest";
pub const DEFAULT_SYSTEM_DAEMON_SOCKET: &str = DEFAULT_DAEMON_SOCKET_SYSTEM;
pub const DEFAULT_CONTROLLER_URL: &str = "http://127.0.0.1:9090";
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

/// 后端运行模式。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BackendMode {
    #[default]
    Rest,
    Daemon,
}

impl BackendMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Rest => "rest",
            Self::Daemon => "daemon",
        }
    }

    pub fn parse(raw: &str) -> Result<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "rest" => Ok(Self::Rest),
            "daemon" => Ok(Self::Daemon),
            other => bail!("unsupported backend.mode '{other}': expected 'rest' or 'daemon'"),
        }
    }
}

/// 部署目录模式：用户级 XDG 目录或系统级 systemd 目录。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DeploymentMode {
    #[default]
    User,
    System,
}

impl DeploymentMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::User => "user",
            Self::System => "system",
        }
    }

    pub fn parse(raw: &str) -> Result<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "user" => Ok(Self::User),
            "system" => Ok(Self::System),
            other => bail!("unsupported backend.deployment '{other}': expected 'user' or 'system'"),
        }
    }
}

/// `[backend]` 合并后的运行配置。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackendSettings {
    pub mode: BackendMode,
    pub socket: PathBuf,
    pub controller: String,
    pub controller_addr: String,
    pub secret: Option<String>,
    pub concord_bin: PathBuf,
    pub request_timeout_ms: u64,
    pub deployment: DeploymentMode,
    pub store_paths: StorePaths,
}

/// `[ui]` 合并后的运行配置。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiSettings {
    pub delay_test_url: Option<String>,
    pub delay_test_timeout_ms: u32,
    pub delay_test_concurrency: usize,
    pub log_buffer_capacity: usize,
    pub mouse_enabled: bool,
    pub language: UiLanguage,
    pub probe_exit_ip: bool,
    pub exit_ip_urls: Option<Vec<String>>,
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
    /// 基于给定环境构造安全默认配置（不依赖磁盘上已有 `app.toml`）。
    pub fn default_for_env(env: &EnvVars) -> Self {
        let store_paths = StorePaths::user_from_env(env.xdg_config_home.clone(), env.home.clone());
        let socket = default_daemon_socket_path(DeploymentMode::User, env, &store_paths, false);
        Self {
            config_path: None,
            backend: BackendSettings {
                mode: BackendMode::Rest,
                socket,
                controller: DEFAULT_CONTROLLER_URL.to_owned(),
                controller_addr: "127.0.0.1:9090".to_owned(),
                secret: None,
                concord_bin: PathBuf::from(DEFAULT_CONCORD_BIN),
                request_timeout_ms: DEFAULT_REQUEST_TIMEOUT_MS,
                deployment: DeploymentMode::User,
                store_paths,
            },
            ui: UiSettings {
                delay_test_url: None,
                delay_test_timeout_ms: DEFAULT_DELAY_TEST_TIMEOUT_MS,
                delay_test_concurrency: DEFAULT_DELAY_TEST_CONCURRENCY,
                log_buffer_capacity: DEFAULT_LOG_BUFFER_CAPACITY,
                mouse_enabled: DEFAULT_MOUSE_ENABLED,
                language: UiLanguage::ZhCn,
                probe_exit_ip: DEFAULT_PROBE_EXIT_IP,
                exit_ip_urls: None,
                service_probes: default_service_probes(),
            },
            logging: LoggingSettings {
                file: default_log_file_path(env),
                level: DEFAULT_LOG_LEVEL.to_owned(),
            },
        }
    }

    /// 校验当前后端模式配置是否合法（路线 1 `rest` 与路线 2 `daemon` 均已支持）。
    pub fn ensure_supported_backend(&self) -> Result<()> {
        match self.backend.mode {
            BackendMode::Rest => Ok(()),
            BackendMode::Daemon => {
                if self.backend.socket.as_os_str().is_empty() {
                    bail!("backend.mode = \"daemon\" requires a non-empty [backend].socket path");
                }
                Ok(())
            }
        }
    }

    pub fn to_daemon_backend_config(&self) -> DaemonBackendConfig {
        DaemonBackendConfig {
            socket_path: self.backend.socket.clone(),
            request_timeout_ms: self.backend.request_timeout_ms,
            fallback_capabilities: BackendCapabilities::daemon_native(),
        }
    }

    pub fn to_rest_backend_config(&self) -> RestBackendConfig {
        RestBackendConfig {
            base_url: self.backend.controller.clone(),
            secret: self.backend.secret.clone(),
            request_timeout_ms: self.backend.request_timeout_ms,
            exit_ip_urls: self
                .ui
                .exit_ip_urls
                .clone()
                .filter(|urls| !urls.is_empty())
                .unwrap_or_else(default_exit_ip_urls),
        }
    }

    pub fn to_profile_store_config(&self) -> ProfileStoreConfig {
        ProfileStoreConfig {
            paths: self.backend.store_paths.clone(),
            concord_bin: self.backend.concord_bin.clone(),
            controller_addr: self.backend.controller_addr.clone(),
            controller_secret: self.backend.secret.clone().unwrap_or_default(),
        }
    }

    pub fn to_tui_config(&self) -> TuiConfig {
        TuiConfig {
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
    pub fn to_toml_string(&self) -> String {
        let mut root = toml::Table::new();

        let mut backend = toml::Table::new();
        backend.insert(
            "mode".to_owned(),
            toml::Value::String(self.backend.mode.as_str().to_owned()),
        );
        backend.insert(
            "socket".to_owned(),
            toml::Value::String(self.backend.socket.to_string_lossy().into_owned()),
        );
        backend.insert(
            "controller".to_owned(),
            toml::Value::String(self.backend.controller.clone()),
        );
        if let Some(secret) = self.backend.secret.as_deref() {
            backend.insert("secret".to_owned(), toml::Value::String(secret.to_owned()));
        }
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
        backend.insert(
            "deployment".to_owned(),
            toml::Value::String(self.backend.deployment.as_str().to_owned()),
        );
        backend.insert(
            "config_dir".to_owned(),
            toml::Value::String(
                self.backend
                    .store_paths
                    .config_dir
                    .to_string_lossy()
                    .into_owned(),
            ),
        );
        backend.insert(
            "state_dir".to_owned(),
            toml::Value::String(
                self.backend
                    .store_paths
                    .state_dir
                    .to_string_lossy()
                    .into_owned(),
            ),
        );
        backend.insert(
            "active_config_path".to_owned(),
            toml::Value::String(
                self.backend
                    .store_paths
                    .active_config_path
                    .to_string_lossy()
                    .into_owned(),
            ),
        );
        root.insert("backend".to_owned(), toml::Value::Table(backend));

        let mut ui = toml::Table::new();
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
        if let Some(urls) = self.ui.exit_ip_urls.as_ref() {
            ui.insert(
                "exit_ip_urls".to_owned(),
                toml::Value::Array(urls.iter().cloned().map(toml::Value::String).collect()),
            );
        }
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

        root.to_string()
    }
}

/// 进程环境变量快照，测试可直接构造以验证优先级合并而不污染全局 env。
#[derive(Debug, Clone, Default)]
pub struct EnvVars {
    pub xdg_config_home: Option<PathBuf>,
    pub xdg_state_home: Option<PathBuf>,
    pub xdg_runtime_dir: Option<PathBuf>,
    pub home: Option<PathBuf>,
    pub config: Option<PathBuf>,
    pub backend_mode: Option<String>,
    pub socket: Option<PathBuf>,
    pub controller: Option<String>,
    pub secret: Option<String>,
    pub concord_bin: Option<PathBuf>,
    pub request_timeout_ms: Option<String>,
    pub config_dir: Option<PathBuf>,
    pub state_dir: Option<PathBuf>,
    pub active_config_path: Option<PathBuf>,
    pub deployment: Option<String>,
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
            xdg_runtime_dir: env_path("XDG_RUNTIME_DIR"),
            home: env_path("HOME"),
            config: env_path("CORDTUI_CONFIG"),
            backend_mode: env_string("CORDTUI_BACKEND_MODE"),
            socket: env_path("CORDTUI_SOCKET"),
            controller: env_string("CORDTUI_CONTROLLER"),
            secret: env_string("CORDTUI_SECRET"),
            concord_bin: env_path("CORDTUI_CONCORD_BIN"),
            request_timeout_ms: env_string("CORDTUI_REQUEST_TIMEOUT_MS"),
            config_dir: env_path("CORDTUI_CONFIG_DIR"),
            state_dir: env_path("CORDTUI_STATE_DIR"),
            active_config_path: env_path("CORDTUI_ACTIVE_CONFIG_PATH"),
            deployment: env_string("CORDTUI_DEPLOYMENT"),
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

/// 从 `app.toml` 解析得到的原始可选字段集合。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FileConfig {
    pub backend_mode: Option<String>,
    pub socket: Option<PathBuf>,
    pub controller: Option<String>,
    pub secret: Option<String>,
    pub concord_bin: Option<PathBuf>,
    pub request_timeout_ms: Option<u64>,
    pub config_dir: Option<PathBuf>,
    pub state_dir: Option<PathBuf>,
    pub active_config_path: Option<PathBuf>,
    pub deployment: Option<String>,
    pub delay_test_url: Option<String>,
    pub delay_test_timeout_ms: Option<u32>,
    pub delay_test_concurrency: Option<usize>,
    pub log_buffer_capacity: Option<usize>,
    pub mouse_enabled: Option<bool>,
    pub language: Option<String>,
    pub probe_exit_ip: Option<bool>,
    pub exit_ip_urls: Option<Vec<String>>,
    pub service_probes: Option<Vec<ServiceProbeTarget>>,
    pub log_file: Option<PathBuf>,
    pub log_level: Option<String>,
}

/// 加载并合并配置（使用当前进程环境变量，并启用 `/etc/cordtui/app.toml` 默认回退）。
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

    merge_config(cli, env, &file_cfg, resolved_path)
}

/// 计算用户默认 `app.toml` 路径：`$XDG_CONFIG_HOME/cordtui/app.toml` 回退 `$HOME/.config/cordtui/app.toml`。
pub fn default_user_config_path(env: &EnvVars) -> PathBuf {
    let paths = StorePaths::user_from_env(env.xdg_config_home.clone(), env.home.clone());
    paths.config_dir.join("app.toml")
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
        cfg.backend_mode = optional_non_empty_string(backend, "backend", "mode")?;
        cfg.socket = optional_non_empty_string(backend, "backend", "socket")?.map(PathBuf::from);
        cfg.controller = optional_non_empty_string(backend, "backend", "controller")?;
        cfg.secret = optional_string_allow_empty(backend, "backend", "secret")?;
        cfg.concord_bin =
            optional_non_empty_string(backend, "backend", "concord_bin")?.map(PathBuf::from);
        cfg.request_timeout_ms = optional_u64(backend, "backend", "request_timeout_ms")?;
        cfg.config_dir =
            optional_non_empty_string(backend, "backend", "config_dir")?.map(PathBuf::from);
        cfg.state_dir =
            optional_non_empty_string(backend, "backend", "state_dir")?.map(PathBuf::from);
        cfg.active_config_path =
            optional_non_empty_string(backend, "backend", "active_config_path")?.map(PathBuf::from);
        cfg.deployment = optional_non_empty_string(backend, "backend", "deployment")?;
    }

    if let Some(ui) = optional_table(&root, "ui")? {
        cfg.delay_test_url = optional_string_allow_empty(ui, "ui", "delay_test_url")?;
        cfg.delay_test_timeout_ms = optional_u32(ui, "ui", "delay_test_timeout_ms")?;
        cfg.delay_test_concurrency = optional_usize(ui, "ui", "delay_test_concurrency")?;
        cfg.log_buffer_capacity = optional_usize(ui, "ui", "log_buffer_capacity")?;
        cfg.mouse_enabled = optional_bool(ui, "ui", "mouse_enabled")?;
        cfg.language = optional_non_empty_string(ui, "ui", "language")?;
        cfg.probe_exit_ip = optional_bool(ui, "ui", "probe_exit_ip")?;
        cfg.exit_ip_urls = optional_string_array(ui, "ui", "exit_ip_urls")?;
        cfg.service_probes = optional_service_probes(ui, "ui", "service_probes")?;
    }

    if let Some(logging) = optional_table(&root, "logging")? {
        cfg.log_file = optional_non_empty_string(logging, "logging", "file")?.map(PathBuf::from);
        cfg.log_level = optional_non_empty_string(logging, "logging", "level")?;
    }

    Ok(cfg)
}

/// 将 `AppConfig` 原子写入磁盘并强制限制文件权限为 `0600`（防止 secret 泄露给其他本地用户）。
pub fn save_app_config(path: &Path, config: &AppConfig) -> Result<()> {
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

    let content = config.to_toml_string();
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
        Ok(())
    })();

    if write_res.is_err() {
        let _ = fs::remove_file(&tmp_path);
    }
    write_res
}

/// 若目标 `app.toml` 尚不存在，则以 `0600` 权限原子写入默认配置并返回 `Ok(true)`；
/// 若文件已存在则保持原状并返回 `Ok(false)`。
pub fn ensure_config_file(path: &Path, config: &AppConfig) -> Result<bool> {
    if path.exists() || fs::symlink_metadata(path).is_ok() {
        return Ok(false);
    }
    save_app_config(path, config)?;
    Ok(true)
}

/// 从完整控制器 URL 提取 `host:port`（用于 `ProfileStoreConfig.controller_addr`），
/// 剥离 `http://`/`https://`、可选 `userinfo@` 及尾部路径/查询参数/片段。
pub fn extract_controller_addr(controller: &str) -> Result<(String, String)> {
    let trimmed = controller.trim();
    if trimmed.is_empty() {
        bail!("controller URL must not be empty");
    }

    let lower = trimmed.to_ascii_lowercase();
    let (default_port, rest) = if lower.starts_with("http://") {
        (80_u16, &trimmed[7..])
    } else if lower.starts_with("https://") {
        (443_u16, &trimmed[8..])
    } else {
        bail!(
            "invalid controller URL '{}': must start with http:// or https://",
            crate::sanitize::sanitize_url(trimmed)
        );
    };

    if rest.contains('?') || rest.contains('#') {
        bail!(
            "invalid controller URL '{}': query string and fragment are not allowed",
            crate::sanitize::sanitize_url(trimmed)
        );
    }

    let authority = rest.split('/').next().unwrap_or("");
    let host_port = match authority.rfind('@') {
        Some(idx) => &authority[idx + 1..],
        None => authority,
    };

    if host_port.is_empty() {
        bail!(
            "invalid controller URL '{}': missing host",
            crate::sanitize::sanitize_url(trimmed)
        );
    }

    let addr = normalize_host_port(host_port, default_port)?;
    let normalized_base_url = trimmed.trim_end_matches('/').to_owned();
    Ok((normalized_base_url, addr))
}

fn normalize_host_port(host_port: &str, default_port: u16) -> Result<String> {
    if let Some(after_bracket) = host_port.strip_prefix('[') {
        let Some(end_bracket) = after_bracket.find(']') else {
            bail!("invalid IPv6 controller address '{host_port}': missing closing ']'");
        };
        let host = &after_bracket[..end_bracket];
        if host.is_empty() {
            bail!("invalid IPv6 controller address '{host_port}': empty host");
        }
        let remainder = &after_bracket[end_bracket + 1..];
        if remainder.is_empty() {
            return Ok(format!("[{host}]:{default_port}"));
        }
        let Some(port_str) = remainder.strip_prefix(':') else {
            bail!("invalid IPv6 controller address '{host_port}'");
        };
        let port = parse_port(port_str, host_port)?;
        return Ok(format!("[{host}]:{port}"));
    }

    match host_port.rsplit_once(':') {
        Some((host, port_str)) => {
            if host.is_empty() || host.contains(':') {
                bail!("invalid controller address '{host_port}'");
            }
            let port = parse_port(port_str, host_port)?;
            Ok(format!("{host}:{port}"))
        }
        None => Ok(format!("{host_port}:{default_port}")),
    }
}

fn parse_port(raw: &str, context_addr: &str) -> Result<u16> {
    let port: u16 = raw
        .parse()
        .with_context(|| format!("invalid port in controller address '{context_addr}'"))?;
    if port == 0 {
        bail!("invalid port 0 in controller address '{context_addr}'");
    }
    Ok(port)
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
    let mode_raw = cli
        .backend_mode
        .map(|m| m.as_str())
        .or(env.backend_mode.as_deref())
        .or(file.backend_mode.as_deref())
        .unwrap_or(DEFAULT_BACKEND_MODE);
    let mode = BackendMode::parse(mode_raw)?;

    let controller_raw = cli
        .controller
        .as_deref()
        .or(env.controller.as_deref())
        .or(file.controller.as_deref())
        .unwrap_or(DEFAULT_CONTROLLER_URL);
    let (controller, controller_addr) = extract_controller_addr(controller_raw)?;

    let secret = normalize_optional_secret(
        cli.secret
            .as_deref()
            .or(env.secret.as_deref())
            .or(file.secret.as_deref()),
    );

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

    let inferred_deployment = if config_path
        .as_deref()
        .is_some_and(|p| p == Path::new(SYSTEM_APP_CONFIG_PATH))
    {
        DeploymentMode::System
    } else {
        DeploymentMode::User
    };
    let deployment = match env.deployment.as_deref().or(file.deployment.as_deref()) {
        Some(raw) => DeploymentMode::parse(raw)?,
        None => inferred_deployment,
    };

    let mut store_paths = match deployment {
        DeploymentMode::User => {
            StorePaths::user_from_env(env.xdg_config_home.clone(), env.home.clone())
        }
        DeploymentMode::System => StorePaths::system_default(),
    };

    let config_dir_override = env.config_dir.clone().or_else(|| file.config_dir.clone());
    let state_dir_override = env.state_dir.clone().or_else(|| file.state_dir.clone());
    let active_path_override = env
        .active_config_path
        .clone()
        .or_else(|| file.active_config_path.clone());

    if let Some(config_dir) = config_dir_override {
        store_paths.config_dir = config_dir.clone();
        if state_dir_override.is_none() && deployment == DeploymentMode::User {
            store_paths.state_dir = config_dir.clone();
        }
        if active_path_override.is_none() {
            store_paths.active_config_path = match deployment {
                DeploymentMode::User => config_dir.join("runtime").join("active.yaml"),
                DeploymentMode::System => config_dir.join("active.yaml"),
            };
        }
    }
    if let Some(state_dir) = state_dir_override {
        store_paths.state_dir = state_dir;
    }
    if let Some(active_path) = active_path_override {
        store_paths.active_config_path = active_path;
    }

    let socket = cli
        .socket
        .clone()
        .or_else(|| env.socket.clone())
        .or_else(|| file.socket.clone())
        .unwrap_or_else(|| {
            let system_sock_exists = Path::new(DEFAULT_SYSTEM_DAEMON_SOCKET).exists();
            default_daemon_socket_path(deployment, env, &store_paths, system_sock_exists)
        });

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

    let language = match env.language.as_deref().or(file.language.as_deref()) {
        Some(raw) => raw.parse::<UiLanguage>().map_err(|_| {
            anyhow::anyhow!("invalid UI language '{raw}': expected 'zh-CN' or 'en-US'")
        })?,
        None => UiLanguage::ZhCn,
    };

    let probe_exit_ip = file.probe_exit_ip.unwrap_or(DEFAULT_PROBE_EXIT_IP);
    let exit_ip_urls = file.exit_ip_urls.clone().filter(|urls| !urls.is_empty());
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
            mode,
            socket,
            controller,
            controller_addr,
            secret,
            concord_bin,
            request_timeout_ms,
            deployment,
            store_paths,
        },
        ui: UiSettings {
            delay_test_url,
            delay_test_timeout_ms,
            delay_test_concurrency,
            log_buffer_capacity,
            mouse_enabled,
            language,
            probe_exit_ip,
            exit_ip_urls,
            service_probes,
        },
        logging: LoggingSettings {
            file: log_file,
            level: log_level,
        },
    })
}

/// 推导路线 2 `cordd` 控制面默认 Unix Socket 路径：
/// - 系统级部署或宿主机已存在 `/run/cordtui/ctl.sock` → `/run/cordtui/ctl.sock`；
/// - 否则优先 `$XDG_RUNTIME_DIR/cordtui/ctl.sock`，回退 `store_paths.config_dir/ctl.sock`。
pub fn default_daemon_socket_path(
    deployment: DeploymentMode,
    env: &EnvVars,
    store_paths: &StorePaths,
    system_socket_exists: bool,
) -> PathBuf {
    if deployment == DeploymentMode::System || system_socket_exists {
        return PathBuf::from(DEFAULT_SYSTEM_DAEMON_SOCKET);
    }
    if let Some(runtime_dir) = env
        .xdg_runtime_dir
        .as_ref()
        .filter(|p| !p.as_os_str().is_empty())
    {
        return runtime_dir.join("cordtui").join("ctl.sock");
    }
    store_paths.config_dir.join("ctl.sock")
}

fn normalize_optional_secret(raw: Option<&str>) -> Option<String> {
    raw.filter(|s| !s.is_empty()).map(ToOwned::to_owned)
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

fn optional_string_array(
    table: &toml::Table,
    section: &str,
    key: &str,
) -> Result<Option<Vec<String>>> {
    let Some(raw) = table.get(key) else {
        return Ok(None);
    };
    let toml::Value::Array(items) = raw else {
        bail!("invalid [{section}].{key}: expected array of strings");
    };
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        let toml::Value::String(s) = item else {
            bail!("invalid [{section}].{key}: expected array of strings");
        };
        let trimmed = s.trim();
        if !trimmed.is_empty() {
            out.push(trimmed.to_owned());
        }
    }
    Ok(Some(out))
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
    fn extract_controller_addr_handles_schemes_paths_ipv6_and_userinfo() {
        assert_eq!(
            extract_controller_addr("http://127.0.0.1:9090").unwrap(),
            (
                "http://127.0.0.1:9090".to_owned(),
                "127.0.0.1:9090".to_owned()
            )
        );
        assert_eq!(
            extract_controller_addr("https://ctl.example.com:9443/api/v1/").unwrap(),
            (
                "https://ctl.example.com:9443/api/v1".to_owned(),
                "ctl.example.com:9443".to_owned()
            )
        );
        assert_eq!(
            extract_controller_addr("http://[::1]:9090/sub").unwrap(),
            ("http://[::1]:9090/sub".to_owned(), "[::1]:9090".to_owned())
        );
        assert_eq!(
            extract_controller_addr("http://user:pass@127.0.0.1:9091").unwrap(),
            (
                "http://user:pass@127.0.0.1:9091".to_owned(),
                "127.0.0.1:9091".to_owned()
            )
        );
        assert_eq!(
            extract_controller_addr("https://ctl.example.com").unwrap(),
            (
                "https://ctl.example.com".to_owned(),
                "ctl.example.com:443".to_owned()
            )
        );
        assert!(extract_controller_addr("ftp://127.0.0.1:9090").is_err());
        assert!(extract_controller_addr("127.0.0.1:9090").is_err());
    }

    #[test]
    fn merge_priority_is_cli_over_env_over_file_over_default() {
        let cli = Cli::try_parse_from([
            "cordtui",
            "--controller",
            "http://127.0.0.1:19090/ctl/",
            "--secret",
            "cli-secret",
            "--no-mouse",
        ])
        .unwrap();

        let env = EnvVars {
            controller: Some("http://127.0.0.1:18080".to_owned()),
            secret: Some("env-secret".to_owned()),
            concord_bin: Some(PathBuf::from("/env/bin/concord")),
            request_timeout_ms: Some("15000".to_owned()),
            delay_test_concurrency: Some("24".to_owned()),
            log_level: Some("debug".to_owned()),
            ..EnvVars::default()
        };

        let file = parse_app_toml(
            r#"
[backend]
mode = "rest"
controller = "http://127.0.0.1:17070"
secret = "file-secret"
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
        assert_eq!(merged.backend.controller, "http://127.0.0.1:19090/ctl");
        assert_eq!(merged.backend.controller_addr, "127.0.0.1:19090");
        assert_eq!(merged.backend.secret.as_deref(), Some("cli-secret"));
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
    fn daemon_mode_is_supported_and_socket_priority_merges_correctly() {
        let cli = Cli::try_parse_from([
            "cordtui",
            "--backend-mode",
            "daemon",
            "--socket",
            "/tmp/cli-ctl.sock",
        ])
        .unwrap();
        let env = EnvVars {
            backend_mode: Some("rest".to_owned()),
            socket: Some(PathBuf::from("/tmp/env-ctl.sock")),
            xdg_runtime_dir: Some(PathBuf::from("/run/user/1000")),
            ..EnvVars::default()
        };
        let file = parse_app_toml(
            r#"
[backend]
mode = "rest"
socket = "/tmp/file-ctl.sock"
"#,
        )
        .unwrap();

        // CLI > env > file
        let cfg = merge_config(&cli, &env, &file, None).unwrap();
        assert_eq!(cfg.backend.mode, BackendMode::Daemon);
        assert_eq!(cfg.backend.socket, PathBuf::from("/tmp/cli-ctl.sock"));
        cfg.ensure_supported_backend().unwrap();
        assert_eq!(
            cfg.to_daemon_backend_config().socket_path,
            PathBuf::from("/tmp/cli-ctl.sock")
        );

        // 默认 socket 推导：系统级与系统 socket 存在时优先 /run/cordtui/ctl.sock；用户级优先 XDG_RUNTIME_DIR，再回退 config_dir
        let paths = StorePaths::user_from_env(Some(PathBuf::from("/xdg/cfg")), None);
        assert_eq!(
            default_daemon_socket_path(DeploymentMode::System, &env, &paths, false),
            PathBuf::from(DEFAULT_SYSTEM_DAEMON_SOCKET)
        );
        assert_eq!(
            default_daemon_socket_path(DeploymentMode::User, &env, &paths, true),
            PathBuf::from(DEFAULT_SYSTEM_DAEMON_SOCKET)
        );
        assert_eq!(
            default_daemon_socket_path(DeploymentMode::User, &env, &paths, false),
            PathBuf::from("/run/user/1000/cordtui/ctl.sock")
        );
        assert_eq!(
            default_daemon_socket_path(DeploymentMode::User, &EnvVars::default(), &paths, false),
            PathBuf::from("/xdg/cfg/cordtui/ctl.sock")
        );
    }

    #[test]
    fn ui_language_and_probe_settings_parse_merge_and_passthrough() {
        let cli = Cli::try_parse_from(["cordtui"]).unwrap();

        // 默认值校验。
        let defaults =
            merge_config(&cli, &EnvVars::default(), &FileConfig::default(), None).unwrap();
        assert_eq!(defaults.ui.language, UiLanguage::ZhCn);
        assert!(defaults.ui.probe_exit_ip);
        assert_eq!(defaults.ui.exit_ip_urls, None);
        assert_eq!(defaults.ui.service_probes, default_service_probes());
        assert_eq!(
            defaults.to_rest_backend_config().exit_ip_urls,
            default_exit_ip_urls()
        );
        let default_tui = defaults.to_tui_config();
        assert_eq!(default_tui.language, UiLanguage::ZhCn);
        assert!(default_tui.probe_exit_ip);
        assert_eq!(default_tui.service_probes, default_service_probes());

        // 从 app.toml 解析自定义双语、出口 IP 源与服务探针，且环境变量 CORDTUI_LANGUAGE 优先覆盖文件配置。
        let file = parse_app_toml(
            r#"
[ui]
language = "zh-CN"
probe_exit_ip = false
exit_ip_urls = ["https://geo1.example.com/json", "https://geo2.example.com/json"]

[[ui.service_probes]]
name = "Example"
url = "https://example.com/generate_204"

[[ui.service_probes]]
name = "Docs"
url = "https://docs.example.com"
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
        assert_eq!(
            merged.to_rest_backend_config().exit_ip_urls,
            vec![
                "https://geo1.example.com/json".to_owned(),
                "https://geo2.example.com/json".to_owned(),
            ]
        );
        let tui_cfg = merged.to_tui_config();
        assert_eq!(tui_cfg.language, UiLanguage::EnUs);
        assert!(!tui_cfg.probe_exit_ip);
        assert_eq!(
            tui_cfg.service_probes,
            vec![
                ServiceProbeTarget {
                    name: "Example".to_owned(),
                    url: "https://example.com/generate_204".to_owned(),
                },
                ServiceProbeTarget {
                    name: "Docs".to_owned(),
                    url: "https://docs.example.com".to_owned(),
                },
            ]
        );

        // 序列化为 TOML 后再解析回来的往返一致性。
        let serialized = merged.to_toml_string();
        let reparsed = parse_app_toml(&serialized).unwrap();
        let roundtrip = merge_config(&cli, &EnvVars::default(), &reparsed, None).unwrap();
        assert_eq!(roundtrip.ui.language, UiLanguage::EnUs);
        assert!(!roundtrip.ui.probe_exit_ip);
        assert_eq!(roundtrip.ui.exit_ip_urls, merged.ui.exit_ip_urls);
        assert_eq!(roundtrip.ui.service_probes, merged.ui.service_probes);

        // 非法语言值必须报错。
        let bad_env = EnvVars {
            language: Some("jp-JP".to_owned()),
            ..EnvVars::default()
        };
        assert!(merge_config(&cli, &bad_env, &FileConfig::default(), None).is_err());
    }
}
