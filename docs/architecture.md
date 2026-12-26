# 架构设计（Architecture）

## 1. 架构总览

`cordtui` 采用 **控制面与数据面分离、TUI 与内核进程解耦** 的单一守护进程架构：
1. 终端退出或 SSH 断线不中断代理服务；
2. 由常驻 `cordd.service` 统一托管上游 Concord 子进程、配置落盘、订阅定时更新与 24h 流量账本，消除多终端并发直写配置漂移；
3. 对上游 Concord 内核源码零修改，仅通过私有 Unix Socket + 原生 IPC / JSON-RPC 2.0 进程边界交互。

```mermaid
flowchart LR
    subgraph Terminal["终端会话 (多客户端并发)"]
        TUI["cordtui (ratatui + crossterm)"]
        DB["backend-daemon (DaemonBackend + DaemonProfileStore)"]
    end

    subgraph Daemon["systemd 常驻服务 (cordd.service)"]
        SRV["CtlServer (/run/cordtui/ctl.sock, 4B LE + CtlEnvelope)"]
        PS["profile-store (剥离外部控制器 + concord -t 校验)"]
        HUB["DaemonHub (seq 同步 + 按需流扇出 + 探针 + staging + 内置更新)"]
        LEDGER["PersistentLedger (24h 持久化 traffic_ledger.json)"]
        IPC["concord-ipc (concord-ipc/1 双向 HMAC + JSON-RPC 2.0)"]
    end

    subgraph Core["受托管上游只读子进程"]
        CORE["concord <core.sock> (stdin 传入 32-hex Token)"]
    end

    TUI <--> DB
    DB -- "Unix Socket (0660, 属组 cordtui)" --> SRV
    SRV <--> HUB
    HUB <--> PS
    HUB <--> LEDGER
    HUB <--> IPC
    IPC -- "Unix Socket (0700/0600) + 双向 HMAC" --> CORE
```

## 2. Cargo Workspace 分层与依赖规则（7-Crate 结构）

```text
crates/
├── domain/          # 领域模型 + CoreBackend / ProfileStore 端口 Trait + BackendCapabilities + daemon_proto（零网络/UI/文件系统 I/O）
├── concord-ipc/     # concord-ipc/1 双向 HMAC 握手、4B LE 帧、JSON-RPC 2.0、$/credit 背压流与子进程托管
├── cordd/           # 常驻守护进程（二进制名：cordd），托管 concord、24h TrafficLedger、内置订阅更新与 ctl.sock 服务
├── backend-daemon/  # Unix Socket 客户端对接 cordd ctl.sock（实现 CoreBackend + DaemonProfileStore）
├── profile-store/   # 多订阅存储、覆写合并、外部控制器剥离、concord -t 校验、原子落盘
├── tui/             # ratatui 渲染、TEA 状态机、HitMap 鼠标命中、6 大页面与命令面板（仅依赖 domain）
└── app/             # CLI 参数解析与后端依赖装配入口（二进制名：cordtui）
```

**强制依赖方向（与 `AGENTS.md` 依赖禁区矩阵一致）**：
- `domain` 与 `concord-ipc` 不依赖任何其他内部 crate。
- `tui` 只依赖 `domain`，绝对不直接依赖 `backend-daemon`、`concord-ipc` 或 `cordd`。
- `backend-daemon` 只依赖 `domain`；`cordd` 与 `backend-daemon` 经由 `domain::daemon_proto`（纯领域线协议结构 `CtlEnvelope` / `CtlRequest` / `CtlResponse` / `CtlStreamFrame`）解耦，避免反向依赖。
- `cordd` 仅依赖 `domain`、`concord-ipc`、`profile-store`。
- `app` 仅做 CLI 参数解析、连接 `cordd` 的 `ctl.sock` 并装配 `DaemonBackend` / `DaemonProfileStore` 注入 `tui`/CLI（不依赖 `concord-ipc`、`cordd` 或 `profile-store`）。

## 3. 核心抽象：`CoreBackend`、`daemon_proto` 与能力契约

所有内核与订阅控制操作均抽象为 `crates/domain` 中的端口契约：

- **统一领域模型**：`ProxyCatalog`、`ProxyGroup`、`ProxyNode`、`GeneralConfig`、`TrafficSample`、`MemorySample`、`ConnectionSnapshot`、`LogEntry`、`RuleItem`、`ProviderCatalog`、`CoreVersion`、`CoreRuntimeInfo`、`CaptureOverview`、`DnsQueryRecord`、`TrafficLedger` / `TrafficStatsReport`、`ExitIpInfo`、`ServiceProbeResult`、`TailnetStatus`、`MitmStatus`、`SystemProxyStatus`。
- **控制面纯领域协议（`domain::daemon_proto`）**：定义 `CTL_PROTOCOL_VERSION = 1`、`CtlEnvelope`、`CtlMessage`、`CtlRequest`、`CtlResponse`、`CtlStreamKind`、`CtlStreamEvent<T>`、`CtlStreamFrame` 与 `CtlError`，实现 `CoreBackend` 全部 unary 方法、`ProfileStore` 全部方法、按需流管理以及 `BackendError` / `StreamEvent<T>` 的无损双向序列化。
- **完整能力集（`BackendCapabilities`）**：
  - `supports_tun_toggle`：动态切换 TUN 开关
  - `supports_config_reload`：热重载配置文件
  - `supports_incremental_streams`：原生增量连接/事件流（`connection.watch` / `events.watch`）与抓包概览统计
  - `supports_dns_watch`：`dns.watch` 全流量实时 DNS 查询流与历史缓存
  - `supports_mitm`：工具 → MITM 抓包开关、CA 证书生成与 HTTP 交换记录
  - `supports_tailnet`：工具 → 核心 → Tailscale（`mesh.watch`、Peer 状态与 Exit Node 切换/清除）
  - `supports_persistent_traffic`：`cordd` 24h 持久化流量账本（跨重启恢复，日/周/月及三榜）
  - `supports_core_uptime`：`cordd` 托管记录的精确内核启动时间（`started_at_unix`）与运行时长
  - `supports_engine_control`：通过 `start_engine` / `stop_engine` 热启停核心引擎（仪表盘 `ON`/`OFF` 徽章按钮）

## 4. Concord 原生 IPC 协议边界依据

详细契约见 [docs/concord-protocol.md](concord-protocol.md)：
1. **双向 HMAC 握手与生命周期绑定**：`cordd` 监听私有 Unix Socket，启动 `concord <core.sock>` 并向 `stdin` 写入 32 字节小写十六进制 Token 后关闭 `stdin`；双方完成 `concord-ipc/1` 双向 HMAC-SHA256 握手后交换 4 字节小端长度前缀的 JSON-RPC 2.0 帧。
2. **背压与取消**：支持 `$/cancel` 取消请求/流与 `$/credit` 背压控制，`config.apply`（`whole` / `replay` / `fallback`）、`engine.start` / `engine.stop` 以及 `events.watch` + `config.general` 的单调 `seq` 四步同步。
3. **配置预校验**：`concord -t -c <file>` 可在不影响当前运行态的前提下校验 YAML，并输出结构化 JSON 告警（`warnings` / `error`）。

## 5. TUI 运行时与性能架构

```mermaid
flowchart TD
    IN["终端输入 (crossterm EventStream)"] --> LOOP
    TX["有界事件通道 (mpsc)"]
    NET["后台异步任务池 (Daemon 请求、并发测速、按需流订阅)"] --> TX
    TX --> LOOP["主循环 (AppState::reduce)"]
    LOOP -- "输入即时绘制，按变化类型合并后台事件" --> DRAW["ratatui 差异缓冲渲染 + 更新 HitMap"]
    DRAW --> TERM["终端输出 (仅写变化单元格)"]
```

关键性能设计：
- **零空转主循环**：使用 `tokio::select!` 等待事件通道和节流定时器；后台事件只在可见变化时申请绘制。无输入、无新数据时不触发渲染，空闲 CPU < 1%。
- **单向数据流（TEA / ELM 模式）**：键盘与鼠标命中事件统一映射为 `Action`，修改 `AppState` 或派发异步 `Effect`；后台任务完成后以 `BackendEvent` 回流更新 `AppState`。
- **并发限流**：批量延迟测试使用 `tokio::sync::Semaphore`（默认并发上限 16），结果逐条流式回填。
- **按需流管理（`StreamManager`）**：
  - 全局保持配置变更通知和流量样本，供跨端同步、侧栏及历史趋势使用。只在仪表盘订阅内存，策略组增量流仅在仪表盘与代理页订阅。
  - 仪表盘和请求页共享一个连接流订阅，切到其他页面立即取消。客户端仅在请求页订阅 DNS 流。守护进程独立维护账本和最近记录；
  - 日志流（默认 2000 条 `VecDeque`）仅在「工具 → 核心 → 日志」激活时订阅；`mesh.watch` 仅在「工具 → 核心 → Tailscale」激活时订阅。
- **虚拟滚动与缓存视图**：策略组和连接按源快照与筛选条件复用行号，源变化时作废。滚动时只构建可见行和命中区域。首次筛选和排序仍需遍历符合范围的数据集。

## 6. Linux Server 权限、部署路径与安全模型

- **单一系统级部署路径规范**：
  - 由 `packaging/systemd/cordd.service` 以专用低权限系统用户 `cordtui:cordtui` 运行。
  - 安装脚本创建并校准目录属主与 `setgid` 组写权限（`/etc/cordtui` 与 `/var/lib/cordtui`，权限 `2770`），同时 `systemd` unit 配置 `ConfigurationDirectoryMode=0770`、`StateDirectoryMode=0770`、`RuntimeDirectoryMode=0750`。
  - 通过 `sudo` 执行安装脚本时，自动将 `$SUDO_USER` 加入 `cordtui` 组（重新登录生效）；root 用户直接可用。
  - 所有订阅读写、配置 Staging 与内置定时更新均由 `cordd` 进程串行代理，彻底消除多终端并发直写磁盘导致的漂移。
- **最小权限运行**：`cordd.service` 仅授予 `AmbientCapabilities=CAP_NET_ADMIN CAP_NET_BIND_SERVICE`（以及 `CapabilityBoundingSet`）与 `NoNewPrivileges=true`，无需完整 `root`。
- **控制面安全**：
  - `profile-store` 自动剥离订阅与覆写中残留的外部 HTTP/TLS 控制器键，避免暴露额外端口。
  - 面向客户端的 `/run/cordtui/ctl.sock` 权限 `0660`（仅 `cordtui` 属组成员可连）；面向内核的 `<state_dir>/ipc/core.sock` 置于 `0700` 目录且权限 `0600`，握手使用单次随机 32-hex Token 双向 HMAC-SHA256 认证。
- **`cordd` 配置 Staging 安全模型（`/var/lib/cordtui/runtime/active.yaml`）**：
  - 上游 Concord 原生 IPC 要求 `config.apply(whole)` 传入的路径严格位于 `core.init` 指定的 `home`（即 `state_dir`）目录内。
  - `DaemonHub::stage_config_into_state_dir` 通过 `symlink_metadata` 拒绝符号链接与非常规文件，读取规范化源文件内容并原子写入 `<state_dir>/runtime/active.yaml`（权限 `0640`），再向内核下发 `config.apply(whole)`。
- **路径与原子落盘安全**：配置、`cordd-settings.json` 与 `traffic_ledger.json` 写入均拒绝跟随符号链接，统一采用同目录临时文件 → `sync_all` → 权限收紧 → 原子 `rename` 模式，避免跨文件系统移动失败或半写文件损坏。

## 配置提交与故障恢复

守护进程是共享配置的唯一写入者。网络下载在写锁外完成，提交时再核对订阅标识、来源与激活状态。配置读锁隔离写入中间值。涉及多个文件的操作使用状态目录的私有写前日志，检查内核状态后删除日志。只有持有该目录实例锁的进程才能在启动时恢复。连接断开后，服务端完成已接收的操作，其他客户端按变更事件拉取新状态。

偏好与 Linux 系统代理文件由应用层处理。偏好按当前用户和字段合并，系统代理按用户或系统作用域写入，客户端之间只发送失效通知。具体文件、继承规则和测试边界见[持久化矩阵](persistence.md)。

## 本地配置与远程来源

`cordd` 让手动、批量和定时下载共用更新流程。下载时允许配置写入。提交每份远程来源后，按最新关联表收集依赖方，逐个本地目标执行独立事务。非激活配置同样校验，不切换内核。同步仅使用状态目录内的托管源，原始导入路径不保存。来源只允许是远程订阅，禁止自引用或级联。[同步规则](node-sync.md)与[控制面契约](concord-protocol.md)描述了数据和失败边界。
