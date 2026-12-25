# 架构设计（Architecture）

## 1. 架构总览与两条路线演进

`cordtui` 采用 **控制面与数据面分离、TUI 与后端协议解耦** 的分层架构，确保：
1. 终端退出或 SSH 断线不中断代理服务；
2. 先以最低复杂度落地路线 1，后续无需重写 UI 即可演进到路线 2；
3. 对上游 Concord 内核源码零修改。

### 路线 1（当前主线）：`concord run` 常驻 + `cordtui` 直连本机 REST/WS

```mermaid
flowchart LR
    subgraph Terminal["终端会话 (SSH，随时启停)"]
        TUI["cordtui (ratatui + crossterm)"]
        PS["profile-store (实现 domain::ProfileStore: 订阅/覆写/concord -t 校验)"]
        RB["backend-rest (实现 domain::CoreBackend: HTTP + WebSocket)"]
    end

    subgraph Systemd["systemd 常驻服务"]
        CORE["concord run -c active.yaml -d <state_dir>"]
        CTRL["External Controller (127.0.0.1:9090)"]
        ENG["Concord Engine (Inbound / TUN / Rules / DNS)"]
    end

    TUI -- "通过 domain::ProfileStore 生成 ConfigReloadSource" --> PS
    TUI -- "通过 domain::CoreBackend 调控制与热重载" --> RB
    RB -- "REST / WebSocket (含 PUT /configs)" --> CTRL
    CTRL <--> ENG
```

### 路线 2（演进目标）：`cordd` 守护进程 + Concord 原生 IPC / JSON-RPC 2.0

```mermaid
flowchart LR
    subgraph Terminal["终端会话 (多客户端并发)"]
        TUI["cordtui (复用同一套 UI)"]
        DB["backend-daemon (Unix Socket Client)"]
    end

    subgraph Daemon["systemd 常驻: cordd"]
        SRV["Control Socket (/run/cordtui/ctl.sock)"]
        PS["profile-store (原样迁入)"]
        HUB["State Hub (seq 同步 + 按需流扇出)"]
        IPC["concord-ipc (concord-ipc/1 + JSON-RPC 2.0)"]
    end

    subgraph Core["上游只读子进程"]
        CORE["concord <core.sock> (stdin 传入 32-hex Token)"]
    end

    TUI <--> DB
    DB <--> SRV
    SRV <--> PS
    SRV <--> HUB
    HUB <--> IPC
    IPC -- "Unix Socket + 双向 HMAC" --> CORE
```

## 2. Cargo Workspace 分层与依赖规则

```text
crates/
├── domain/          # 领域模型 + CoreBackend / ProfileStore 端口 Trait + Capabilities（无网络、无 UI 依赖）
├── backend-rest/    # 路线 1 后端实现（依赖 domain）
├── profile-store/   # 订阅、覆写、配置落盘与校验，实现 domain::ProfileStore（依赖 domain）
├── tui/             # ratatui 界面、状态机、鼠标命中与快捷键（仅依赖 domain，通过 app 注入端口实现）
├── app/             # 二进制入口、CLI 参数解析、装配 backend / profile-store 与 tui
└── [预留路线 2]
    ├── concord-ipc/     # Concord 原生 IPC 握手与 JSON-RPC 2.0 客户端
    ├── cordd/           # 常驻守护进程
    └── backend-daemon/  # 路线 2 CoreBackend 实现
```

**强制依赖方向**：
- `tui` 只依赖 `domain`，绝对不直接依赖 `backend-rest` 或 `backend-daemon`。
- `backend-rest` 只依赖 `domain`，将外部 REST/WS 报文转换为 `domain` 类型后返回。
- `app` 是唯一负责组装具体后端实现并注入 `tui` 的装配层。

## 3. 核心抽象：`CoreBackend` 与能力协商

为了保证路线 1 到路线 2 平滑迁移，所有内核操作抽象为统一 Trait：

- **统一领域模型**：`ProxyGroup`、`ProxyNode`、`GeneralConfig`、`TrafficSample`、`MemorySample`、`ConnectionSnapshot`、`LogEntry`、`RuleItem`、`ProviderItem`、`CoreVersion`。
- **能力标志（`BackendCapabilities`）**：
  - `supports_tun_toggle: bool`（路线 1 独立模式下为 `true`）
  - `supports_config_reload: bool`（路线 1 独立模式下为 `true`）
  - `supports_incremental_streams: bool`（路线 1 为 `false`，路线 2 为 `true`）
  - `supports_mitm: bool` / `supports_tailnet: bool`（路线 1 为 `false`，路线 2 为 `true`）
- UI 根据 `BackendCapabilities` 动态启用或隐藏高级页面/操作，避免硬编码后端差异。

## 4. Concord 协议边界依据

本架构严格基于上游 Concord 源码行为设计：
1. **REST/WS 控制器同源**：Concord 的 `concord-controller` 所有路由直接调用与原生宿主一致的 `concord_api::Control`，单实例支持最多 256 个并发连接，支持多客户端同时附着与断开。
2. **独立模式热改能力**：在 `concord run`（非宿主接管模式）下，`PATCH /configs` 支持动态修改 `mode`、`log-level`、`ipv6`、`allow-lan`、`mixed-port`、`tcp-concurrent`、`find-process-mode` 以及 `tun`（`enable`、`device`、`auto-route`）；`PUT /configs` 支持无中断热重载新配置文件。
3. **流式推送特征**：`/traffic`、`/memory`、`/connections` 默认 1 秒周期推送；其中 `/connections` 每次推送全量连接表。因此客户端必须按需开启连接/日志流。
4. **配置预校验**：`concord -t -c <file>` 可在不影响当前运行态的前提下校验 YAML，并输出结构化 JSON 告警（`warnings` / `error`）。
5. **路线 2 原生协议预留**：宿主托管模式下，宿主监听本地 Unix Socket，向 `concord <socket>` 的 `stdin` 写入 32 位小写十六进制会话 Token，双方完成 `concord-ipc/1` 双向 HMAC-SHA256 握手后交换 4 字节小端长度前缀的 JSON-RPC 2.0 帧，并通过 `events.watch` + `config.general` 的单调 `seq` 防止多端状态漂移。

## 5. TUI 运行时与性能架构

```mermaid
flowchart TD
    IN["终端输入任务 (crossterm EventStream: 键盘/鼠标/Resize)"] --> TX["有界事件通道 (mpsc)"]
    NET["后台异步任务池 (REST 请求 / 批量测速 / WS 按需流)"] --> TX
    TX --> LOOP["主循环 (AppState::reduce)"]
    LOOP -- "标记 dirty (合并节流 50ms)" --> DRAW["ratatui 差异缓冲渲染 + 更新 HitMap"]
    DRAW --> TERM["终端输出 (仅写变化单元格)"]
```

关键性能设计：
- **零空转主循环**：使用 `tokio::select!` 等待事件通道和节流定时器；无输入、无新数据时不触发渲染。
- **单向数据流（TEA / ELM 模式）**：输入事件（键盘或鼠标命中）统一映射为 `Action`，修改 `AppState` 或派发异步 `Effect`；后台任务完成后以 `BackendEvent` 回流更新 `AppState`。
- **并发限流**：批量延迟测试使用 `tokio::sync::Semaphore`（默认并发上限 16），结果逐条流式回填列表，不阻塞 UI。
- **按需流管理（`StreamManager`）**：
  - 全局仅保持轻量的 `/traffic`（与按需 `/memory`）；
  - 仅在停留在「连接页」时开启 `/connections`，切页即取消 `CancellationToken`；
  - 仅在停留在「日志页」时开启 `/logs`（支持按需后台低级别缓存开关），缓冲区固定上限（默认 2000 条 `VecDeque`）。
- **虚拟滚动与缓存视图**：过滤和排序结果缓存在页面状态中，仅在筛选词变化或底层数据版本递增时重算；`ratatui` 列表/表格组件仅绘制当前可见视口行。

## 6. Linux Server 权限、部署路径与安全模型

- **双模式部署路径规范（消除 TUI 写入与内核读取路径分裂）**：
  - **用户级部署（`systemd --user` 或单用户调试）**：`config_dir` 与 `state_dir` 统一位于 `$XDG_CONFIG_HOME/cordtui/`（默认 `$HOME/.config/cordtui/`，权限 `0700`），运行配置位于 `$XDG_CONFIG_HOME/cordtui/runtime/active.yaml`。
  - **系统级部署（`packaging/systemd/concord.service`）**：以专用低权限系统用户 `cordtui:cordtui` 运行，安装时初始化目录属主与 `setgid` 组写权限（`chown -R cordtui:cordtui /etc/cordtui /var/lib/cordtui && chmod 2770 /etc/cordtui /var/lib/cordtui`），`concord.service` 与之对齐使用 `0770`。加入 `cordtui` 组的运维用户及 `cordtui-update.service` 均可原子写入 `/etc/cordtui/active.yaml` 并持久生效；未加入 `cordtui` 组但持有控制器 `secret` 的临时会话，仍可通过 `ConfigReloadSource::Payload`（`PUT /configs`）临时热重载（**注意：`Payload` 仅对当前运行态临时生效，遇 `SIGHUP` 或服务重启将回读 `/etc/cordtui/active.yaml`**）。
- **最小权限运行**：`concord` 通过 `systemd` 仅授予 `AmbientCapabilities=CAP_NET_ADMIN CAP_NET_BIND_SERVICE`（用于 TUN 网卡、策略路由与低端口），无需完整 `root` 或桌面 `pkexec`/`sudo` Helper。
- **控制面安全**：
  - 路线 1 中 `external-controller` 默认仅绑定 `127.0.0.1:<port>`，且强制配置随机生成的非空 `secret`（写入仅属主或属组可读的 `0600`/`0640` 配置文件，避免未鉴权本地访问与浏览器 CORS 攻击）。
  - 路线 2 中 `/run/cordtui/ctl.sock` 使用专用属组权限 `0660`，内核 IPC Socket 置于 `0700` 目录且权限 `0600`。
- **路径安全**：禁止跟随配置目录外的符号链接覆盖系统文件，订阅配置写入采用同目录临时文件校验 → 原子 `rename` 模式（避免跨文件系统移动失败）。
