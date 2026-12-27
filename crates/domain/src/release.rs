//! 版本比较只使用正式发布证据，网络、文件和更新时间由应用层提供。
use crate::CoreRuntimeInfo;
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Component {
    Cordtui,
    Concord,
}

impl Component {
    pub const ALL: [Self; 2] = [Self::Cordtui, Self::Concord];

    pub fn name(self) -> &'static str {
        match self {
            Self::Cordtui => "cordtui",
            Self::Concord => "Concord",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Version {
    pub base: [u32; 3],
    pub build: Option<u32>,
}

impl Version {
    pub fn parse(raw: &str) -> Option<Self> {
        fn number(raw: &str) -> Option<u32> {
            if raw.len() > 1 && raw.starts_with('0') || !raw.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            raw.parse().ok()
        }
        let raw = raw.strip_prefix(['v', 'V']).unwrap_or(raw);
        let decoded = raw.replace("%2B", "+").replace("%2b", "+");
        let (base, build) = if let Some((base, build)) = decoded.split_once('+') {
            (base, Some(number(build)?))
        } else {
            (decoded.as_str(), None)
        };
        let mut parts = base.split('.');
        let base = [
            number(parts.next()?)?,
            number(parts.next()?)?,
            number(parts.next()?)?,
        ];
        parts.next().is_none().then_some(Self { base, build })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VersionStatus {
    Current,
    UpdateAvailable,
    Newer,
    Unverified,
}

pub fn compare(component: Component, current: &str, target: &str) -> VersionStatus {
    let (Some(a), Some(b)) = (Version::parse(current), Version::parse(target)) else {
        return VersionStatus::Unverified;
    };
    if component == Component::Concord && a.base == b.base && a.build.is_none() && b.build.is_some()
    {
        // 部分内核只上报基础版本。缺少构建证据时不能把它当成 +0。
        return VersionStatus::Unverified;
    }
    match a.base.cmp(&b.base).then(a.build.cmp(&b.build)) {
        Ordering::Equal => VersionStatus::Current,
        Ordering::Less => VersionStatus::UpdateAvailable,
        Ordering::Greater => VersionStatus::Newer,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PairStatus {
    Unknown,
    Match,
    Mismatch,
}

pub fn pair_status(client: &str, daemon: Option<&str>) -> PairStatus {
    match (Version::parse(client), daemon.and_then(Version::parse)) {
        (Some(a), Some(b)) if a == b => PairStatus::Match,
        (Some(_), Some(_)) => PairStatus::Mismatch,
        _ => PairStatus::Unknown,
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Release {
    pub tag: String,
    #[serde(default)]
    pub digests: Vec<String>,
}

pub fn core_tag<'a>(
    reported: &'a str,
    runtime: &'a CoreRuntimeInfo,
    latest: Option<&'a Release>,
) -> &'a str {
    let Some(version) = Version::parse(reported) else {
        return reported;
    };
    if version.build.is_some() {
        return reported;
    }
    let compatible = |tag: &&str| Version::parse(tag).is_some_and(|v| v.base == version.base);
    let by_digest = latest
        .filter(|r| {
            runtime
                .core_sha256
                .as_ref()
                .is_some_and(|d| d.len() == 64 && r.digests.contains(d))
        })
        .map(|r| r.tag.as_str());
    by_digest
        .filter(compatible)
        .or_else(|| runtime.core_release.as_deref().filter(compatible))
        .unwrap_or(reported)
}

/// 与安装程序一起原子切换。读取方必须同时核对本地架构与实际文件摘要。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstalledBinary {
    pub tag: String,
    pub arch: String,
    pub sha256: String,
}

impl InstalledBinary {
    pub fn matches(&self, arch: &str, digest: &str) -> bool {
        self.arch == arch
            && self.sha256 == digest
            && digest.len() == 64
            && Version::parse(&self.tag).is_some()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum CheckError {
    Network,
    NoStableRelease,
    RateLimited,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Check {
    pub latest: Option<Release>,
    pub success_at: Option<u64>,
    pub error: Option<CheckError>,
    pub failed_at: Option<u64>,
    #[serde(skip)]
    pub checking: bool,
}

impl Check {
    pub fn finish(&mut self, result: Result<Release, CheckError>, now: u64) {
        self.checking = false;
        match result {
            Ok(release) => {
                self.latest = Some(release);
                self.success_at = Some(now);
                self.error = None;
                self.failed_at = None;
            }
            Err(error) => {
                self.error = Some(error);
                self.failed_at = Some(now);
            }
        }
    }

    pub fn delay(&self, now: u64) -> u64 {
        let (last, interval) = if let Some(failed) = self.failed_at {
            (failed, 15 * 60_u64)
        } else if let Some(success) = self.success_at {
            (success, 24 * 60 * 60_u64)
        } else {
            return 0;
        };
        now.checked_sub(last)
            .map_or(0, |age| interval.saturating_sub(age))
    }
}
