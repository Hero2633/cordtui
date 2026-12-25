# Changelog

本项目变更记录遵循 [Keep a Changelog](https://keepachangelog.com/zh-CN/1.1.0/) 规范，版本号遵循 [语义化版本（SemVer）](https://semver.org/lang/zh-CN/)。

## [Unreleased]

### Added

#### Phase 3 — 路线 2 原生守护进程演进（`T12` ~ `T14`）
- **新增 `crates/concord-ipc`（`T12`）**：实现上游 Concord 原生 IPC 协议客户端（`PROTOCOL_VERSION = 1`），涵盖 `concord-ipc/1` 双向 HMAC-SHA256 握手、4 字节小端长度前缀帧、JSON-RPC 2.0 并发多路复用、`$/cancel` 取消、`$/credit` 背压流、44 个核心方法双版本兼容 DTO（同时兼容 `v0.1.1+3` 与上游 `main`）、`ConcordProcess` 子进程托管及基于上游 `schema/api.json` 的契约测试。
- **新增 `crates/cordd`（`T13`）**：路线 2 常驻守护进程（二进制名 `cordd`），托管 `concord` 子进程与崩溃退避自动重启（稳定运行后重置退避，重启优先 `config.apply(source: replay)` 快速恢复）；实现 `events.watch` + `config.general` 单调 `seq` 四步同步与 `Resync` 自愈、引用计数按需流扇出、24h 持久化流量账本 `PersistentLedger`（每 30 秒脏写及退出前原子落盘至 `traffic_ledger.json`）、统一出口/服务探针调度、外部配置安全 Staging（防符号链接读取并原子同步至 `<state_dir>/runtime/active.yaml`，权限 `0640`）、可选定时订阅更新与多客户端 `/run/cordtui/ctl.sock` 控制面服务器（4B LE + `CtlEnvelope`）。
- **新增 `crates/backend-daemon` 与 `domain::daemon_proto`（`T14`）**：在 `crates/domain` 定义纯领域控制面协议 `CtlEnvelope` 与完整 `BackendCapabilities`（新增 `supports_persistent_traffic`、`supports_core_uptime`、`supports_engine_control`）；`crates/backend-daemon` 实现 `DaemonBackend`（`CoreBackend`）与 `DaemonProfileStore`（远程 `ProfileStore` 代理），支持断线指数退避重连与取消即释放。
- **宿主模式外部控制器剥离**：`crates/profile-store` 新增 `ControllerLockMode::StripExternalController`，路线 2 自动剥离远端订阅与覆写中残留的外部 HTTP/TLS 控制器键，实现纯 Unix Socket 隔离。
- **TUI 6 大主页面路线 2 能力全量解锁**：
  - 仪表盘：展示 `cordd` 上报的精确内核运行时长与引擎异常摘要；将状态卡右侧 `ON`/`OFF` 纯色块按钮（`MouseTarget::OverviewToggleEngine`）绑定至核心引擎 `start_engine` / `stop_engine` 热启停（路线 1 独立模式给出引导提示）。
  - 代理：按需订阅 `proxy.watch` 实时同步外部策略组变更。
  - 请求：开启 `dns.watch` 全流量实时 DNS 查询流与历史加载，补齐抓包概览计数。
  - 流量统计：读取 `cordd` 24h 持久化流量账本（跨重启恢复），标题栏明确区分 `24h 持久化` 与 `附着采样` 徽章。
  - 工具 → 核心 → Tailscale：接入 `mesh.watch` 展示节点/Peer 状态，支持点击或键盘切换/清除 Exit Node。
  - 工具 → MITM：支持开关 HTTPS 抓包、生成 CA 证书与查看近期 HTTP 交换记录。
- **双模式装配、打包与一键部署**：
  - `crates/app` 支持 `[backend].mode = "daemon"`、`--backend-mode`、`--socket`（`CORDTUI_SOCKET`）及按部署模式自动推导默认 `ctl.sock` 路径。
  - 新增 `packaging/systemd/cordd.service`（与 `concord.service` 互斥，最小权限 `CAP_NET_ADMIN CAP_NET_BIND_SERVICE`、`NoNewPrivileges=true`、`RuntimeDirectoryMode=0750`）。
  - `scripts/install.sh` 新增 `--backend <rest|daemon>` 与 `--cordd-bin <path>`，支持一键部署路线 2。
  - `.github/workflows/release.yml` 升级为 `cargo zigbuild` 4 目标（`x86_64`/`aarch64` × `gnu`/`musl`）同时构建并打包 `cordtui` 与 `cordd` 双产物；`cordtui upgrade` / `uninstall` 同步支持 `cordd` 与 `cordd.service`。

#### Phase 1 ~ 2.6 — 路线 1 完整闭环与 FlClash 1:1 界面体验（`T1` ~ `T11`、`UI-1` ~ `UI-4`、`FL-1` ~ `FL-4`）
- 完成 `domain`、`backend-rest`、`profile-store`、`tui`、`app` 路线 1 全栈实现，交付 FlClash 1:1 六大主页面（仪表盘 / 代理 / 配置 / 请求 / 流量统计 / 工具）、暖碳黑 + 琥珀橙无硬边框主题、纯单宽零错位图标体系、中英双语热切换、键盘/鼠标全对等交互与模糊搜索命令面板。
- 交付非交互 CLI 子命令：`status`、`mode`、`switch`、`tun`、`sysproxy`、`proxy-env`、`profile`（`list`/`import-url`/`import-file`/`update`/`validate`/`activate`/`reload`/`delete`）、`upgrade` 与 `uninstall`。
- 交付 `scripts/install.sh`（自动识别新旧 glibc，必要时拉取独立 Alpine musl 运行库零污染运行上游 `concord`）、`packaging/systemd/{concord.service,cordtui-update.service,cordtui-update.timer}` 及 GitHub Actions CI / Release 工作流。

### Changed
- **底栏提示体验优化**：移除系统代理状态异步刷新时触发的冗长底栏横幅提示，保持底栏聚焦关键操作反馈与当前页快捷键提示。
- **Workspace 成员扩展**：Cargo Workspace 扩展为完整 8 个 crate（`domain`、`concord-ipc`、`cordd`、`backend-rest`、`backend-daemon`、`profile-store`、`tui`、`app`）。
