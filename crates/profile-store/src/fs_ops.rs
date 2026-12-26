use std::fs::{self, File, OpenOptions};
use std::io::{ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use sha2::{Digest, Sha256};

use crate::error::ProfileStoreError;

static TEMP_NONCE: AtomicU64 = AtomicU64::new(0);

/// 校验配置 ID 仅包含安全的文件名字符，防止路径穿越。
pub(crate) fn validate_profile_id(id: &str) -> Result<(), ProfileStoreError> {
    if id.is_empty() || id.len() > 64 {
        return Err(ProfileStoreError::InvalidInput {
            message: "profile id must be 1..=64 characters".into(),
        });
    }
    if !id
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return Err(ProfileStoreError::InvalidInput {
            message: format!(
                "profile id '{id}' contains disallowed characters (only [A-Za-z0-9_-] allowed)"
            ),
        });
    }
    Ok(())
}

/// 确认路径本身不是符号链接（即使为悬空符号链接也能通过 `symlink_metadata` 识别）。
pub(crate) fn reject_if_symlink(path: &Path) -> Result<(), ProfileStoreError> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_symlink() => Err(ProfileStoreError::SymlinkRejected {
            path: path.to_path_buf(),
        }),
        Ok(_) => Ok(()),
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(()),
        Err(err) => Err(ProfileStoreError::from_io(path, err)),
    }
}

/// 确认目录（含给定锚点目录及子目录层级）不存在符号链接，并在缺失时自动创建。
pub(crate) fn ensure_dir_no_symlink(
    anchor_root: &Path,
    dir: &Path,
) -> Result<(), ProfileStoreError> {
    reject_if_symlink(anchor_root)?;

    if let Ok(rel) = dir.strip_prefix(anchor_root) {
        let mut cursor = anchor_root.to_path_buf();
        ensure_single_dir(&cursor)?;
        for component in rel.components() {
            cursor.push(component);
            ensure_single_dir(&cursor)?;
        }
        return Ok(());
    }

    // 若目标目录与锚点目录不在同一子树下，从两者的最长公共前缀逐级校验至目标目录，
    // 既能拦截兄弟目录中的中间符号链接，又不会误伤宿主机系统的根级符号链接（如 /var）。
    let common = common_prefix(anchor_root, dir);
    if let Ok(rel) = dir.strip_prefix(&common) {
        if !common.as_os_str().is_empty() {
            let mut cursor = common;
            for component in rel.components() {
                cursor.push(component);
                ensure_single_dir(&cursor)?;
            }
            return Ok(());
        }
    }

    ensure_single_dir(dir)
}

fn common_prefix(a: &Path, b: &Path) -> PathBuf {
    let mut prefix = PathBuf::new();
    for (ca, cb) in a.components().zip(b.components()) {
        if ca == cb {
            prefix.push(ca.as_os_str());
        } else {
            break;
        }
    }
    prefix
}

fn ensure_single_dir(dir: &Path) -> Result<(), ProfileStoreError> {
    match fs::symlink_metadata(dir) {
        Ok(meta) => {
            if meta.file_type().is_symlink() {
                return Err(ProfileStoreError::SymlinkRejected {
                    path: dir.to_path_buf(),
                });
            }
            if !meta.is_dir() {
                return Err(ProfileStoreError::InvalidInput {
                    message: format!("expected directory at '{}'", dir.display()),
                });
            }
            Ok(())
        }
        Err(err) if err.kind() == ErrorKind::NotFound => {
            fs::create_dir_all(dir).map_err(|io_err| ProfileStoreError::from_io(dir, io_err))?;
            reject_if_symlink(dir)
        }
        Err(err) => Err(ProfileStoreError::from_io(dir, err)),
    }
}

/// 检查目标文件（及其所在目录）拒绝符号链接，并禁止覆盖目录。
pub(crate) fn ensure_regular_target_no_symlink(
    anchor_root: &Path,
    target: &Path,
) -> Result<PathBuf, ProfileStoreError> {
    let parent = target
        .parent()
        .ok_or_else(|| ProfileStoreError::InvalidInput {
            message: format!("target path '{}' has no parent directory", target.display()),
        })?;
    ensure_dir_no_symlink(anchor_root, parent)?;

    match fs::symlink_metadata(target) {
        Ok(meta) => {
            if meta.file_type().is_symlink() {
                return Err(ProfileStoreError::SymlinkRejected {
                    path: target.to_path_buf(),
                });
            }
            if meta.is_dir() {
                return Err(ProfileStoreError::InvalidInput {
                    message: format!("target path '{}' is a directory", target.display()),
                });
            }
        }
        Err(err) if err.kind() == ErrorKind::NotFound => {}
        Err(err) => return Err(ProfileStoreError::from_io(target, err)),
    }

    Ok(parent.to_path_buf())
}

/// 拒绝符号链接地读取托管目录内的文本文件；文件不存在时返回 `Ok(None)`。
pub(crate) fn read_optional_string_no_symlink(
    anchor_root: &Path,
    path: &Path,
) -> Result<Option<String>, ProfileStoreError> {
    reject_if_symlink(anchor_root)?;
    if let Some(parent) = path.parent() {
        check_existing_ancestors_under_anchor(anchor_root, parent)?;
    }
    match fs::symlink_metadata(path) {
        Ok(meta) => {
            if meta.file_type().is_symlink() {
                return Err(ProfileStoreError::SymlinkRejected {
                    path: path.to_path_buf(),
                });
            }
            if !meta.is_file() {
                return Err(ProfileStoreError::InvalidInput {
                    message: format!("expected regular file at '{}'", path.display()),
                });
            }
        }
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(ProfileStoreError::from_io(path, err)),
    }

    let content = fs::read_to_string(path).map_err(|err| ProfileStoreError::from_io(path, err))?;
    Ok(Some(content))
}

fn check_existing_ancestors_under_anchor(
    anchor_root: &Path,
    dir: &Path,
) -> Result<(), ProfileStoreError> {
    if let Ok(rel) = dir.strip_prefix(anchor_root) {
        let mut cursor = anchor_root.to_path_buf();
        reject_if_symlink(&cursor)?;
        for component in rel.components() {
            cursor.push(component);
            reject_if_symlink(&cursor)?;
        }
    } else {
        reject_if_symlink(dir)?;
    }
    Ok(())
}

/// 拒绝符号链接地删除托管文件；若文件本就不存在则视为幂等成功。
pub(crate) fn remove_file_no_symlink(
    anchor_root: &Path,
    path: &Path,
) -> Result<(), ProfileStoreError> {
    reject_if_symlink(anchor_root)?;
    if let Some(parent) = path.parent() {
        check_existing_ancestors_under_anchor(anchor_root, parent)?;
    }
    match fs::symlink_metadata(path) {
        Ok(meta) => {
            if meta.file_type().is_symlink() {
                return Err(ProfileStoreError::SymlinkRejected {
                    path: path.to_path_buf(),
                });
            }
            fs::remove_file(path).map_err(|err| ProfileStoreError::from_io(path, err))?;
            sync_parent(path)
        }
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(()),
        Err(err) => Err(ProfileStoreError::from_io(path, err)),
    }
}

// 文件内容和目录项分别同步，避免掉电后已确认的 rename 或删除回退。
fn sync_parent(path: &Path) -> Result<(), ProfileStoreError> {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    File::open(parent)
        .and_then(|f| f.sync_all())
        .map_err(|e| ProfileStoreError::from_io(parent, e))
}

/// RAII 临时文件守护：未显式 `disarm()` 时在离开作用域自动清理，避免校验失败或异常遗留垃圾文件。
pub(crate) struct TempFileGuard {
    path: PathBuf,
    armed: bool,
}

impl TempFileGuard {
    pub(crate) fn create_in(
        dir: &Path,
        prefix: &str,
        bytes: &[u8],
    ) -> Result<Self, ProfileStoreError> {
        Self::create_with_mode(dir, prefix, bytes, desired_file_mode(dir))
    }

    /// 仅供当前 UID 子进程（如 `concord -t`）读取的私有临时文件，固定使用 `0o600`，杜绝同组用户读取密钥。
    pub(crate) fn create_private_in(
        dir: &Path,
        prefix: &str,
        bytes: &[u8],
    ) -> Result<Self, ProfileStoreError> {
        Self::create_with_mode(dir, prefix, bytes, 0o600)
    }

    fn create_with_mode(
        dir: &Path,
        prefix: &str,
        bytes: &[u8],
        file_mode: u32,
    ) -> Result<Self, ProfileStoreError> {
        let pid = std::process::id();

        // 结合 PID 与单调原子计数器，并在极小概率碰撞时重试，同时使用 create_new 杜绝符号链接预置攻击。
        for _ in 0..16 {
            let nonce = TEMP_NONCE.fetch_add(1, Ordering::Relaxed);
            let tmp_path = dir.join(format!(".{prefix}.{pid}.{nonce}.tmp"));
            match open_new_temp_file(&tmp_path, file_mode) {
                Ok(mut file) => {
                    let guard = Self {
                        path: tmp_path,
                        armed: true,
                    };
                    enforce_file_mode(&file, file_mode)
                        .and_then(|()| file.write_all(bytes))
                        .and_then(|()| file.sync_all())
                        .map_err(|err| ProfileStoreError::from_io(&guard.path, err))?;
                    return Ok(guard);
                }
                Err(err) if err.kind() == ErrorKind::AlreadyExists => continue,
                Err(err) => return Err(ProfileStoreError::from_io(&tmp_path, err)),
            }
        }

        Err(ProfileStoreError::Io {
            path: Some(dir.to_path_buf()),
            source: std::io::Error::new(
                ErrorKind::AlreadyExists,
                "exhausted attempts to allocate unique temp file",
            ),
        })
    }

    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    pub(crate) fn persist_to(mut self, target: &Path) -> Result<(), ProfileStoreError> {
        // rename 前再次核实目标未在校验窗口期被替换为符号链接。
        reject_if_symlink(target)?;
        fs::rename(&self.path, target).map_err(|err| ProfileStoreError::from_io(target, err))?;
        self.armed = false;
        sync_parent(target)
    }
}

impl Drop for TempFileGuard {
    fn drop(&mut self) {
        if self.armed {
            let _ = fs::remove_file(&self.path);
        }
    }
}

/// 同目录临时文件写入并原子 `rename` 替换目标文件（全程拒绝符号链接）。
pub(crate) fn atomic_write_no_symlink(
    anchor_root: &Path,
    target: &Path,
    bytes: &[u8],
) -> Result<(), ProfileStoreError> {
    let parent = ensure_regular_target_no_symlink(anchor_root, target)?;
    let prefix = target
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("cordtui");
    let guard = TempFileGuard::create_in(&parent, prefix, bytes)?;
    guard.persist_to(target)
}

/// 同目录临时文件按指定权限原子写入目标文件（全程拒绝符号链接；若目标位于 world-accessible 目录，
/// 仍强制收紧到 `0o600` 防止敏感备份或设置泄露）。
pub(crate) fn atomic_write_with_mode_no_symlink(
    anchor_root: &Path,
    target: &Path,
    bytes: &[u8],
    requested_mode: u32,
) -> Result<(), ProfileStoreError> {
    let parent = ensure_regular_target_no_symlink(anchor_root, target)?;
    let mode = clamp_mode_for_dir(&parent, requested_mode);
    let prefix = target
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("cordtui");
    let guard = TempFileGuard::create_with_mode(&parent, prefix, bytes, mode)?;
    guard.persist_to(target)
}

#[cfg(unix)]
fn clamp_mode_for_dir(dir: &Path, requested_mode: u32) -> u32 {
    use std::os::unix::fs::PermissionsExt;
    match fs::metadata(dir) {
        Ok(meta) => {
            let dir_mode = meta.permissions().mode();
            // 仅在非 world-accessible 目录（other 无权限）中保留组读写位，避免泄露配置凭据。
            if dir_mode & 0o007 == 0 {
                requested_mode & 0o660
            } else {
                requested_mode & 0o600
            }
        }
        Err(_) => requested_mode & 0o600,
    }
}

#[cfg(not(unix))]
fn clamp_mode_for_dir(_dir: &Path, requested_mode: u32) -> u32 {
    requested_mode & 0o600
}

/// 计算字节切片的 SHA-256 小写十六进制摘要（64 位十六进制字符）。
pub fn compute_sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    hex::encode(digest)
}

/// 拒绝符号链接地分块读取文件并计算其 SHA-256 小写十六进制摘要，
/// 供 `cordd` 调用 Concord `config.apply` 的 `whole { path, sha256 }` 使用。
pub fn compute_file_sha256(path: &Path) -> Result<String, ProfileStoreError> {
    let meta = fs::symlink_metadata(path).map_err(|err| ProfileStoreError::from_io(path, err))?;
    if meta.file_type().is_symlink() {
        return Err(ProfileStoreError::SymlinkRejected {
            path: path.to_path_buf(),
        });
    }
    if !meta.is_file() {
        return Err(ProfileStoreError::InvalidInput {
            message: format!("expected regular file at '{}'", path.display()),
        });
    }
    let mut file = File::open(path).map_err(|err| ProfileStoreError::from_io(path, err))?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 16 * 1024];
    loop {
        let n = file
            .read(&mut buf)
            .map_err(|err| ProfileStoreError::from_io(path, err))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex::encode(hasher.finalize()))
}

/// 异步计算常规文件的 SHA-256 小写十六进制摘要（在 `spawn_blocking` 池中执行，零阻塞异步运行时）。
pub async fn compute_file_sha256_async(path: &Path) -> Result<String, ProfileStoreError> {
    let target = path.to_path_buf();
    tokio::task::spawn_blocking(move || compute_file_sha256(&target))
        .await
        .map_err(|err| ProfileStoreError::InvalidYaml {
            message: format!("sha256 task panicked: {err}"),
        })?
}

#[cfg(unix)]
fn desired_file_mode(dir: &Path) -> u32 {
    use std::os::unix::fs::PermissionsExt;
    // 仅在受控组共享目录（属组可写且对其他用户无任何权限，如系统级 2770）下使用 0660，
    // 排除 /tmp 等 world-writable/world-accessible 目录（如 1777/0777），其余一律收紧为 0600 保护密钥。
    match fs::metadata(dir) {
        Ok(meta) => {
            let mode = meta.permissions().mode();
            if mode & 0o020 != 0 && mode & 0o007 == 0 {
                0o660
            } else {
                0o600
            }
        }
        Err(_) => 0o600,
    }
}

#[cfg(not(unix))]
fn desired_file_mode(_dir: &Path) -> u32 {
    0o600
}

#[cfg(unix)]
fn enforce_file_mode(file: &File, mode: u32) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    // open 时已传入上限 mode 防止竞态暴露；此处再显式设权避免进程 umask 0022 削弱受控 2770 目录的组写位。
    file.set_permissions(fs::Permissions::from_mode(mode))
}

#[cfg(not(unix))]
fn enforce_file_mode(_file: &File, _mode: u32) -> std::io::Result<()> {
    Ok(())
}

#[cfg(unix)]
fn open_new_temp_file(path: &Path, mode: u32) -> std::io::Result<File> {
    use std::os::unix::fs::OpenOptionsExt;
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(mode)
        .open(path)
}

#[cfg(not(unix))]
fn open_new_temp_file(path: &Path, _mode: u32) -> std::io::Result<File> {
    OpenOptions::new().write(true).create_new(true).open(path)
}

#[cfg(all(test, unix))]
mod tests {
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};

    use super::{TempFileGuard, atomic_write_no_symlink};

    static PERM_TEST_SEQ: AtomicU64 = AtomicU64::new(0);

    struct ScopedDir(PathBuf);

    impl ScopedDir {
        fn new(label: &str) -> Self {
            let seq = PERM_TEST_SEQ.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "cordtui-fs-perm-{label}-{}-{seq}",
                std::process::id()
            ));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).expect("create scoped test dir");
            Self(path)
        }
    }

    impl Drop for ScopedDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn temp_files_in_world_writable_dirs_stay_0600_while_2770_persists_0660() {
        let root = ScopedDir::new("modes");

        // 1. 模拟 /tmp（0o1777）和 0o777 目录：create_private_in 与 create_in 均必须严格为 0o600。
        for (name, dir_mode) in [("sticky-tmp", 0o1777), ("world-rw", 0o777)] {
            let dir = root.0.join(name);
            fs::create_dir_all(&dir).expect("mkdir");
            fs::set_permissions(&dir, fs::Permissions::from_mode(dir_mode)).expect("chmod dir");

            let priv_guard =
                TempFileGuard::create_private_in(&dir, "validate", b"secret: token").expect("priv");
            let priv_mode = fs::metadata(priv_guard.path())
                .expect("meta priv")
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(priv_mode, 0o600, "private temp file in {name} must be 0600");

            let std_guard =
                TempFileGuard::create_in(&dir, "active", b"secret: token").expect("std");
            let std_mode = fs::metadata(std_guard.path())
                .expect("meta std")
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(
                std_mode, 0o600,
                "world-writable dir {name} must not grant group write"
            );
        }

        // 2. 模拟系统级受控目录（0o2770）：持久化落盘应为 0o660，但仅供校验的 private 临时文件仍为 0o600。
        let sys_dir = root.0.join("sys-2770");
        fs::create_dir_all(&sys_dir).expect("mkdir sys");
        fs::set_permissions(&sys_dir, fs::Permissions::from_mode(0o2770)).expect("chmod 2770");

        let persisted = sys_dir.join("active.yaml");
        atomic_write_no_symlink(&sys_dir, &persisted, b"secret: token").expect("atomic write");
        let persisted_mode = fs::metadata(&persisted)
            .expect("meta persisted")
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(persisted_mode, 0o660);

        let validate_guard =
            TempFileGuard::create_private_in(&sys_dir, "validate", b"secret: token")
                .expect("private validate");
        let validate_mode = fs::metadata(validate_guard.path())
            .expect("meta validate")
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(validate_mode, 0o600);
    }
}
