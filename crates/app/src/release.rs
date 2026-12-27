//! 后台查询只访问官方发布源，不读取 CLI 的镜像、令牌或订阅设置。
use cordtui_domain::release::{
    Check, CheckError, Component, Release, Version, VersionStatus, compare,
};
use serde::{Deserialize, Serialize};
use std::{env::consts::ARCH, path::PathBuf};
use tokio::process::Command;

use crate::config::{EnvVars, default_log_file_path, save_private_file};
use crate::manage::{
    DEFAULT_CONCORD_REPO, DEFAULT_CORDTUI_REPO, find_sha256_entry, url_encode_tag,
};

#[derive(Deserialize)]
struct Published {
    tag_name: String,
    draft: bool,
    prerelease: bool,
}

pub(crate) fn stable_tag(raw: &str) -> Result<String, CheckError> {
    let r: Published = serde_json::from_str(raw).map_err(|_| CheckError::NoStableRelease)?;
    if r.draft || r.prerelease || Version::parse(&r.tag_name).is_none() {
        return Err(CheckError::NoStableRelease);
    }
    Ok(r.tag_name.replace("%2B", "+").replace("%2b", "+"))
}

pub(crate) fn concord_digests(tag: &str, arch: &str, sums: &str) -> Vec<String> {
    let file_version = tag.replace('+', ".");
    ["gnu", "musl"]
        .into_iter()
        .filter_map(|abi| {
            let name = format!("concord-{file_version}-{arch}-unknown-linux-{abi}");
            find_sha256_entry(sums, &name)
        })
        .collect()
}

async fn get(url: &str, port: u16) -> Result<String, CheckError> {
    let mut curl = Command::new("curl");
    curl.kill_on_drop(true).args([
        "-q",
        "-sL",
        "--proto",
        "=https",
        "--max-redirs",
        "4",
        "--connect-timeout",
        "5",
        "--max-time",
        "12",
        "--max-filesize",
        "1048576",
        "-A",
        "cordtui",
        "-w",
        "\n%{http_code}",
    ]);
    if port != 0 {
        curl.args([
            "--proxy",
            &format!("http://127.0.0.1:{port}"),
            "--noproxy",
            "",
        ]);
    }
    let output = curl
        .arg(url)
        .output()
        .await
        .map_err(|_| CheckError::Network)?;
    if !output.status.success() {
        return Err(CheckError::Network);
    }
    let raw = String::from_utf8(output.stdout).map_err(|_| CheckError::Network)?;
    match raw.rsplit_once('\n') {
        Some((body, "200")) => Ok(body.into()),
        Some((_, "403" | "429")) => Err(CheckError::RateLimited),
        Some((_, "404")) => Err(CheckError::NoStableRelease),
        _ => Err(CheckError::Network),
    }
}

async fn latest(component: Component, port: u16) -> Result<Release, CheckError> {
    let repo = match component {
        Component::Cordtui => DEFAULT_CORDTUI_REPO,
        Component::Concord => DEFAULT_CONCORD_REPO,
    };
    let response = get(
        &format!("https://api.github.com/repos/{repo}/releases/latest"),
        port,
    )
    .await?;
    let tag = stable_tag(&response)?;
    let digests = if component == Component::Concord {
        let url = format!(
            "https://github.com/{repo}/releases/download/{}/SHA256SUMS",
            url_encode_tag(&tag)
        );
        // 仍可公布已查到的版本。旧安装无独立摘要时不能推定构建号。
        concord_digests(&tag, ARCH, &get(&url, port).await.unwrap_or_default())
    } else {
        Vec::new()
    };
    Ok(Release { tag, digests })
}

fn cache_path(component: Component) -> PathBuf {
    default_log_file_path(&EnvVars::from_process()).with_file_name(format!(
        "release-{}-{ARCH}.toml",
        component.name().to_ascii_lowercase()
    ))
}

const CLIENT: &str = env!("CARGO_PKG_VERSION");

#[derive(Serialize, Deserialize)]
struct CachedCheck {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    checked_by: Option<String>,
    #[serde(flatten)]
    check: Check,
}

impl CachedCheck {
    fn new(component: Component, check: Check) -> Self {
        Self {
            checked_by: (component == Component::Cordtui).then(|| CLIENT.to_owned()),
            check,
        }
    }
}

fn read_cache(path: &std::path::Path, component: Component) -> Option<Check> {
    let meta = std::fs::symlink_metadata(path).ok()?;
    if !meta.is_file() || meta.len() > 4096 {
        return None;
    }
    let CachedCheck {
        checked_by,
        mut check,
    } = toml::from_str(&std::fs::read_to_string(path).ok()?).ok()?;
    if check.latest.is_some() != check.success_at.is_some()
        || check.latest.as_ref().is_some_and(|r| {
            Version::parse(&r.tag).is_none()
                || r.tag.contains('%')
                || r.digests.len() > 2
                || r.digests
                    .iter()
                    .any(|d| d.len() != 64 || !d.bytes().all(|b| b.is_ascii_hexdigit()))
        })
    {
        return None;
    }
    // 旧客户端的结果可能早于本次发布。当前客户端重新查询后，即使本地
    // 构建领先于正式版，也应遵守正常检查周期。限流退避独立保留。
    if component == Component::Cordtui
        && checked_by.as_deref() != Some(CLIENT)
        && check
            .latest
            .as_ref()
            .is_some_and(|release| compare(component, CLIENT, &release.tag) == VersionStatus::Newer)
    {
        check.latest = None;
        check.success_at = None;
    }
    Some(check)
}

pub fn cached() -> [Check; 2] {
    Component::ALL
        .map(|component| read_cache(&cache_path(component), component).unwrap_or_default())
}

pub fn check(
    component: Component,
    port: u16,
    mut prior: Check,
) -> cordtui_tui::preferences::CheckFuture {
    Box::pin(async move {
        let result = latest(component, port).await;
        prior.finish(result, cordtui_tui::state::now_unix_secs());
        let snapshot = CachedCheck::new(component, prior.clone());
        let _ = tokio::task::spawn_blocking(move || {
            if let Ok(text) = toml::to_string(&snapshot) {
                let _ = save_private_file(&cache_path(component), &text);
            }
        })
        .await;
        prior
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_latest_stable_releases_with_both_flags_are_eligible() {
        for (draft, prerelease) in [(false, true), (true, false), (true, true)] {
            let body =
                serde_json::json!({"tag_name":"v1.0.0","draft":draft,"prerelease":prerelease});
            assert_eq!(
                stable_tag(&body.to_string()),
                Err(CheckError::NoStableRelease)
            );
        }
        for tag in ["v1.0.0-alpha", "v1.0.0-rc.1", "beta", "nightly", "main"] {
            let body = serde_json::json!({"tag_name":tag,"draft":false,"prerelease":false});
            assert!(stable_tag(&body.to_string()).is_err());
        }
        assert!(stable_tag(r#"{"tag_name":"v1.0.0"}"#).is_err());
        assert_eq!(
            stable_tag(r#"{"tag_name":"v0.1.1%2B3","draft":false,"prerelease":false}"#).unwrap(),
            "v0.1.1+3"
        );
    }

    #[test]
    fn digest_lookup_excludes_archives_and_other_platforms() {
        let sums = format!(
            "{}  concord-v0.1.1.3-aarch64-unknown-linux-musl\n{}  concord-v0.1.1.3-x86_64-unknown-linux-gnu.tar.gz\n{} *concord-v0.1.1.3-x86_64-unknown-linux-musl\n",
            "a".repeat(64),
            "b".repeat(64),
            "c".repeat(64)
        );
        assert_eq!(
            concord_digests("v0.1.1+3", "x86_64", &sums),
            ["c".repeat(64)]
        );
        assert!(concord_digests("v0.1.1+4", "x86_64", &sums).is_empty());
    }

    #[test]
    fn corrupt_or_non_release_cache_cannot_offer_an_install() {
        let path = std::env::temp_dir().join(format!("cordtui-cache-{}", std::process::id()));
        let mut check = Check::default();
        check.finish(
            Ok(Release {
                tag: "v1.0.0".into(),
                digests: vec![],
            }),
            123,
        );
        save_private_file(&path, &toml::to_string(&check).unwrap()).unwrap();
        assert_eq!(read_cache(&path, Component::Cordtui), Some(check));
        for raw in ["bad", "success_at=1\n[latest]\ntag='main'"] {
            std::fs::write(&path, raw).unwrap();
            assert_eq!(read_cache(&path, Component::Cordtui), None);
        }
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn upgrade_refreshes_only_stale_client_results_and_respects_backoff() {
        let path =
            std::env::temp_dir().join(format!("cordtui-upgrade-cache-{}", std::process::id()));
        let app = Component::Cordtui;
        let now = 1000;
        let mut check = Check::default();
        check.finish(
            Ok(Release {
                tag: "v0.1.3".into(),
                digests: vec![],
            }),
            now,
        );
        let save = |text: String| save_private_file(&path, &text).unwrap();
        save(toml::to_string(&check).unwrap());
        assert_eq!(read_cache(&path, Component::Concord), Some(check.clone()));
        let expired = read_cache(&path, app).unwrap();
        assert_eq!(expired, Check::default());
        assert_eq!(expired.delay(now), 0);

        let mut cache = CachedCheck::new(app, check.clone());
        let fresh = toml::to_string(&cache).unwrap();
        assert_eq!(toml::from_str::<Check>(&fresh).unwrap(), check);
        save(fresh);
        assert_eq!(read_cache(&path, app), Some(check));

        cache.checked_by = Some("0.1.3".into());
        cache.check.finish(Err(CheckError::RateLimited), now);
        save(toml::to_string(&cache).unwrap());
        let limited = read_cache(&path, app).unwrap();
        assert!(limited.latest.is_none());
        assert_eq!(limited.error, Some(CheckError::RateLimited));
        assert_eq!(limited.delay(now), 900);

        for tag in [CLIENT, "v99.0.0"] {
            cache.check.finish(
                Ok(Release {
                    tag: tag.into(),
                    digests: vec![],
                }),
                now,
            );
            save(toml::to_string(&cache).unwrap());
            assert_eq!(read_cache(&path, app), Some(cache.check.clone()));
        }
        std::fs::remove_file(path).unwrap();
    }

    #[tokio::test]
    #[ignore = "manual check against the two official release endpoints"]
    async fn official_release_metadata() {
        for component in Component::ALL {
            let release = latest(component, 0).await.unwrap();
            println!(
                "{} {} ({} digests)",
                component.name(),
                release.tag,
                release.digests.len()
            );
            if component == Component::Concord {
                assert!(!release.digests.is_empty());
            }
        }
    }
}
