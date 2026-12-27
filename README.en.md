# cordtui

[简体中文](README.md) · **English**

A terminal proxy client for Linux servers. Manage subscriptions, select routes and inspect connections over SSH. A systemd service keeps forwarding traffic, refreshing profiles and recording usage after you disconnect.

[Download latest release](https://github.com/Hero2633/cordtui/releases/latest) · [Install](#install) · [Screenshots](#screenshots) · [User guide (Chinese)](docs/user-guide.md) · [Documentation (Chinese)](docs/README.md) · [Changelog](CHANGELOG.md)

![Batch latency results for a proxy group](docs/images/en/proxies.png)

## Install

Use a Linux host with systemd on x86-64 or ARM64. Download the [installer](scripts/install.sh) from the latest GitHub release.

```sh
release_url=$(curl -fsSIL -o /dev/null -w '%{url_effective}' https://github.com/Hero2633/cordtui/releases/latest) &&
  curl -fsSLo install-cordtui.sh "https://raw.githubusercontent.com/Hero2633/cordtui/${release_url##*/}/scripts/install.sh"
```

Review the script before running it as root. By default, it installs the latest stable versions of `cordtui`, `cordd` and Concord, creates a service account and starts `cordd.service`.

```sh
sudo bash install-cordtui.sh
```

If you installed with sudo, reconnect over SSH to apply membership in the `cordtui` group. Only add trusted operators to this group. They can change routing and access subscription data.

```sh
cordtui status
cordtui
```

For manual installation, the [latest release](https://github.com/Hero2633/cordtui/releases/latest) includes GNU and musl archives and a SHA-256 manifest. Each archive contains `cordtui` and `cordd`. Install Concord separately if you skip the installer.

## First connection

1. Press **a** on the dashboard. Enter a name, press **Tab** and paste a subscription URL or a local YAML path. Press **Enter** to import.
2. Review the selected profile. Press **Enter** to activate it. The initial fallback configuration does not forward traffic.
3. Press **2** to choose a proxy group. Press **T** to test the group, then click a node or use the arrow keys and **Enter**.
4. Press **Ctrl+P**, type `copyEnv` and copy the displayed exports into the shell where you need the proxy. Press **4** to inspect requests. Press **q** to leave the client.

Before enabling TUN over SSH, check that your management route bypasses the tunnel and keep an independent console available.

## Features

| Page | Controls |
| --- | --- |
| **1 · Dashboard** | Check the current exit, change routing mode, toggle TUN and inspect service latency. |
| **2 · Proxies** | Switch between grouped lists and cards, filter results, test latency and unpin automatic groups. |
| **3 · Profiles** | Schedule updates, preview merged YAML and sync selected nodes into local profiles with **n**. |
| **4 · Requests** | Inspect live connections, the last 64 closed connections, DNS queries and optional HTTP captures. |
| **5 · Traffic** | Compare periods and drill down by application, domain or node. |
| **6 · Tools** | Edit network settings, inspect logs and backups, or open About to check stable releases. |

Click the tabs and controls or press **?** for shortcuts. **Ctrl+P** searches commands, groups, nodes, profiles and settings. English and Simplified Chinese are available.

Guides in Chinese · [Keyboard and mouse](docs/keybindings.md) · [Node sync](docs/user-guide.md#node-sync) · [Profile extensions](docs/user-guide.md#extensions) · [CLI](docs/cli.md)

## Screenshots

| Dashboard | Profiles |
| --- | --- |
| ![Current route and live throughput](docs/images/en/dashboard.png) | ![Subscriptions and local profiles](docs/images/en/profiles.png) |
| **Requests** | **Traffic** |
| ![Live connections and routing details](docs/images/en/requests.png) | ![Traffic history and rankings](docs/images/en/traffic.png) |

![Tools and settings](docs/images/en/tools.png)

## Upgrades and recovery

In v0.1.3, **Tools → About** shows the client and daemon as a pair, with a separate row for Concord. Press `u` to check now or turn off the default daily checks. Installation requires confirmation. **Upgrade all** skips unverified core combinations. See the [compatibility matrix](docs/compatibility.md).

The v0.1.2 updater handles the first upgrade. Back up your configuration and subscription sources, and keep an independent management connection available. These commands update `cordtui` and `cordd` to the latest stable release and keep your installed Concord version. The upgrade restarts an active `cordd.service`, which may briefly interrupt proxy connections.

```sh
sudo cordtui upgrade --cordtui-only --dry-run
sudo cordtui upgrade --cordtui-only
cordtui --version
cordd --version
cordtui status
```

The v0.1.3 updater verifies checksums, both programs and the core configuration before replacing files. It attempts a full rollback if a switch or health check fails. Keep the backups if recovery is incomplete. See the [release notes](docs/releases/v0.1.3.md).

When upgrading from v0.1.0, record your routing mode, TUN state and manual selections first. Review them after the upgrade and reapply any settings the old version did not persist. See [backup, upgrade and rollback (Chinese)](docs/user-guide.md#upgrade).

## How it works

`cordtui` connects to `cordd` through a local Unix socket. The daemon owns the Concord process and speaks its native IPC protocol. Profile updates and traffic accounting continue when no terminal is attached. The client redraws on events and subscribes to page-specific data as needed.

[Architecture](docs/architecture.md) · [IPC contract](docs/concord-protocol.md) · [Performance measurements](docs/design/performance.md) · [Roadmap](docs/roadmap.md) · [Contributing](CONTRIBUTING.md)

## License

[GPL-3.0-or-later](LICENSE). cordtui is an independent project with no official affiliation with Concord or FlClash. See [third-party notices](THIRD_PARTY_NOTICES.md).

## Acknowledgments

Thanks to the [LINUX DO](https://linux.do/) community for inspiring cordtui.
