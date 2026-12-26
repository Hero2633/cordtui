# cordtui

A terminal proxy client for Linux servers. Import a subscription over SSH, choose a route and inspect live connections without opening a web dashboard. The systemd service keeps your proxy running after you disconnect.

[Download v0.1.1](https://github.com/Hero2633/cordtui/releases/tag/v0.1.1) · [中文使用手册](docs/user-guide.md) · [Keyboard and mouse](docs/keybindings.md) · [Changelog](CHANGELOG.md)

![Obsidian proxy view showing a tested group of 1,002 entries](docs/images/proxies.png)

## Install

Use a Linux host with systemd on x86-64 or ARM64. The installer downloads the client, the daemon and a compatible Concord engine, creates a service account and starts `cordd.service`. Review the [installer](scripts/install.sh) before running it as root.

```sh
curl -fsSLo install-cordtui.sh https://raw.githubusercontent.com/Hero2633/cordtui/v0.1.1/scripts/install.sh
sudo bash install-cordtui.sh --cordtui-version v0.1.1
```

If you installed with sudo, reconnect over SSH to apply membership in the `cordtui` group. Only add trusted operators to this group. They can change routing and access subscription data.

```sh
cordtui status
cordtui
```

For manual installation, the [release](https://github.com/Hero2633/cordtui/releases/tag/v0.1.1) includes GNU and musl archives and a SHA-256 manifest. Each archive contains `cordtui` and `cordd`. Install Concord separately if you skip the installer.

## First connection

1. Press **a** on the dashboard. Enter a name, press **Tab** and paste a subscription URL or a local YAML path. Press **Enter** to import.
2. Review the selected profile. Press **Enter** to activate it. The initial fallback configuration does not forward traffic.
3. Press **2** to choose a proxy group. Press **T** to test the group, then click a node or use the arrow keys and **Enter**.
4. Press **Ctrl+P**, type `copyEnv` and copy the displayed exports into the shell where you need the proxy. Press **4** to inspect requests. Press **q** to leave the client.

Keep a second management session available when changing TUN routes over SSH.

## What you can do

| Page | Controls |
| --- | --- |
| **1 · Dashboard** | Check the current exit, change routing mode, toggle TUN and inspect service latency. |
| **2 · Proxies** | Switch between grouped lists and cards, filter results, test latency and unpin automatic groups. |
| **3 · Profiles** | Schedule updates, preview merged YAML and sync selected nodes into local profiles with **n**. |
| **4 · Requests** | Inspect live connections, the last 64 closed connections, DNS queries and optional HTTP captures. |
| **5 · Traffic** | Compare periods and drill down by application, domain or node. |
| **6 · Tools** | Edit network settings, inspect logs, manage backups, change language and tune display density or refresh behavior. |

Click the tabs and controls or press **?** for shortcuts. **Ctrl+P** searches commands, groups, nodes, profiles and settings. English and Simplified Chinese are available.

| Dashboard | Profiles |
| --- | --- |
| [![Dashboard with live traffic](docs/images/dashboard.png)](docs/images/dashboard.png) | [![Remote and local profiles](docs/images/profiles.png)](docs/images/profiles.png) |
| **Requests** | **Traffic** |
| [![Live connections and routing details](docs/images/requests.png)](docs/images/requests.png) | [![Traffic history and rankings](docs/images/traffic.png)](docs/images/traffic.png) |

[View the tools menu](docs/images/tools.png) · [Node sync walkthrough](docs/design/node-sync.md) · [YAML editor](docs/design/interaction.md)

Screenshots show the release candidate in a real terminal with isolated loopback services and synthetic profiles. Public exit and service probes are unavailable in this lab.

## Upgrades and recovery

Before upgrading from v0.1.0, record your current TUN state, mode and manual selections. Older builds kept some choices only in memory. Reapply any missing values once after upgrading both binaries. Subsequent restarts restore explicit choices per profile and leave automatic groups free to select a healthy node.

```sh
sudo cordtui upgrade --dry-run
sudo cordtui upgrade
```

Back up the configuration before downgrading. Older versions may drop newer node sync settings when saving. To remove the installation while retaining configuration, run `sudo cordtui uninstall`. See [persistence and recovery](docs/persistence.md) for storage locations and restart behavior.

## How it works

`cordtui` connects to `cordd` through a local Unix socket. The daemon owns the Concord process and speaks its native IPC protocol. Profile updates and traffic accounting continue when no terminal is attached. The client redraws on events and subscribes to page-specific data as needed.

[Architecture](docs/architecture.md) · [IPC contract](docs/concord-protocol.md) · [Performance measurements](docs/design/performance.md) · [Roadmap](docs/roadmap.md) · [Contributing](CONTRIBUTING.md)

## License

[GPL-3.0-or-later](LICENSE). cordtui is an independent project with no official affiliation with Concord or FlClash. See [third-party notices](THIRD_PARTY_NOTICES.md).
