# cordtui

面向无头 Linux Server 的高性能终端代理客户端，基于 Rust (`ratatui`) 构建，通过常驻守护进程 `cordd` 与原生 IPC / JSON-RPC 2.0 驱动 [Concord](https://github.com/concord-net/concord) 内核。

> **当前状态**：采用单一的 `cordd` 原生 IPC 守护进程架构，支持零配置一键安装。已交付无硬边框暖碳黑 + 琥珀橙 FlClash 1:1 六大主页面（仪表盘 / 代理 / 配置 / 请求 / 流量统计 / 工具）、纯单宽零错位图标体系、中英双语热切换、多订阅管理与 `cordd` 内置定时更新、精确内核运行时长、仪表盘右侧 `ON`/`OFF` 核心热启停、`dns.watch` 全流量实时 DNS 流、24h 持久化流量账本（跨重启恢复）、内核统一探针、Tailscale 与 MITM 面板、纯 Unix Socket 隔离及非交互 CLI 子命令（`status` / `mode` / `switch` / `tun` / `sysproxy` / `proxy-env` / `profile` / `upgrade` / `uninstall`）。
>
> 本项目为独立开源项目，采用 **GPL-3.0-or-later** 协议发布，与 Concord 及 FlClash 官方无隶属关系。

## 特性亮点

- **常规与个性化**：按 `6` 进入「工具 → 设置 → 常规」。支持五套色板、快捷键绑定、今日流量卡片和代理环境变量输出。配置页按 `E` 可编辑单条订阅的规则、脚本、节点与代理组，详见[用户指南](docs/user-guide.md)。

- **零配置开箱即用**：一条命令自动安装 `concord`、`cordd`、`cordtui` 与 `cordd.service` 并立即启动服务；无需编辑配置文件或命令行导入订阅，直接运行 `cordtui` 在「配置」页导入订阅即可。
- **专为无头 Linux 设计**：脱离桌面与图形库依赖，后台由 `systemd` 托管 `cordd.service`，TUI 随时附着与退出不中断代理。
- **纯 Unix Socket 安全隔离**：`cordd` 通过私有 `core.sock` 与双向 HMAC 握手托管 `concord` 子进程，自动剥离外部 HTTP 控制器；客户端经 `/run/cordtui/ctl.sock`（`0660`，属组 `cordtui`）通信。
- **现代终端交互**：支持键盘快捷键、鼠标点击/滚轮与模糊搜索命令面板，1:1 复刻桌面代理客户端 6 大主页面（仪表盘、代理节点单击切换与并发测速、多订阅配置管理、请求分析与实时连接/DNS 流、24h 持久化流量统计、工具二级子页含资源/网络/DNS/日志/Tailscale/MITM/设置）。
- **低资源占用**：事件驱动差异渲染、按需流式订阅（退订自动 `$/cancel`）、异步并发测速。

## 快速开始

### 1. 一键安装（推荐）

安装脚本会自动识别架构（`x86_64` / `aarch64`）、安装并校验上游 `concord` 内核（自动兼容新旧 glibc 环境，必要时拉取独立 Alpine musl 运行库零污染运行）、安装 `cordtui` 与 `cordd`、创建 `cordtui` 系统用户/组与目录权限、自动将 `$SUDO_USER` 加入 `cordtui` 组，并安装且启用 `cordd.service`：

```bash
curl -fsSL https://raw.githubusercontent.com/Hero2633/cordtui/main/scripts/install.sh | sudo bash

# 或在已克隆仓库本地从源码构建安装
sudo ./scripts/install.sh --from-source
```

> 若通过 `sudo` 由非 root 用户安装，脚本会自动将该用户加入 `cordtui` 组，**重新登录 SSH（或执行 `newgrp cordtui`）** 后即可免 `sudo` 运行 `cordtui`；root 用户直接可用。

### 2. 启动使用

无需编辑任何配置文件：

```bash
cordtui
```

进入界面后：
1. 按 `3`（或点击侧边栏「配置」）导入你的订阅链接或本地 YAML 文件并激活；
2. （可选）按 `6` 进入「工具」设置订阅自动更新间隔（由 `cordd` 内置调度）。

首次尚未导入订阅时，仪表盘仅显示轻量提示，不会弹出阻断式窗口。

完整的安装选项、手动构建与 `musl` 静态编译、TUI 交互、CLI 子命令参考与 FAQ，请阅读 [**用户使用手册（docs/user-guide.md）**](docs/user-guide.md)。

## 升级与卸载

安装完成后，升级与卸载均直接通过 `cordtui` CLI 子命令完成：

```bash
# 一键升级 cordtui、cordd 与上游 concord 内核（校验 SHA256 后原子替换）
sudo cordtui upgrade
sudo cordtui upgrade --dry-run

# 安全卸载（默认保留配置目录与订阅数据）
sudo cordtui uninstall

# 彻底卸载（含配置目录、订阅数据与 cordtui 系统用户；非交互管道需加 --yes）
sudo cordtui uninstall --purge
```

更多选项与手动步骤见 [用户使用手册 · 升级与卸载指南](docs/user-guide.md#7-升级与卸载指南)。

## 文档索引

- [用户使用手册（安装 / 使用 / FAQ / 卸载）](docs/user-guide.md)
- [项目规划（Roadmap）](docs/roadmap.md)
- [架构设计（Architecture）](docs/architecture.md)
- [实现方案（Implementation）](docs/implementation.md)
- [Concord 原生 IPC 与 `ctl.sock` 协议速查手册](docs/concord-protocol.md)
- [快捷键与鼠标交互规范](docs/keybindings.md)
- [FlClash 功能与 UI 选项差距对照（Phase 4 队列）](docs/flclash-parity-gaps.md)
- [开发与 Agent 协作规范（AGENTS.md）](AGENTS.md)
- [贡献指南（CONTRIBUTING.md）](CONTRIBUTING.md)

## 开源协议与致谢

- 本项目遵循 [GNU General Public License v3.0 or later](LICENSE)。
- 第三方组件与上游致谢详见 [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md)。
