# 架构设计（Architecture）

## 1. 架构总览与双模式并存架构

`cordtui` 采用 **控制面与数据面分离、TUI 与后端协议解耦** 的分层架构，目前**路线 1（独立 REST/WS 模式）与路线 2（`cordd` 原生 IPC 守护进程模式）均已正式交付并可无缝切换**：
1. 终端退出或 SSH 断线不中断代理服务；
2. 同一套 TUI 与 CLI 经由 `CoreBackend` / `ProfileStore` 端口抽象和 `BackendCapabilities` 能力协商，按后端模式动态启用高级视图；
3. 对上游 Concord 内核源码零修改，仅通过进程边界交互。

### 路线 1（独立模式，默认向后兼容）：`concord run` 常驻 + `cordtui` 直连本机 REST/WS

```mermaid
flowchart LR
    subgraph Terminal["终端会话 (SSH，随时启停)"]
        TUI["cordtui (ratatui + crossterm)"]
        PS["profile-store (Enforce 模式: 订阅/覆写/concord -t 校验)"]
        RB["backend-rest (实现 domain::CoreBackend: HTTP + WebSocket)"]
    end

    subgraph Systemd["systemd 常驻服务 (concord.service)"]
        CORE["concord run -c active.yaml -d <state_dir>"]
        CTRL["External Controller (127.0.0.1:9090)"]
        ENG["Concord Engine (Inbound / TUN / Rules / DNS)"]
    end

    TUI -- "通过 domain::ProfileStore 生成 ConfigReloadSource" --> PS
    TUI -- "通过 domain::CoreBackend 调控制与热重载" --> RB
    RB -- "REST / WebSocket (含 PUT /configs)" --> CTRL
    CTRL <--> ENG
```

### 路线 2（守护进程模式，推荐）：`cordd` 常驻 + Concord 原生 IPC / JSON-RPC 2.0

```mermaid
flowchart LR
    subgraph Terminal["终端会话 (多客户端并发)"]
        TUI["cordtui (复用同一套 UI 与 CLI)"]
        DB["backend-daemon (DaemonBackend + DaemonProfileStore)"]
    end

    subgraph Daemon["systemd 常驻服务 (cordd.service)"]
        SRV["CtlServer (/run/cordtui/ctl.sock, 4B LE + CtlEnvelope)"]
        PS["profile-store (StripExternalController 剥离外部控制器)"]
        HUB["DaemonHub (seq 同步 + 按需流扇出 + 探针 + staging)"]
        LEDGER["PersistentLedger (24h 持久化 traffic_ledger.json)"]
        IPC["concord-ipc (concord-ipc/1 双向 HMAC + JSON-RPC 2.0)"]
    end

    subgraph Core["受托管上游只读子进程"]
        CORE["concord <core.sock> (stdin 传入 32-hex Token)"]
    end

    TUI <--> DB
    DB -- "Unix Socket (0660)" --> SRV
    SRV <--> HUB
    HUB <--> PS
    HUB <--> LEDGER
    HUB <--> IPC
    IPC -- "Unix Socket (0700/0600) + 双向 HMAC" --> CORE
```

## 2. Cargo Workspace 分层与依赖规则（8-Crate 实际结构）

```text
crates/
├── domain/          # 领域模型 + CoreBackend / ProfileStore 端口 Trait + BackendCapabilities + daemon_proto（零网络/UI/文件系统 I/O）
├── concord-ipc/     # 路线 2：concord-ipc/1 双向 HMAC 握手、4B LE 帧、JSON-RPC 2.0、$/credit 背压流与子进程托管
├── cordd/           # 路线 2：常驻守护进程（二进制名：cordd），托管 concord、24h TrafficLedger 与 ctl.sock 服务
├── backend-rest/    # 路线 1：HTTP/WS 对接 concord external-controller（实现 CoreBackend）
├── backend-daemon/  # 路线 2：Unix Socket 客户端对接 cordd ctl.sock（实现 CoreBackend + DaemonProfileStore）
├── profile-store/   # 多订阅存储、覆写合并、ControllerLockMode 锁定/剥离、concord -t 校验、原子落盘
├── tui/             # ratatui 渲染、TEA 状态机、HitMap 鼠标命中、6 大页面与命令面板（仅依赖 domain）
└── app/             # CLI 参数解析、app.toml 配置加载、双后端依赖装配与 upgrade/uninstall/sysproxy（二进制名：cordtui）
```

**强制依赖方向（与 `AGENTS.md` 依赖禁区矩阵一致）**：
- `domain` 与 `concord-ipc` 不依赖任何其他内部 crate。
- `tui` 只依赖 `domain`，绝对不直接依赖 `backend-rest`、`backend-daemon`、`concord-ipc` 或 `cordd`。
- `backend-rest` 与 `backend-daemon` 只依赖 `domain`；其中 `cordd` 与 `backend-daemon` 经由 `domain::daemon_proto`（纯领域线协议结构 `CtlEnvelope` / `CtlRequest` / `CtlResponse` / `CtlStreamFrame`）解耦，避免反向依赖。
- `cordd` 仅依赖 `domain`、`concord-ipc`、`profile-store`。
- `app` 是唯一负责解析 `backend.mode`（`rest` / `daemon`）并装配具体 `CoreBackend` 与 `ProfileStore` 实现注入 `tui`/CLI 的入口层。

## 3. 核心抽象：`CoreBackend`、`daemon_proto` 与能力协商

所有内核与订阅控制操作均抽象为 `crates/domain` 中的端口契约：

- **统一领域模型**：`ProxyCatalog`、`ProxyGroup`、`ProxyNode`、`GeneralConfig`、`TrafficSample`、`MemorySample`、`ConnectionSnapshot`、`LogEntry`、`RuleItem`、`ProviderCatalog`、`CoreVersion`、`CoreRuntimeInfo`、`CaptureOverview`、`DnsQueryRecord`、`TrafficLedger` / `TrafficStatsReport`、`ExitIpInfo`、`ServiceProbeResult`、`TailnetStatus`、`MitmStatus`、`SystemProxyStatus`。
- **控制面纯领域协议（`domain::daemon_proto`）**：定义 `CTL_PROTOCOL_VERSION = 1`、`CtlEnvelope`、`CtlMessage`、`CtlRequest`、`CtlResponse`、`CtlStreamKind`、`CtlStreamEvent<T>`、`CtlStreamFrame` 与 `CtlError`，实现 `CoreBackend` 全部 unary 方法、`ProfileStore` 全部方法、按需流管理以及 `BackendError` / `StreamEvent<T>` 的无损双向序列化。
- **能力标志（`BackendCapabilities`，见 `crates/domain/src/backend.rs`）**：

| 能力位 | 路线 1（`rest_standalone()`） | 路线 2（`daemon_native()`） | 用途 |
| :--- | :---: | :---: | :--- |
| `supports_tun_toggle` | `true` | `true` | 动态切换 TUN 开关 |
| `supports_config_reload` | `true` | `true` | 热重载配置文件 |
| `supports_incremental_streams` | `false` | `true` | 原生增量连接/事件流（`connection.watch` / `events.watch`）与抓包概览统计 |
| `supports_dns_watch` | `false` | `true` | `dns.watch` 全流量实时 DNS 查询流与历史缓存 |
| `supports_mitm` | `false` | `true` | 工具 → MITM 抓包开关、CA 证书生成与 HTTP 交换记录 |
| `supports_tailnet` | `false` | `true` | 工具 → 核心 → Tailscale（`mesh.watch`、Peer 状态与 Exit Node 切换/清除） |
| `supports_persistent_traffic` | `false` | `true` | `cordd` 24h 持久化流量账本（跨重启恢复，日/周/月及三榜） |
| `supports_core_uptime` | `false` | `true` | `cordd` 托管记录的精确内核启动时间（`started_at_unix`）与运行时长 |
| `supports_engine_control` | `false` | `true` | 通过 `start_engine` / `stop_engine` 热启停核心引擎（仪表盘 `ON`/`OFF` 徽章按钮） |

UI 仅读取 `CoreBackend::capabilities()` 动态启用高级页面/控件或在路线 1 优雅展示降级口径，不硬编码后端类型。

## 4. Concord 协议边界依据

本架构严格基于上游 Concord 源码行为设计（详细契约见 [docs/concord-protocol.md](concord-protocol.md)）：
1. **REST/WS 控制器同源（路线 1）**：Concord 的 `concord-controller` 所有路由直接调用与原生宿主一致的 `concord_api::Control`，单实例支持最多 256 个并发连接，支持多客户端同时附着与断开。
2. **独立模式热改能力（路线 1）**：在 `concord run` 下，`PATCH /configs` 支持动态修改 `mode`、`log-level`、`ipv6`、`allow-lan`、`mixed-port`、`tcp-concurrent`、`find-process-mode` 以及 `tun`（`enable`、`device`、`auto-route`）；`PUT /configs` 支持无中断热重载新配置文件。
3. **流式推送特征**：路线 1 中 `/traffic`、`/memory`、`/connections` 默认 1 秒周期推送且 `/connections` 每帧全量推送；因此客户端严格按需开启高开销流。
4. **配置预校验**：`concord -t -c <file>` 可在不影响当前运行态的前提下校验 YAML，并输出结构化 JSON 告警（`warnings` / `error`）。
5. **原生 IPC 契约（路线 2，已落地）**：`cordd` 监听私有 Unix Socket，启动 `concord <core.sock>` 并向 `stdin` 写入 32 字节小写十六进制 Token 后关闭 `stdin`；双方完成 `concord-ipc/1` 双向 HMAC-SHA256 握手后交换 4 字节小端长度前缀的 JSON-RPC 2.0 帧，支持 `$/cancel` 取消、`$/credit` 背压流、`config.apply`（`whole` / `replay` / `fallback`）、`engine.start` / `engine.stop` 与 `events.watch` + `config.general` 的单调 `seq` 四步同步。

## 5. TUI 运行时与性能架构

```mermaid
flowchart TD
    IN["终端输入任务 (crossterm EventStream: 键盘/鼠标/Resize)"] --> TX["有界事件通道 (mpsc)"]
    NET["后台异步任务池 (REST / Daemon 请求、并发测速、按需流订阅)"] --> TX
    TX --> LOOP["主循环 (AppState::reduce)"]
    LOOP -- "标记 dirty (合并节流 50ms)" --> DRAW["ratatui 差异缓冲渲染 + 更新 HitMap"]
    DRAW --> TERM["终端输出 (仅写变化单元格)"]
```

关键性能设计：
- **零空转主循环**：使用 `tokio::select!` 等待事件通道和节流定时器；无输入、无新数据时不触发渲染，空闲 CPU < 1%。
- **单向数据流（TEA / ELM 模式）**：键盘与鼠标命中事件统一映射为 `Action`，修改 `AppState` 或派发异步 `Effect`；后台任务完成后以 `BackendEvent` 回流更新 `AppState`。
- **并发限流**：批量延迟测试使用 `tokio::sync::Semaphore`（默认并发上限 16），结果逐条流式回填。
- **按需流管理（`StreamManager`）**：
  - 全局仅保持轻量 `/traffic` 与 `/memory` 流（路线 2 同时按能力位订阅 `proxy.watch` 实时同步策略组变更）；
  - 仅在停留在「请求（Requests）」或「流量统计（Traffic，路线 1 附着采样模式）」时开启连接流，切离立即取消 `CancellationToken`；路线 2 下在「请求」页按需订阅 `dns.watch`，在「工具 → 核心 → 日志」按需订阅日志流（默认 2000 条 `VecDeque`），在「工具 → 核心 → Tailscale」按需订阅 `mesh.watch`。
- **虚拟滚动与缓存视图**：过滤和排序结果缓存在页面状态中，仅在筛选词变化或底层数据版本递增时重算；`ratatui` 仅绘制当前可见视口行。

## 6. Linux Server 权限、部署路径与安全模型

- **双模式部署路径规范（消除 TUI 写入与内核读取路径分裂）**：
  - **用户级部署（单用户调试）**：`config_dir` 与 `state_dir` 统一位于 `$XDG_CONFIG_HOME/cordtui/`（默认 `$HOME/.config/cordtui/`，权限 `0700`），运行配置位于 `$XDG_CONFIG_HOME/cordtui/runtime/active.yaml`；路线 2 控制 Socket 默认优先 `$XDG_RUNTIME_DIR/cordtui/ctl.sock`，回退 `<config_dir>/ctl.sock`。
  - **系统级部署（`packaging/systemd/concord.service` 或 `packaging/systemd/cordd.service`）**：以专用低权限系统用户 `cordtui:cordtui` 运行，安装时初始化目录属主与 `setgid` 组写权限（`chown -R cordtui:cordtui /etc/cordtui /var/lib/cordtui && chmod 2770 /etc/cordtui /var/lib/cordtui`），`systemd` unit 同步配置 `ConfigurationDirectoryMode=0770`、`StateDirectoryMode=0770`。
    - 路线 1（`concord.service`）：加入 `cordtui` 组的运维用户及 `cordtui-update.service` 均可原子写入 `/etc/cordtui/active.yaml`；未加入 `cordtui` 组但持有控制器 `secret` 的临时会话可通过 `ConfigReloadSource::Payload`（`PUT /configs`）临时热重载（遇 `SIGHUP` 或服务重启回读 `/etc/cordtui/active.yaml`）。
    - 路线 2（`cordd.service`）：与 `concord.service` 通过 `Conflicts=concord.service` 互斥，避免同时拉起两个内核实例；配置 `RuntimeDirectory=cordtui`（`RuntimeDirectoryMode=0750`）、`NoNewPrivileges=true`，启动命令为 `/usr/local/bin/cordd --config-dir /etc/cordtui --state-dir /var/lib/cordtui --socket /run/cordtui/ctl.sock`。所有订阅读写由 `cordd` 进程经 `DaemonProfileStore` 串行代理，彻底消除多终端并发直写磁盘导致的漂移。
- **最小权限运行**：`concord.service` 与 `cordd.service` 均仅授予 `AmbientCapabilities=CAP_NET_ADMIN CAP_NET_BIND_SERVICE`（以及 `CapabilityBoundingSet`），无需完整 `root` 或桌面 `pkexec`/`sudo` Helper。
- **控制面安全**：
  - 路线 1 中 `external-controller` 默认仅绑定 `127.0.0.1:<port>`，且强制锁定随机生成的非空 `secret`（`ControllerLockMode::Enforce`，配置文件权限 `0600`/`0640`）。
  - 路线 2 中 `profile-store` 以 `ControllerLockMode::StripExternalController` 自动剥离订阅与覆写中残留的外部 HTTP/TLS 控制器键，避免暴露额外端口；面向客户端的 `/run/cordtui/ctl.sock` 权限 `0660`（仅 `cordtui` 属组成员可连），面向内核的 `<state_dir>/ipc/core.sock` 置于 `0700` 目录且权限 `0600`，握手使用单次随机 32-hex Token 双向 HMAC-SHA256 认证。
- **`cordd` 配置 Staging 安全模型（`/var/lib/cordtui/runtime/active.yaml`）**：
  - 上游 Concord 原生 IPC 要求 `config.apply(whole)` 传入的路径严格位于 `core.init` 指定的 `home`（即 `state_dir`）目录内。
  - 当系统级 `active.yaml` 位于 `/etc/cordtui/active.yaml`（处于 `state_dir = /var/lib/cordtui` 外部）时，`DaemonHub::stage_config_into_state_dir` 通过 `symlink_metadata` 拒绝符号链接与非常规文件，读取规范化源文件内容并原子写入 `<state_dir>/runtime/active.yaml`（系统级即 `/var/lib/cordtui/runtime/active.yaml`，权限 `0640`），再向内核下发 `config.apply(whole)`（且仅在 `core.hello` 声明 `checksProfileSha256 == true` 时附带 `sha256` 摘要，双向兼容不同上游版本）。
- **路径与原子落盘安全**：配置与 `traffic_ledger.json` 写入均拒绝跟随符号链接，统一采用同目录临时文件 → `sync_all` → 权限收紧 → 原子 `rename` 模式，避免跨文件系统移动失败或半写文件损坏。
