//! 保留启动时的文件身份。原子替换后仍按运行中的映像报告版本。
use cordtui_domain::release::InstalledBinary;
use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, PartialEq, Eq)]
struct Identity(u64, u64, i64, i64);

fn identity(path: &Path) -> Option<Identity> {
    let m = fs::metadata(path).ok()?;
    Some(Identity(m.dev(), m.ino(), m.mtime(), m.mtime_nsec()))
}

pub(crate) fn daemon_replaced() -> bool {
    fs::read_link("/proc/self/exe")
        .is_ok_and(|p| p.as_os_str().as_encoded_bytes().ends_with(b" (deleted)"))
}

pub(crate) struct CoreImage {
    entry: PathBuf,
    file: PathBuf,
    original: (Option<Identity>, Option<Identity>),
    pub digest: Option<String>,
    pub tag: Option<String>,
}

impl CoreImage {
    pub fn capture(entry: &Path) -> Self {
        let entry = if entry.components().count() == 1 {
            std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())
                .map(|dir| dir.join(entry))
                .find(|p| p.is_file())
                .unwrap_or_else(|| entry.into())
        } else {
            entry.into()
        };
        let mut file = entry.clone();
        // 安装器在老 glibc 上可能使用 Alpine 加载器脚本；只识别受管入口。
        if entry == Path::new("/usr/local/bin/concord")
            && !entry.is_symlink()
            && fs::metadata(&entry).is_ok_and(|m| m.len() < 4096)
            && fs::read_to_string(&entry).is_ok_and(|s| {
                s.contains("--library-path") && s.contains("/opt/concord/bin/concord")
            })
        {
            file = "/opt/concord/bin/concord".into();
        }
        let original = (identity(&entry), identity(&file));
        Self {
            entry,
            file,
            original,
            digest: None,
            tag: None,
        }
    }

    pub fn replaced(&self) -> bool {
        self.original != (identity(&self.entry), identity(&self.file))
    }

    pub fn identify(mut self) -> Self {
        let Some(path) = fs::canonicalize(&self.file).ok().filter(|p| p.is_file()) else {
            return self;
        };
        let Ok(mut f) = File::open(&path) else {
            return self;
        };
        let mut hash = Sha256::new();
        if std::io::copy(&mut f, &mut hash).is_err() || self.replaced() {
            return self;
        }
        let digest = format!("{:x}", hash.finalize());
        let receipt = path.with_extension("release.json");
        if fs::metadata(&receipt).is_ok_and(|m| m.is_file() && m.len() <= 4096) {
            self.tag = fs::read(receipt)
                .ok()
                .and_then(|bytes| serde_json::from_slice::<InstalledBinary>(&bytes).ok())
                .filter(|r| r.matches(std::env::consts::ARCH, &digest))
                .map(|r| r.tag);
        }
        self.digest = Some(digest);
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn changed_image_never_inherits_an_old_receipt() {
        let dir = std::env::temp_dir().join(format!("cordd-image-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let path = dir.join("concord");
        fs::write(&path, b"first").unwrap();
        let receipt = InstalledBinary {
            tag: "v0.1.1+3".into(),
            arch: std::env::consts::ARCH.into(),
            sha256: format!("{:x}", Sha256::digest(b"first")),
        };
        fs::write(
            path.with_extension("release.json"),
            serde_json::to_vec(&receipt).unwrap(),
        )
        .unwrap();
        let running = CoreImage::capture(&path).identify();
        assert_eq!(running.tag.as_deref(), Some("v0.1.1+3"));
        assert!(!running.replaced());
        fs::write(dir.join("next"), b"second").unwrap();
        fs::rename(dir.join("next"), &path).unwrap();
        assert!(running.replaced());
        let next = CoreImage::capture(&path).identify();
        assert_ne!(running.digest, next.digest);
        assert_eq!(next.tag, None);
        fs::remove_dir_all(dir).unwrap();
    }
}
