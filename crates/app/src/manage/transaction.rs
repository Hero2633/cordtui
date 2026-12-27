//! 同文件系统交换。旧文件保留在交换位置，直到所有程序和服务通过复验。
use super::{TEMP_SEQ, copy_file_synced, copy_runtime_tree, service::Health};
use anyhow::{Context, Result, bail, ensure};
use rustix::fs::{CWD, FlockOperation, RenameFlags, flock, renameat_with};
use serde::{Deserialize, Serialize};
use std::fs::{self, File};
use std::io;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;

const JOURNAL: &str = ".cordtui-upgrade.json";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Identity(u64, u64);

fn identity(path: &Path) -> io::Result<Option<Identity>> {
    match fs::symlink_metadata(path) {
        Ok(m) => Ok(Some(Identity(m.dev(), m.ino()))),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

fn sync_tree(path: &Path) -> Result<()> {
    let meta = fs::symlink_metadata(path)?;
    if meta.is_dir() {
        for child in fs::read_dir(path)? {
            sync_tree(&child?.path())?;
        }
    }
    if !meta.is_symlink() {
        File::open(path)?.sync_all()?;
    }
    Ok(())
}

fn parent(path: &Path) -> Result<&Path> {
    path.parent().context("upgrade destination has no parent")
}

#[derive(Serialize, Deserialize)]
struct Change {
    dest: PathBuf,
    staged: PathBuf,
    before: Option<Identity>,
    after: Identity,
}

impl Change {
    fn sync(&self) -> Result<()> {
        File::open(parent(&self.staged)?)?.sync_all()?;
        File::open(parent(&self.dest)?)?.sync_all()?;
        Ok(())
    }

    /// 即使在交换完成、下一次日志写入之前断电，也能按两个 inode 判断方向。
    fn switch(&self, rollback: bool) -> Result<()> {
        let disk = identity(&self.dest)?;
        let backup = identity(&self.staged)?;
        let initial = disk == self.before && backup == Some(self.after);
        let swapped = disk == Some(self.after) && backup == self.before;
        ensure!(
            initial || swapped,
            "upgrade file changed outside the transaction"
        );
        if initial == rollback {
            return self.sync();
        }
        if self.before.is_some() {
            renameat_with(CWD, &self.staged, CWD, &self.dest, RenameFlags::EXCHANGE)
                .context("cannot atomically exchange upgrade files")?;
        } else {
            let (from, to) = if rollback {
                (&self.dest, &self.staged)
            } else {
                (&self.staged, &self.dest)
            };
            renameat_with(CWD, from, CWD, to, RenameFlags::NOREPLACE)?;
        }
        self.sync()
    }
}

#[derive(Serialize, Deserialize, Default, PartialEq, Eq, Clone, Copy)]
enum Phase {
    #[default]
    Installing,
    Restarting,
    Committed,
    Restored,
}

#[derive(Serialize, Deserialize, Default)]
struct Journal {
    phase: Phase,
    changes: Vec<Change>,
    service: Option<Health>,
}

impl Journal {
    fn save(&self, path: &Path) -> Result<()> {
        crate::config::save_private_file(path, &serde_json::to_string(self)?)
            .context("cannot persist upgrade journal")
    }

    fn finish(&self, path: &Path) -> Result<()> {
        for item in &self.changes {
            let dir = parent(&item.staged)?;
            if dir.try_exists()? {
                let expected = if self.phase == Phase::Committed {
                    item.before
                } else {
                    Some(item.after)
                };
                let backup = identity(&item.staged)?;
                ensure!(
                    backup.is_none() || backup == expected,
                    "unexpected backup identity, preserving backup directory"
                );
                fs::remove_dir_all(dir)?;
                File::open(parent(dir)?)?.sync_all()?;
            }
        }
        fs::remove_file(path)?;
        File::open(parent(path)?)?.sync_all()?;
        Ok(())
    }

    fn rollback(&mut self, path: &Path, restore: impl FnOnce(&Health) -> Result<()>) -> Result<()> {
        if !matches!(self.phase, Phase::Committed | Phase::Restored) {
            let mut failed = false;
            for item in self.changes.iter().rev() {
                if item.switch(true).is_err() {
                    failed = true;
                }
            }
            ensure!(
                !failed,
                "cannot restore all originals, check file identities and free space"
            );
            if self.phase == Phase::Restarting {
                restore(
                    self.service
                        .as_ref()
                        .context("missing original service state")?,
                )?;
            }
            self.phase = Phase::Restored;
            self.save(path)?;
        }
        self.finish(path)
    }

    fn validate(&self) -> Result<()> {
        for item in &self.changes {
            let dir = parent(&item.staged)?;
            ensure!(
                item.dest.is_absolute()
                    && parent(dir)? == parent(&item.dest)?
                    && item.staged.file_name().is_some_and(|n| n == "next")
                    && dir
                        .file_name()
                        .is_some_and(|n| n.to_string_lossy().starts_with(".cordtui-stage-"))
                    && !dir.is_symlink(),
                "invalid backup location in upgrade journal"
            );
        }
        Ok(())
    }
}

pub(super) struct Batch {
    path: PathBuf,
    journal: Journal,
    locks: Vec<File>,
    scratch: Vec<PathBuf>,
    journaled: bool,
}

impl Drop for Batch {
    fn drop(&mut self) {
        // 日志持久化后只有 finish 才能释放备份，包括回退过程中再次中断的情况。
        if !self.journaled && !self.path.exists() {
            for path in &self.scratch {
                let _ = fs::remove_dir_all(path);
            }
        }
    }
}

impl Batch {
    pub fn open(dir: &Path, restore: impl FnOnce(&Health) -> Result<()>) -> Result<Self> {
        let mut batch = Self {
            path: dir.join(JOURNAL),
            journal: Journal::default(),
            locks: vec![],
            scratch: vec![],
            journaled: false,
        };
        batch.lock(dir)?;
        if identity(&batch.path)?.is_some() {
            let meta = fs::symlink_metadata(&batch.path)?;
            ensure!(
                meta.is_file()
                    && meta.mode() & 0o077 == 0
                    && meta.uid() == super::detect_euid()
                    && meta.len() <= 65536,
                "unsafe upgrade journal, preserve backups and check ownership"
            );
            let mut old: Journal = serde_json::from_slice(&fs::read(&batch.path)?).context(
                "unreadable upgrade journal, preserve backups and inspect .cordtui-upgrade.json",
            )?;
            old.validate()?;
            for item in &old.changes {
                batch.lock(parent(&item.dest)?)?;
            }
            old.rollback(&batch.path, restore)
                .map_err(|e| batch.recovery_error(&e))?;
            bail!("previous interrupted transaction recovered, inspect service and repeat upgrade");
        }
        Ok(batch)
    }

    fn recovery_error(&self, reason: &anyhow::Error) -> anyhow::Error {
        anyhow::anyhow!(
            "recovery incomplete: {reason}. Keep .cordtui-stage-* and {}. Fix storage/service and rerun the same upgrade command to recover",
            self.path.display()
        )
    }

    pub fn lock(&mut self, dir: &Path) -> Result<()> {
        let file = File::open(dir).context("cannot open installation directory")?;
        let meta = file.metadata()?;
        ensure!(meta.is_dir(), "expected installation directory");
        if self.locks.iter().any(|f| {
            f.metadata()
                .is_ok_and(|m| m.dev() == meta.dev() && m.ino() == meta.ino())
        }) {
            return Ok(());
        }
        flock(&file, FlockOperation::NonBlockingLockExclusive)
            .context("another upgrade holds the installation lock")?;
        self.locks.push(file);
        Ok(())
    }

    pub fn is_empty(&self) -> bool {
        self.journal.changes.is_empty()
    }

    pub fn stage(&mut self, dest: &Path, source: &Path) -> Result<()> {
        let dir = parent(dest)?;
        ensure!(
            dest.is_absolute() && !self.journal.changes.iter().any(|c| c.dest == dest),
            "invalid or duplicate upgrade destination"
        );
        self.lock(dir)?;
        let original = identity(dest)?;
        let meta = fs::symlink_metadata(source)?;
        if original.is_some() {
            let old = fs::symlink_metadata(dest)?;
            ensure!(
                old.is_dir() == meta.is_dir()
                    && (old.is_dir() || old.is_file() || old.is_symlink()),
                "unexpected installation file type"
            );
        }
        let vfs = rustix::fs::statvfs(dir)?;
        ensure!(
            vfs.f_bavail.saturating_mul(vfs.f_frsize)
                >= tree_size(source)?.saturating_add(1024 * 1024),
            "insufficient free disk space to stage upgrade"
        );
        let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let area = dir.join(format!(".cordtui-stage-{}-{seq}", std::process::id()));
        fs::DirBuilder::new().mode(0o700).create(&area).context(
            "cannot stage upgrade, check permissions and use sudo for a system installation",
        )?;
        self.scratch.push(area.clone());
        let staged = area.join("next");
        if meta.is_dir() {
            copy_runtime_tree(source, &staged)?;
        } else if meta.is_symlink() {
            std::os::unix::fs::symlink(fs::read_link(source)?, &staged)?;
        } else {
            ensure!(meta.is_file(), "expected regular upgrade file");
            copy_file_synced(source, &staged)?;
            fs::set_permissions(&staged, fs::Permissions::from_mode(meta.mode() & 0o777))?;
        }
        sync_tree(&staged)?;
        let change = Change {
            dest: dest.to_owned(),
            before: original,
            after: identity(&staged)?.context("missing staged file")?,
            staged,
        };
        change.sync()?;
        self.journal.changes.push(change);
        Ok(())
    }

    pub fn commit(
        &mut self,
        service: Option<Health>,
        mut restart: impl FnMut(&Health, bool) -> Result<()>,
    ) -> Result<()> {
        self.journal.service = service;
        self.journal.save(&self.path)?;
        self.journaled = true;
        let apply = (|| -> Result<()> {
            for change in &self.journal.changes {
                change.switch(false)?;
            }
            if let Some(before) = &self.journal.service {
                self.journal.phase = Phase::Restarting;
                self.journal.save(&self.path)?;
                restart(before, false)?;
            }
            self.journal.phase = Phase::Committed;
            if let Err(e) = self.journal.save(&self.path) {
                self.journal.phase = if self.journal.service.is_some() {
                    Phase::Restarting
                } else {
                    Phase::Installing
                };
                return Err(e);
            }
            Ok(())
        })();
        if let Err(e) = apply {
            if let Err(failure) = self.journal.rollback(&self.path, |s| restart(s, true)) {
                bail!("upgrade failed: {e}. {}", self.recovery_error(&failure));
            }
            bail!("upgrade failed: {e}. All changes rolled back");
        }
        self.journal
            .finish(&self.path)
            .context("upgrade committed, rerun to finish backup cleanup")
    }
}

fn tree_size(path: &Path) -> io::Result<u64> {
    let meta = fs::symlink_metadata(path)?;
    let mut size = meta.len();
    if meta.is_dir() {
        for entry in fs::read_dir(path)? {
            size = size.saturating_add(tree_size(&entry?.path())?);
        }
    }
    Ok(size)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::manage::TempDirGuard;

    fn fixture() -> (TempDirGuard, Batch) {
        let temp = TempDirGuard::new_in(&std::env::temp_dir(), "recovery").unwrap();
        let root = temp.path();
        let mut batch = Batch::open(root, |_| unreachable!()).unwrap();
        let next = root.join("new");
        fs::write(root.join("active.yaml"), b"unchanged").unwrap();
        for name in [
            "cordtui",
            "cordd",
            "bin",
            "lib",
            "concord",
            "cordd.release.json",
        ] {
            let dest = root.join(name);
            let new = next.join(name);
            fs::create_dir_all(&next).unwrap();
            match name {
                "bin" | "lib" => {
                    fs::create_dir(&dest).unwrap();
                    fs::create_dir(&new).unwrap();
                    fs::write(dest.join("file"), b"old").unwrap();
                    fs::write(new.join("file"), b"new").unwrap();
                }
                "concord" => {
                    std::os::unix::fs::symlink("bin/file", &dest).unwrap();
                    fs::write(&new, b"wrapper").unwrap();
                }
                _ => {
                    if !name.ends_with(".json") {
                        fs::write(&dest, b"old").unwrap();
                    }
                    fs::write(&new, b"new").unwrap();
                }
            }
            batch.stage(&dest, &new).unwrap();
        }
        (temp, batch)
    }

    fn original(root: &Path) {
        for name in ["cordtui", "cordd", "bin/file", "lib/file", "concord"] {
            assert_eq!(fs::read(root.join(name)).unwrap(), b"old");
        }
        assert_eq!(
            fs::read_link(root.join("concord")).unwrap(),
            Path::new("bin/file")
        );
        assert!(!root.join("cordd.release.json").exists());
        assert_eq!(fs::read(root.join("active.yaml")).unwrap(), b"unchanged");
    }

    #[test]
    fn recovery_does_not_depend_on_the_download_directory() {
        let (temp, mut batch) = fixture();
        let root = temp.path();
        fs::remove_dir_all(root.join("new")).unwrap();
        let err = batch
            .commit(Some(Health::default()), |_, rollback| {
                if rollback {
                    original(root);
                    Ok(())
                } else {
                    assert_eq!(fs::read(root.join("bin/file")).unwrap(), b"new");
                    assert_eq!(fs::read(root.join("lib/file")).unwrap(), b"new");
                    bail!("restart failed")
                }
            })
            .unwrap_err();
        assert!(err.to_string().contains("All changes rolled back"));
        original(root);
        assert!(!root.join(JOURNAL).exists());
    }

    #[test]
    fn managed_runtime_is_readable_by_the_service_without_opening_the_backup() {
        let temp = TempDirGuard::new_in(&std::env::temp_dir(), "runtime").unwrap();
        let root = temp.path();
        let src = root.join("private");
        fs::DirBuilder::new().mode(0o700).create(&src).unwrap();
        for (name, mode) in [("loader", 0o700), ("lib.so", 0o600)] {
            let path = src.join(name);
            fs::write(&path, b"runtime").unwrap();
            fs::set_permissions(&path, fs::Permissions::from_mode(mode)).unwrap();
        }
        let dest = root.join("lib");
        let mut batch = Batch::open(root, |_| unreachable!()).unwrap();
        batch.stage(&dest, &src).unwrap();
        let permissions = |file: &Path| fs::metadata(file).unwrap().mode() & 0o7777;
        assert_eq!(permissions(&batch.scratch[0]), 0o700);
        batch.commit(None, |_, _| unreachable!()).unwrap();
        assert_eq!(permissions(&dest), 0o755);
        assert_eq!(permissions(&dest.join("loader")), 0o755);
        assert_eq!(permissions(&dest.join("lib.so")), 0o644);
        assert_eq!(permissions(&src), 0o700);
        assert_eq!(permissions(&src.join("lib.so")), 0o600);
    }

    #[test]
    fn single_restart_and_lock_contention() {
        let (temp, mut batch) = fixture();
        assert!(Batch::open(temp.path(), |_| unreachable!()).is_err());
        let mut count = 0;
        batch
            .commit(Some(Health::default()), |_, rollback| {
                assert!(!rollback);
                count += 1;
                Ok(())
            })
            .unwrap();
        assert_eq!(count, 1);
        assert_eq!(fs::read(temp.path().join("bin/file")).unwrap(), b"new");
        assert!(!batch.path.exists());
    }

    #[test]
    fn stopped_and_skipped_services_never_restart() {
        let (_temp, mut batch) = fixture();
        batch.commit(None, |_, _| unreachable!()).unwrap();
        assert!(!batch.path.exists());
    }

    #[test]
    fn restart_or_health_failure_restores_whole_batch_before_retry() {
        for reason in [
            "restart failed",
            "active config fell back",
            "IPC version mismatch",
        ] {
            let (temp, mut batch) = fixture();
            let mut attempts = Vec::new();
            let err = batch
                .commit(Some(Health::default()), |_, rollback| {
                    attempts.push(rollback);
                    if !rollback {
                        bail!("{reason}");
                    }
                    original(temp.path());
                    Ok(())
                })
                .unwrap_err();
            assert!(err.to_string().contains(reason));
            assert_eq!(attempts, [false, true]);
            original(temp.path());
            assert!(!batch.path.exists());
        }
    }

    #[test]
    fn interrupted_exchange_recovers_each_prefix_including_new_and_existing_files() {
        for position in 0..=6 {
            let (temp, mut batch) = fixture();
            batch.journal.save(&batch.path).unwrap();
            batch.journaled = true;
            for change in batch.journal.changes.iter().take(position) {
                change.switch(false).unwrap();
            }
            drop(batch);
            let Err(e) = Batch::open(temp.path(), |_| unreachable!()) else {
                panic!("should stop after recovery")
            };
            assert!(e.to_string().contains("recovered"));
            original(temp.path());
            assert!(!temp.path().join(JOURNAL).exists());
        }
    }

    #[test]
    fn failed_recovery_preserves_journal_and_can_retry() {
        let (temp, mut batch) = fixture();
        let e = batch
            .commit(Some(Health::default()), |_, _| bail!("service failed"))
            .unwrap_err();
        assert!(e.to_string().contains("recovery incomplete"));
        original(temp.path());
        assert!(batch.path.exists());
        drop(batch);
        let mut retries = 0;
        assert!(
            Batch::open(temp.path(), |_| {
                retries += 1;
                Ok(())
            })
            .is_err()
        );
        assert_eq!(retries, 1);
        assert!(!temp.path().join(JOURNAL).exists());
        original(temp.path());
    }
}
