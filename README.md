# cordtui

面向无头 Linux Server 的高性能终端代理客户端，基于 Rust (`ratatui`) 构建，用于驱动与控制 [Concord](https://github.com/concord-net/concord) 内核。

> **当前状态（路线 1 全面完成：T1~T11 + Phase 2.5/2.6 FlClash 六大页面 1:1 对齐与零错位图标重塑全部真机验收通过）**：已交付无硬边框暖碳黑 + 琥珀橙 FlClash 六大主页面（仪表盘 / 代理 / 配置 / 请求 / 流量统计 / 工具）、纯单宽零错位图标体系、中英双语热切换、出口 IP/国旗与 2×2 服务探针、真实 DNS 查询与热点主机、日/周/月流量统计、多订阅管理、非交互 CLI、一键安装脚本以及内置 `upgrade` / `uninstall` 自管理子命令；路线 1 协议受限项见 [docs/route1-gaps.md](docs/route1-gaps.md)，后续按 [docs/roadmap.md](docs/roadmap.md) 推进 Phase 3（路线 2 `cordd` 与原生 JSON-RPC 2.0）。
>
> 本项目为独立开源项目，采用 **GPL-3.0-or-later** 协议发布，与 Concord 及 FlClash 官方无隶属关系。

## 特性目标

- **专为无头 Linux 设计**：脱离桌面与图形库依赖，后台由 `systemd` 托管内核，TUI 随时附着与退出不中断代理。
- **现代终端交互**：支持键盘快捷键、鼠标点击/滚轮与命令面板，复刻桌面代理客户端核心功能（概览、节点切换与并发测速、多订阅配置管理、实时连接、实时日志、参数热修改）。
- **低资源占用**：事件驱动差异渲染、按需流式订阅、异步并发测速。
- **平滑演进架构**：当前路线 1 直连本机 REST/WebSocket，通过 `CoreBackend` 抽象层隔离底层协议，后续可无痛演进至路线 2（常驻守护进程 `cordd` + Concord 原生 JSON-RPC 2.0），且对上游内核零侵入。

## 快速安装与上手

`cordtui` 负责控制面交互与多订阅配置管理，数据面由上游 [Concord](https://github.com/concord-net/concord/releases) 内核在后台独立运行（退出 TUI 或断开 SSH 不中断代理）。

### 一键安装（推荐）

一键脚本会自动识别架构（`x86_64` / `aarch64`）、安装并校验上游 `concord` 内核（自动兼容新旧 glibc 环境，必要时拉取独立 Alpine musl 运行库零污染运行）、安装 `cordtui`、生成随机 `secret` 与安全默认配置（幂等不覆盖已有配置）并安装 `systemd` 服务单元：

```bash
# 系统级一键安装（推荐无头 Linux Server，包含 systemd 服务）
curl -fsSL https://raw.githubusercontent.com/Hero2633/cordtui/main/scripts/install.sh | sudo bash

# 或在已克隆的仓库本地执行（离线/未发版环境可附加 --from-source）
sudo ./scripts/install.sh
sudo ./scripts/install.sh --from-source

# 单用户模式安装（无需 root，安装至 $HOME/.local/bin 与 $XDG_CONFIG_HOME/cordtui）
curl -fsSL https://raw.githubusercontent.com/Hero2633/cordtui/main/scripts/install.sh | bash -s -- --mode user
```

安装完成后，只需 3 步即可开始使用（以系统级 `systemd` 模式为例）：

```bash
# 1. 导入订阅
sudo -u cordtui /usr/local/bin/cordtui --config /etc/cordtui/app.toml \
  profile import-url my-sub "https://example.com/subscribe?token=<your-token>"

# 2. 查看 ID 并激活配置（生成 /etc/cordtui/active.yaml）
sudo -u cordtui /usr/local/bin/cordtui --config /etc/cordtui/app.toml profile list
sudo -u cordtui /usr/local/bin/cordtui --config /etc/cordtui/app.toml profile activate <profile-id> || true

# 3. 启动后台 concord 服务并进入交互式 TUI
sudo systemctl enable --now concord.service
cordtui
```

完整的安装方式（含一键脚本全部参数、手动构建与 `musl` 静态编译）、单用户与生产级 `systemd` 常驻部署、`app.toml` 全字段说明、TUI 交互与 CLI 子命令参考，请直接阅读 [**用户使用手册（docs/user-guide.md）**](docs/user-guide.md)。

## 升级与卸载

用户只需获取 `install.sh` 完成首次安装，后续的**升级与卸载均直接通过 `cordtui` CLI 子命令完成**，无需额外脚本：

```bash
# 一键升级 cordtui 本体与上游 concord 内核（校验 SHA256 后原子替换）
sudo cordtui upgrade          # 系统级部署
cordtui upgrade               # 单用户部署
cordtui upgrade --dry-run     # 演练检查升级计划，不修改文件

# 安全卸载（默认保留配置目录与订阅数据，防止误删）
sudo cordtui uninstall        # 系统级部署
cordtui uninstall             # 单用户部署

# 彻底卸载（含配置目录、订阅数据与 cordtui 系统用户；非交互管道需加 --yes）
sudo cordtui uninstall --purge
```

更多选项（`--cordtui-only`、`--concord-only`、`--version`、`--mode user`、`--keep-concord`、`--dry-run`）与手动步骤，请参阅 [用户使用手册 · 升级与卸载指南](docs/user-guide.md#8-升级与卸载指南)。

## 文档索引

- [用户使用手册（安装 / 使用 / 卸载）](docs/user-guide.md)
- [项目规划（Roadmap）](docs/roadmap.md)
- [架构设计（Architecture）](docs/architecture.md)
- [实现方案（Implementation）](docs/implementation.md)
- [Concord 协议速查手册](docs/concord-protocol.md)
- [快捷键与鼠标交互规范](docs/keybindings.md)
- [开发与 Agent 协作规范（AGENTS.md）](AGENTS.md)
- [贡献指南（CONTRIBUTING.md）](CONTRIBUTING.md)

## 开源协议与致谢

- 本项目遵循 [GNU General Public License v3.0 or later](LICENSE)。
- 第三方组件与上游致谢详见 [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md)。
