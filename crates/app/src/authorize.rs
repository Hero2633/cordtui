//! 系统授权只在 TUI 释放终端之后发生。子进程继承原始终端，不接管密码输入。
use std::{path::Path, process::Command};

use crate::config::{BackendSettings, DEFAULT_SYSTEM_DAEMON_SOCKET};

use anyhow::{Result, bail, ensure};
use cordtui_domain::{UiLanguage, release::Version};
use cordtui_tui::UpgradePlan;

const CLIENT: &str = "/usr/local/bin/cordtui";

fn arguments(pair: Option<&str>, core: Option<&str>) -> Result<Vec<String>> {
    ensure!(pair.is_some() || core.is_some(), "empty upgrade plan");
    let mut args = vec![
        "upgrade".into(),
        "--from-ui".into(),
        env!("CARGO_PKG_VERSION").into(),
    ];
    for (tag, flag, skip) in [
        (pair, "--version", "--concord-only"),
        (core, "--concord-version", "--cordtui-only"),
    ] {
        if let Some(tag) = tag {
            ensure!(
                Version::parse(tag).is_some() && !tag.contains('%'),
                "invalid release target"
            );
            args.extend([flag.into(), tag.into()]);
        } else {
            args.push(skip.into());
        }
    }
    Ok(args)
}

pub(crate) fn execute(plan: UpgradePlan, backend: &BackendSettings) -> Result<()> {
    let args = arguments(plan.pair.as_deref(), plan.core.as_deref())?;
    let zh = plan.language == UiLanguage::ZhCn;
    // 自定义套接字可能指向另一套服务，不能把该会话的确认应用到系统安装。
    if backend.socket != Path::new(DEFAULT_SYSTEM_DAEMON_SOCKET)
        || (backend.concord_bin != Path::new("concord")
            && backend.concord_bin != Path::new("/usr/local/bin/concord"))
        || !std::env::current_exe().is_ok_and(|path| path == Path::new(CLIENT))
    {
        let message = if zh {
            "安装路径或服务与系统默认值不一致，未执行升级。请先确认目标。"
        } else {
            "Installation or service differs from the system default. No upgrade ran. Check the target first."
        };
        bail!("{message}\nsudo {CLIENT} {} --dry-run", args.join(" "));
    }
    let mut child = if crate::manage::detect_euid() == 0 {
        Command::new(CLIENT)
    } else {
        let mut sudo = Command::new("/usr/bin/sudo");
        sudo.args(["--", CLIENT]);
        sudo
    };
    // 界面只展示官方系统安装，不能继承测试源、仓库、令牌或用户指定的程序路径。
    child
        .env_clear()
        .env("PATH", "/usr/sbin:/usr/bin:/sbin:/bin");
    for name in ["TERM", "LANG", "LC_ALL", "LC_MESSAGES"] {
        if let Some(v) = std::env::var_os(name) {
            child.env(name, v);
        }
    }
    if !child.args(&args).status().is_ok_and(|s| s.success()) {
        let message = if zh {
            "授权或升级未完成。请核对上方输出，再由管理员执行"
        } else {
            "Authorization or upgrade did not finish. Check the output before retrying as administrator"
        };
        bail!("{message}\nsudo {CLIENT} {}", args.join(" "));
    }
    println!(
        "{}",
        if zh {
            "请重新打开 cordtui 并核对运行版本。"
        } else {
            "Reopen cordtui and check the running versions."
        }
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::{Cli, Command as Subcommand};
    use clap::Parser;

    #[test]
    fn confirmed_targets_are_pinned_with_no_shell_or_implicit_latest() {
        for (pair, core) in [
            (Some("v0.2.0"), None),
            (None, Some("v0.1.1+10")),
            (Some("v0.2.0"), Some("v0.1.1+10")),
        ] {
            let args = arguments(pair, core).unwrap();
            let cli = Cli::try_parse_from(std::iter::once(CLIENT.into()).chain(args)).unwrap();
            let Some(Subcommand::Upgrade(parsed)) = cli.command else {
                panic!("missing upgrade")
            };
            assert_eq!(parsed.version.as_deref(), pair);
            assert_eq!(parsed.concord_version.as_deref(), core);
            assert_eq!(parsed.cordtui_only, core.is_none());
            assert_eq!(parsed.concord_only, pair.is_none());
            assert_eq!(parsed.from_ui.as_deref(), Some(env!("CARGO_PKG_VERSION")));
        }
        assert!(arguments(None, None).is_err());
        for bad in [
            "--help",
            "v0.1.1 --repo other/project",
            "v0.1.1-rc1",
            "v0.1.1%2B3",
            "v1.2.3\n",
        ] {
            assert!(arguments(None, Some(bad)).is_err());
        }
    }
}
