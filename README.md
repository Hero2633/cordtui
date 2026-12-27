# cordtui

**简体中文** · [English](README.en.md)

面向 Linux 服务器的终端代理客户端。通过 SSH 管理订阅、切换策略组、检查连接与流量。断开 SSH 后，后台服务 `cordd` 继续转发流量，按计划更新订阅并记录用量。

[下载最新正式版](https://github.com/Hero2633/cordtui/releases/latest) · [安装](#安装) · [界面预览](#界面预览) · [使用手册](docs/user-guide.md) · [文档索引](docs/README.md) · [更新记录](CHANGELOG.md)

![代理节点与策略组的批量测速结果](docs/images/zh/proxies.png)

## 安装

支持使用 systemd 的 x86-64 和 ARM64 Linux 服务器。DEB 系和 RPM 系使用相同的安装步骤。已安装的用户请看[升级与恢复](#升级与恢复)。

首次安装时，在空目录中下载[最新正式版](https://github.com/Hero2633/cordtui/releases/latest)对应的[安装脚本](scripts/install.sh)。检查脚本后，在同一终端中选择下面一种方式。

```sh
release_url=$(curl -fsSIL -o /dev/null -w '%{url_effective}' https://github.com/Hero2633/cordtui/releases/latest) &&
  tag=${release_url##*/} &&
  curl -fsSLo install-cordtui.sh "https://raw.githubusercontent.com/Hero2633/cordtui/$tag/scripts/install.sh"
```

### 由脚本下载程序

脚本自动选择架构，下载并校验最新正式版的 `cordtui`、`cordd` 和 Concord 内核。

```sh
sudo bash install-cordtui.sh
```

### 手动下载 Release 包

运行 `uname -m` 查看服务器架构。在[发布页](https://github.com/Hero2633/cordtui/releases/latest)的 **Assets** 中，下载对应架构的 `-musl.tar.gz` 包和 `SHA256SUMS`，版本应与上面的 `$tag` 一致。将两个文件放在安装脚本旁，保留原文件名。文件名中的 `unknown` 表示 Rust 编译目标未指定厂商。

```sh
pkg="cordtui-${tag}-$(uname -m)-unknown-linux-musl.tar.gz"
awk -v file="$pkg" '$2 == file' SHA256SUMS | sha256sum --check --strict - &&
  tar -xzf "$pkg" &&
  sudo bash install-cordtui.sh --cordtui-bin ./cordtui --cordd-bin ./cordd
```

命令会先校验压缩包，成功后再解压并安装客户端和守护进程。脚本仍会联网下载 Concord。选用 GNU 包、指定版本或保留已有内核时，请看[手动安装指南](docs/user-guide.md#manual-install)。

### 确认安装

两种方式都会创建服务账号并启动 `cordd.service`。使用 sudo 安装后，重新登录 SSH 使 `cordtui` 用户组权限生效。该组可以控制路由和访问订阅数据，请仅授予可信用户。

```sh
cordtui status
cordtui
```

## 首次连接

1. 在仪表盘按 **a**，填写名称，按 **Tab** 切换到来源，粘贴订阅链接或输入本地 YAML 路径。按 **Enter** 导入。
2. 核对选中的配置，再按 **Enter** 激活。首次启动使用的保底配置不转发流量。
3. 按 **2** 进入代理页，选择策略组。按 **T** 批量测速，点击节点或用方向键选中后按 **Enter** 切换。
4. 按 **Ctrl+P** 搜索 `copyEnv`，将显示的命令复制到需要代理的 shell 中执行。按 **4** 查看请求，按 **q** 退出客户端。

远程启用 TUN 前，请确认管理流量可绕过隧道，并保留独立的控制台访问方式。

## 功能概览

| 页面 | 常用操作 |
| --- | --- |
| **1 · 仪表盘** | 查看出口、服务延迟，切换代理模式与 TUN。 |
| **2 · 代理** | 在列表与卡片间切换，筛选、测速，取消自动组的手动固定。 |
| **3 · 配置** | 设置更新周期，预览合并后的 YAML。选中本地配置后按 **n** 同步指定节点。 |
| **4 · 请求** | 查看实时连接、最近 64 条关闭记录、DNS 查询和按需开启的 HTTP 抓包。 |
| **5 · 流量** | 对比不同周期的用量，按应用、域名或节点查看明细。 |
| **6 · 工具** | 调整网络设置、查看日志和备份，在「关于」检查正式版与升级。 |

支持鼠标点击和滚轮。按 **?** 查看快捷键，按 **Ctrl+P** 搜索命令、策略组、节点、订阅和设置。

[使用手册](docs/user-guide.md) · [按键与鼠标](docs/keybindings.md) · [节点同步](docs/user-guide.md#node-sync) · [配置扩展](docs/user-guide.md#extensions) · [命令行](docs/cli.md)

## 界面预览

在配置页按 `e` 打开编辑窗口。用 `Tab` 和 `Shift+Tab` 在字段、取消和保存之间切换。悬停只提示可点击的位置，不会切换节点。

![80×24 的配置编辑窗口](docs/images/zh/edit-profile.png)

| 仪表盘 | 配置管理 |
| --- | --- |
| ![当前出口、实时速率与活跃连接](docs/images/zh/dashboard.png) | ![订阅与本地配置管理](docs/images/zh/profiles.png) |
| **请求分析** | **流量统计** |
| ![活跃连接与分流情况](docs/images/zh/requests.png) | ![分时流量与用量排行](docs/images/zh/traffic.png) |

![工具与设置](docs/images/zh/tools.png)

## 升级与恢复

v0.1.4 在「工具 → 关于」显示配套程序与 Concord 的版本、兼容性和上次检查时间。按 `u` 立即检查。默认每天检查一次，可关闭。只有确认后才安装，全部升级会跳过待验证内核。详见[兼容性矩阵](docs/compatibility.md)。

从 v0.1.2 首次升级时，仍由旧版执行。请先备份配置和订阅源，确保管理连接不依赖待重启的代理。以下命令将 `cordtui` 与 `cordd` 升级到最新正式版，保留现有 Concord。升级会重启正在运行的 `cordd.service`，代理连接可能短暂中断。

```sh
sudo cordtui upgrade --cordtui-only --dry-run
sudo cordtui upgrade --cordtui-only
cordtui --version
cordd --version
cordtui status
```

使用 v0.1.4 升级时会先核对校验清单并验证配套程序和内核配置。切换或健康检查失败时尝试整批恢复。若提示待重启或恢复未完成，请保留备份并按[恢复步骤](docs/user-guide.md#故障恢复与卸载)处理。

从 v0.1.0 升级时，先记录代理模式、TUN 和手动选择。升级后核对并重新设置旧版未保存的值。详见[备份、升级与回退](docs/user-guide.md#upgrade)。

## 架构与许可

`cordtui` 通过本机 Unix Socket 连接 `cordd`，由守护进程托管 Concord 子进程并通过原生 IPC 控制内核。终端界面按事件重绘，按当前页面订阅数据。

[架构](docs/architecture.md) · [IPC 协议](docs/concord-protocol.md) · [性能实测](docs/design/performance.md) · [路线图](docs/roadmap.md) · [贡献指南](CONTRIBUTING.md)

本项目采用 [GPL-3.0-or-later](LICENSE)，独立开发，与 Concord 及 FlClash 官方无隶属关系。详见[第三方声明](THIRD_PARTY_NOTICES.md)。

## 致谢

感谢 [LINUX DO](https://linux.do/) 社区为 cordtui 带来的灵感。
