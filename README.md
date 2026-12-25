# cordtui

面向无头 Linux Server 的高性能终端代理客户端，基于 Rust (`ratatui`) 构建，用于驱动与控制 [Concord](https://github.com/concord-net/concord) 内核。

> **当前状态（路线 1 完成，T1~T11 全量验收通过）**：Phase 1（`v0.1.0` MVP）与 Phase 2（`v0.2.0` 多订阅管理、实时连接、规则/资源、命令面板与非交互 CLI）均已完成并通过实机端到端验收；后续按 [docs/roadmap.md](docs/roadmap.md) 规划 Phase 3（路线 2 常驻守护进程 `cordd` 与原生 JSON-RPC 2.0）。
>
> 本项目为独立开源项目，采用 **GPL-3.0-or-later** 协议发布，与 Concord 及 FlClash 官方无隶属关系。

## 特性目标

- **专为无头 Linux 设计**：脱离桌面与图形库依赖，后台由 `systemd` 托管内核，TUI 随时附着与退出不中断代理。
- **现代终端交互**：支持键盘快捷键、鼠标点击/滚轮与命令面板，复刻桌面代理客户端核心功能（概览、节点切换与并发测速、多订阅配置管理、实时连接、实时日志、参数热修改）。
- **低资源占用**：事件驱动差异渲染、按需流式订阅、异步并发测速。
- **平滑演进架构**：当前路线 1 直连本机 REST/WebSocket，通过 `CoreBackend` 抽象层隔离底层协议，后续可无痛演进至路线 2（常驻守护进程 `cordd` + Concord 原生 JSON-RPC 2.0），且对上游内核零侵入。

## 快速安装与上手

`cordtui` 负责控制面交互与多订阅配置管理，数据面由上游 [Concord](https://github.com/concord-net/concord/releases) 内核在后台独立运行（退出 TUI 或断开 SSH 不中断代理）。

```bash
# 1. 安装上游 concord 内核至 /usr/local/bin/concord 并验证
concord --version

# 2. 从源码构建并安装 cordtui（需 Rust >= 1.85；旧 glibc 服务器可使用 musl 静态构建）
cargo build --release -p cordtui-app
sudo install -m 0755 target/release/cordtui /usr/local/bin/cordtui

# 3. 准备 app.toml 后导入订阅、预校验并激活，随后启动后台 concord 与交互式 TUI
cordtui profile import-url my-sub "https://example.com/subscribe?token=<your-token>"
cordtui profile list
cordtui profile validate <profile-id>
cordtui profile activate <profile-id>
cordtui status
cordtui
```

完整的安装方式（含 `x86_64-unknown-linux-musl` 静态编译）、单用户与生产级 `systemd` 常驻部署、`app.toml` 全字段说明、TUI 交互与 CLI 子命令参考，请直接阅读 [**用户使用手册（docs/user-guide.md）**](docs/user-guide.md)。

## 卸载

如需彻底移除 `cordtui`、`systemd` 服务、配置及状态数据（区分系统级与单用户两种部署模式），请参阅 [用户使用手册 · 完整卸载指南](docs/user-guide.md#8-完整卸载指南)。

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
