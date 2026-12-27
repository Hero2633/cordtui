# cordtui

[简体中文](README.md) · **English**

A terminal proxy client for Linux servers. Manage subscriptions, select routes and inspect connections over SSH. A systemd service keeps forwarding traffic, refreshing profiles and recording usage after you disconnect.

[Download latest release](https://github.com/Hero2633/cordtui/releases/latest) · [Install](#install) · [Screenshots](#screenshots) · [User guide (Chinese)](docs/user-guide.md) · [Documentation (Chinese)](docs/README.md) · [Changelog](CHANGELOG.md)

![Batch latency results for a proxy group](docs/images/en/proxies.png)

## Install

Use a Linux host with systemd on x86-64 or ARM64. The same steps apply to DEB and RPM distributions. For an existing installation, see [Upgrades and recovery](#upgrades-and-recovery).

For a new installation, start in an empty directory. Download the [installer](scripts/install.sh) for the [latest release](https://github.com/Hero2633/cordtui/releases/latest), review it and choose one of the following methods in the same shell.

```sh
release_url=$(curl -fsSIL -o /dev/null -w '%{url_effective}' https://github.com/Hero2633/cordtui/releases/latest) &&
  tag=${release_url##*/} &&
  curl -fsSLo install-cordtui.sh "https://raw.githubusercontent.com/Hero2633/cordtui/$tag/scripts/install.sh"
```

### Let the installer download the programs

The installer detects your architecture, downloads the latest stable releases of `cordtui`, `cordd` and Concord, and verifies the packages.

```sh
sudo bash install-cordtui.sh
```

### Install from a downloaded release archive

Run `uname -m` on the server. Under **Assets** on the [release page](https://github.com/Hero2633/cordtui/releases/latest), download the `-musl.tar.gz` archive for that architecture and `SHA256SUMS` from the release matching `$tag` above. Save both next to the installer with their original names. In Rust target names, `unknown` means the vendor is unspecified.

```sh
pkg="cordtui-${tag}-$(uname -m)-unknown-linux-musl.tar.gz"
awk -v file="$pkg" '$2 == file' SHA256SUMS | sha256sum --check --strict - &&
  tar -xzf "$pkg" &&
  sudo bash install-cordtui.sh --cordtui-bin ./cordtui --cordd-bin ./cordd
```

The archive contains the client and daemon. For glibc 2.31 or later, you can also download the GNU archive and change `musl` to `gnu` in `pkg`. The installer still downloads Concord unless you already have a compatible engine and add `--skip-concord` to the install command.

### Verify the installation

Both methods create a service account and start `cordd.service`. If you installed with sudo, reconnect over SSH to apply membership in the `cordtui` group. Only add trusted operators to this group. They can change routing and access subscription data.

```sh
cordtui status
cordtui
```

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

Press `e` on Profiles to edit a profile. Use `Tab` and `Shift+Tab` to move between fields, Cancel and Save. Hovering over a node highlights the target without switching routes.

![Profile editor at 80×24](docs/images/en/edit-profile.png)

| Dashboard | Profiles |
| --- | --- |
| ![Current route and live throughput](docs/images/en/dashboard.png) | ![Subscriptions and local profiles](docs/images/en/profiles.png) |
| **Requests** | **Traffic** |
| ![Live connections and routing details](docs/images/en/requests.png) | ![Traffic history and rankings](docs/images/en/traffic.png) |

![Tools and settings](docs/images/en/tools.png)

## Upgrades and recovery

In v0.1.4, **Tools → About** shows the client and daemon as a pair, with a separate row for Concord. Press `u` to check now or turn off the default daily checks. Installation requires confirmation. **Upgrade all** skips unverified core combinations. See the [compatibility matrix](docs/compatibility.md).

The v0.1.2 updater handles the first upgrade. Back up your configuration and subscription sources, and keep an independent management connection available. These commands update `cordtui` and `cordd` to the latest stable release and keep your installed Concord version. The upgrade restarts an active `cordd.service`, which may briefly interrupt proxy connections.

```sh
sudo cordtui upgrade --cordtui-only --dry-run
sudo cordtui upgrade --cordtui-only
cordtui --version
cordd --version
cordtui status
```

The v0.1.4 updater verifies checksums, both programs and the core configuration before replacing files. It attempts a full rollback if a switch or health check fails. Keep the backups if recovery is incomplete. See the [release notes](docs/releases/v0.1.4.md).

When upgrading from v0.1.0, record your routing mode, TUN state and manual selections first. Review them after the upgrade and reapply any settings the old version did not persist. See [backup, upgrade and rollback (Chinese)](docs/user-guide.md#upgrade).

## How it works

`cordtui` connects to `cordd` through a local Unix socket. The daemon owns the Concord process and speaks its native IPC protocol. Profile updates and traffic accounting continue when no terminal is attached. The client redraws on events and subscribes to page-specific data as needed.

[Architecture](docs/architecture.md) · [IPC contract](docs/concord-protocol.md) · [Performance measurements](docs/design/performance.md) · [Roadmap](docs/roadmap.md) · [Contributing](CONTRIBUTING.md)

## License

[GPL-3.0-or-later](LICENSE). cordtui is an independent project with no official affiliation with Concord or FlClash. See [third-party notices](THIRD_PARTY_NOTICES.md).

## Acknowledgments

Thanks to the [LINUX DO](https://linux.do/) community for inspiring cordtui.
