//! TUI 文件日志初始化：
//! 严禁向 stdout/stderr 输出任何日志（避免破坏全屏终端界面）；
//! 当默认日志目录不可写时安全降级为静默 sink，不阻断 TUI 启动。

use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::Path;
use std::sync::{Arc, Mutex};

use tracing_subscriber::EnvFilter;
use tracing_subscriber::fmt::MakeWriter;

/// 日志初始化目标结果，供调用方或测试断言是否发生静默降级。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogDestination {
    File,
    SilentFallback,
}

/// 线程安全的日志写入器：支持真实文件与静默降级 sink 两种后端。
#[derive(Clone)]
pub struct FileOrSilentWriter {
    file: Option<Arc<Mutex<File>>>,
}

impl FileOrSilentWriter {
    pub fn open_or_silent(path: &Path) -> (Self, LogDestination) {
        match open_log_file(path) {
            Ok(file) => (
                Self {
                    file: Some(Arc::new(Mutex::new(file))),
                },
                LogDestination::File,
            ),
            Err(_) => (Self { file: None }, LogDestination::SilentFallback),
        }
    }
}

pub struct GuardedWriter {
    file: Option<Arc<Mutex<File>>>,
}

impl Write for GuardedWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let Some(file) = &self.file else {
            return Ok(buf.len());
        };
        match file.lock() {
            Ok(mut guard) => guard.write(buf),
            // 发生锁中毒时静默吞掉写入错误，避免在 TUI 会话中触发二次 panic。
            Err(_) => Ok(buf.len()),
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        let Some(file) = &self.file else {
            return Ok(());
        };
        match file.lock() {
            Ok(mut guard) => guard.flush(),
            Err(_) => Ok(()),
        }
    }
}

impl<'a> MakeWriter<'a> for FileOrSilentWriter {
    type Writer = GuardedWriter;

    fn make_writer(&'a self) -> Self::Writer {
        GuardedWriter {
            file: self.file.clone(),
        }
    }
}

/// 为交互式 TUI 初始化文件日志。
/// - 始终禁用 ANSI 转义序列；
/// - 无法创建目录或打开文件时静默降级到丢弃型 sink，绝不回退到 stdout/stderr。
pub fn init_tui_file_logging(log_path: &Path, level: &str) -> LogDestination {
    let (writer, destination) = FileOrSilentWriter::open_or_silent(log_path);
    let filter = EnvFilter::try_new(level).unwrap_or_else(|_| EnvFilter::new("info"));

    let _ = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_ansi(false)
        .with_writer(writer)
        .try_init();

    destination
}

fn open_log_file(path: &Path) -> io::Result<File> {
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(parent)?;
    }

    if let Ok(meta) = fs::symlink_metadata(path) {
        if meta.file_type().is_symlink() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "refusing to write logs to a symlink",
            ));
        }
    }

    let mut opts = OpenOptions::new();
    opts.create(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    opts.open(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opens_and_appends_to_log_file_with_parent_dir_creation() {
        let base =
            std::env::temp_dir().join(format!("cordtui-app-log-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let log_path = base.join("nested").join("cordtui.log");

        let (writer, dest) = FileOrSilentWriter::open_or_silent(&log_path);
        assert_eq!(dest, LogDestination::File);

        let mut handle = writer.make_writer();
        writeln!(handle, "line one").unwrap();
        handle.flush().unwrap();

        let (writer2, dest2) = FileOrSilentWriter::open_or_silent(&log_path);
        assert_eq!(dest2, LogDestination::File);
        let mut handle2 = writer2.make_writer();
        writeln!(handle2, "line two").unwrap();
        handle2.flush().unwrap();

        let content = fs::read_to_string(&log_path).unwrap();
        assert!(content.contains("line one"));
        assert!(content.contains("line two"));

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn falls_back_silently_when_parent_is_not_a_directory() {
        let base =
            std::env::temp_dir().join(format!("cordtui-app-log-fallback-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(&base).unwrap();

        // 在文件路径下尝试再建子路径必然失败，验证静默降级逻辑。
        let blocker = base.join("file-blocker");
        fs::write(&blocker, b"x").unwrap();
        let invalid_log_path = blocker.join("cordtui.log");

        let (writer, dest) = FileOrSilentWriter::open_or_silent(&invalid_log_path);
        assert_eq!(dest, LogDestination::SilentFallback);

        let mut handle = writer.make_writer();
        assert!(writeln!(handle, "discarded").is_ok());

        let _ = fs::remove_dir_all(&base);
    }
}
