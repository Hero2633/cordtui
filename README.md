# cordtui

**Linux 服务器上的终端代理客户端**

A terminal proxy client for Linux servers

[简体中文](#简体中文) · [English](#english) · [下载 / Download v0.1.1](https://github.com/Hero2633/cordtui/releases/tag/v0.1.1) · [截图 / Screenshots](#screenshots) · [更新记录 / Changelog](CHANGELOG.md)

![Obsidian 代理页，1,002 个成员完成测速 · Proxy group after a batch latency test](docs/images/proxies.png)

## 简体中文

通过 SSH 导入订阅、选择节点、检查分流和实时连接。无需浏览器或桌面环境。关闭终端后，后台服务继续转发流量、更新订阅并记录用量。

### 安装

支持使用 systemd 的 x86-64 和 ARM64 Linux 服务器。[安装脚本](scripts/install.sh)会下载客户端、守护进程和兼容的 Concord 内核，创建服务账号并启动 `cordd.service`。建议先检查脚本内容，再以管理员权限执行。

```sh
curl -fsSLo install-cordtui.sh https://raw.githubusercontent.com/Hero2633/cordtui/v0.1.1/scripts/install.sh
sudo bash install-cordtui.sh --cordtui-version v0.1.1
```

使用 sudo 安装后，重新登录 SSH 使 `cordtui` 用户组权限生效。该组可以控制路由和访问订阅数据，请仅授予可信用户。

```sh
cordtui status
cordtui
```

手动安装可从[发布页](https://github.com/Hero2633/cordtui/releases/tag/v0.1.1)下载 GNU 或 musl 压缩包，使用 `SHA256SUMS` 核对文件。压缩包包含 `cordtui` 与 `cordd`，跳过安装脚本时需单独安装 Concord。

### 首次连接

1. 在仪表盘按 **a**，填写名称，按 **Tab** 切换到来源，粘贴订阅链接或输入本地 YAML 路径。按 **Enter** 导入。
2. 核对选中的配置，再按 **Enter** 激活。首次启动使用的保底配置不转发流量。
3. 按 **2** 进入代理页，选择策略组。按 **T** 批量测速，点击节点或用方向键选中后按 **Enter** 切换。
4. 按 **Ctrl+P** 搜索 `copyEnv`，将显示的命令复制到需要代理的 shell 中执行。按 **4** 查看请求，按 **q** 退出客户端。

远程修改 TUN 路由前，建议保留第二个管理会话，以免 SSH 连接中断。

### 六个页面

| 页面 | 常用操作 |
| --- | --- |
| **1 · 仪表盘** | 查看出口、服务延迟，切换代理模式与 TUN。 |
| **2 · 代理** | 在列表与卡片间切换，筛选、测速，取消自动组的手动固定。 |
| **3 · 配置** | 设置更新周期，预览合并后的 YAML。选中本地配置后按 **n** 同步指定节点。 |
| **4 · 请求** | 查看实时连接、最近 64 条关闭记录、DNS 查询和按需开启的 HTTP 抓包。 |
| **5 · 流量** | 对比不同周期的用量，按应用、域名或节点查看明细。 |
| **6 · 工具** | 调整网络设置、查看日志、管理备份，切换语言、密度与刷新策略。 |

支持鼠标点击和滚轮。按 **?** 查看快捷键，按 **Ctrl+P** 搜索命令、策略组、节点、订阅和设置。

[使用手册](docs/user-guide.md) · [按键与鼠标](docs/keybindings.md) · [节点同步](docs/design/node-sync.md) · [YAML 编辑器](docs/design/interaction.md)

### 升级与恢复

从 v0.1.0 升级前，请先记下 TUN、代理模式和手选节点。旧版部分选择只存在内存中。配套升级两个程序后，重新设置缺失项一次。此后重启会恢复网络设置与各订阅的手动选择，未固定的自动组继续按健康检查选路。

```sh
sudo cordtui upgrade --dry-run
sudo cordtui upgrade
```

降级前请备份配置，旧版本保存时可能丢失新增的节点同步字段。运行 `sudo cordtui uninstall` 可卸载程序并保留配置。详见[持久化矩阵与重启验证](docs/persistence.md)。

### 架构与许可

`cordtui` 通过本机 Unix Socket 连接 `cordd`，由守护进程托管 Concord 子进程并通过原生 IPC 控制内核。终端界面按事件重绘，按当前页面订阅数据。

[架构](docs/architecture.md) · [IPC 协议](docs/concord-protocol.md) · [性能实测](docs/design/performance.md) · [路线图](docs/roadmap.md) · [贡献指南](CONTRIBUTING.md)

本项目采用 [GPL-3.0-or-later](LICENSE)，独立开发，与 Concord 及 FlClash 官方无隶属关系。详见[第三方声明](THIRD_PARTY_NOTICES.md)。

## English

Import a subscription over SSH, choose a route and inspect live connections without opening a web dashboard. The systemd service keeps your proxy running after you disconnect.

[Download](https://github.com/Hero2633/cordtui/releases/tag/v0.1.1) · [User guide (Chinese)](docs/user-guide.md) · [Keyboard and mouse (Chinese)](docs/keybindings.md)

### Install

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

### First connection

1. Press **a** on the dashboard. Enter a name, press **Tab** and paste a subscription URL or a local YAML path. Press **Enter** to import.
2. Review the selected profile. Press **Enter** to activate it. The initial fallback configuration does not forward traffic.
3. Press **2** to choose a proxy group. Press **T** to test the group, then click a node or use the arrow keys and **Enter**.
4. Press **Ctrl+P**, type `copyEnv` and copy the displayed exports into the shell where you need the proxy. Press **4** to inspect requests. Press **q** to leave the client.

Keep a second management session available when changing TUN routes over SSH.

### What you can do

| Page | Controls |
| --- | --- |
| **1 · Dashboard** | Check the current exit, change routing mode, toggle TUN and inspect service latency. |
| **2 · Proxies** | Switch between grouped lists and cards, filter results, test latency and unpin automatic groups. |
| **3 · Profiles** | Schedule updates, preview merged YAML and sync selected nodes into local profiles with **n**. |
| **4 · Requests** | Inspect live connections, the last 64 closed connections, DNS queries and optional HTTP captures. |
| **5 · Traffic** | Compare periods and drill down by application, domain or node. |
| **6 · Tools** | Edit network settings, inspect logs, manage backups, change language and tune display density or refresh behavior. |

Click the tabs and controls or press **?** for shortcuts. **Ctrl+P** searches commands, groups, nodes, profiles and settings. English and Simplified Chinese are available.

[Screenshots](#screenshots) · [Node sync walkthrough](docs/design/node-sync.md) · [YAML editor](docs/design/interaction.md)

### Upgrades and recovery

Before upgrading from v0.1.0, record your current TUN state, mode and manual selections. Older builds kept some choices only in memory. Reapply any missing values once after upgrading both binaries. Subsequent restarts restore explicit choices per profile and leave automatic groups free to select a healthy node.

```sh
sudo cordtui upgrade --dry-run
sudo cordtui upgrade
```

Back up the configuration before downgrading. Older versions may drop newer node sync settings when saving. To remove the installation while retaining configuration, run `sudo cordtui uninstall`. See [persistence and recovery](docs/persistence.md) for storage locations and restart behavior.

### How it works

`cordtui` connects to `cordd` through a local Unix socket. The daemon owns the Concord process and speaks its native IPC protocol. Profile updates and traffic accounting continue when no terminal is attached. The client redraws on events and subscribes to page-specific data as needed.

[Architecture](docs/architecture.md) · [IPC contract](docs/concord-protocol.md) · [Performance measurements](docs/design/performance.md) · [Roadmap](docs/roadmap.md) · [Contributing](CONTRIBUTING.md)

### License

[GPL-3.0-or-later](LICENSE). cordtui is an independent project with no official affiliation with Concord or FlClash. See [third-party notices](THIRD_PARTY_NOTICES.md).

## Screenshots

| 仪表盘 · Dashboard | 配置 · Profiles |
| --- | --- |
| [![Dashboard with live traffic](docs/images/dashboard.png)](docs/images/dashboard.png) | [![Remote and local profiles](docs/images/profiles.png)](docs/images/profiles.png) |
| **请求 · Requests** | **流量 · Traffic** |
| [![Live connections and routing details](docs/images/requests.png)](docs/images/requests.png) | [![Traffic history and rankings](docs/images/traffic.png)](docs/images/traffic.png) |

![工具菜单 · Tools](docs/images/tools.png)

以上截图来自隔离环境中的真实终端，使用回环服务和模拟配置。公网出口及外部服务探测在该环境中不可用。

Screenshots show the release candidate in a real terminal with isolated loopback services and synthetic profiles. Public exit and service probes are unavailable in this lab.
