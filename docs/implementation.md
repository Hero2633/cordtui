# 实现方案（Implementation）

## 1. 技术栈与核心依赖

- **Rust**：Stable，Workspace `edition = "2024"`、`rust-version = "1.85"`、`resolver = "3"`，`unsafe_code = "forbid"`，`unused_must_use = "deny"`（不依赖 Concord 内部 `vendor/` 补丁）。
- **TUI 与终端**：`ratatui`（`0.29`）、`crossterm`（`0.28`，开启 `event-stream`）。
- **异步运行时**：`tokio`、`tokio-util`（`CancellationToken`）、`futures-util`。
- **网络、加密与序列化**：`reqwest`（`rustls-tls`、`json`，零系统 OpenSSL 依赖）、`tokio-tungstenite`（`rustls-tls-native-roots`）、`hmac` / `sha2` / `hex` / `rand`（路线 2 `concord-ipc/1` 双向 HMAC 握手与摘要校验）、`serde`、`serde_json`、`serde_yaml_ng`、`toml`。
- **CLI 与日志**：`clap`（derive + env）、`thiserror`（库 crate）、`anyhow`（二进制入口 `app` / `cordd`）、`tracing`、`tracing-subscriber`（交互式 TUI 日志仅写入 `$XDG_STATE_HOME/cordtui/cordtui.log` 或指定文件，严禁写 stdout/stderr 破坏画面）。

## 2. `crates/domain`：领域模型、端口契约与控制面线协议

所有内部 crate 通过 `crates/domain` 共享类型定义（零网络/UI/文件系统 I/O），核心模块划分见 `crates/domain/src/`：
- `model.rs`：核心领域数据结构（含 `ProxyCatalog`、向前兼容的 `ProxyGroupType::Other(String)`、`ConfigReloadSource::{Path, Payload}`、`CoreRuntimeInfo`、`CaptureOverview`、`ExitIpInfo`、`ServiceProbeTarget`/`ServiceProbeResult`、`TailnetStatus`/`TailnetPeer`、`MitmStatus`/`MitmCaInfo`、`UiLanguage`）。
- `error.rs`：结构化 `BackendError`（含 `status`/`code`/`timeout_ms` 元数据与 `is_retryable()` 判断）。
- `backend.rs`：`BackendCapabilities`（9 项能力位：`supports_tun_toggle`、`supports_config_reload`、`supports_incremental_streams`、`supports_dns_watch`、`supports_mitm`、`supports_tailnet`、`supports_persistent_traffic`、`supports_core_uptime`、`supports_engine_control`）、`StreamEvent<T>`（`Data`/`Reconnecting`/`ResyncRequired`/`Closed`）、`StreamSubscription<T>`（Drop 自动取消后台流）与 `CoreBackend` 异步 Trait。
- `daemon_proto.rs`：`cordd` 与 `backend-daemon` 共享的纯领域控制面协议（`CTL_PROTOCOL_VERSION = 1`、`CtlEnvelope`、`CtlMessage`、`CtlRequest`、`CtlResponse`、`CtlStreamKind`、`CtlStreamEvent<T>`、`CtlStreamFrame`、`CtlError`），覆盖 `CoreBackend` 全部 unary 方法、`ProfileStore` 全部方法及按需流订阅控制。
- `profile.rs`：`ProfileStore` 异步 Trait（Port）、`ProfileEntry`、`ProfileValidationReport` 与 `ValidationWarning`。
- `stats.rs`：请求分析与流量统计聚合引擎 `TrafficLedger`（支持 `Day`/`Week`/`Month` 分桶，以及应用/域名/节点三榜与 `DnsQueryRecord`、`TrafficStatsReport`）。
- `sysproxy.rs`：无头 Linux 系统代理端口 Trait（`SystemProxyController`）与 `SystemProxyStatus`。
- `mock.rs`：全功能 `MockBackend` / `MockProfileStore`，支持 TUI 与 CLI 离线测试。

## 3. `crates/backend-rest`：路线 1 Concord REST/WS 适配实现

接口映射严格遵循 [docs/concord-protocol.md](concord-protocol.md) 第一节，核心模块为 `lib.rs`、`dto.rs`、`ws.rs`：
1. **统一客户端配置**：复用 `reqwest::Client`（默认请求超时 10s；延迟测试使用用户指定超时 + 1s 缓冲）；同步提供经本机 `mixed-port` 的公开 GeoIP 出口探测、内网 IP 检测与 2×2 服务延迟探针。
2. **字段宽容反序列化**：所有 REST DTO 隔离在 `dto.rs`（禁止导出到 `domain`），字段尽量使用 `#[serde(default)]`，未知分组类型映射为 `ProxyGroupType::Other(String)`。
3. **WebSocket 流管理器（`ws.rs`）**：每个 `subscribe_*` 返回 `StreamSubscription<T>`，断线按指数退避重连（`500ms → 1s → 2s → 5s` 上限），通过 `StreamEvent::Reconnecting` / `StreamEvent::Closed` 显式通知 UI。

## 4. `crates/concord-ipc`：路线 2 原生 IPC / JSON-RPC 2.0 客户端

精确对接上游 Concord（`PROTOCOL_VERSION = 1`，详见 [docs/concord-protocol.md](concord-protocol.md) 第二节），不依赖任何其他内部 crate，模块划分见 `crates/concord-ipc/src/`：
- `auth.rs`：`concord-ipc/1` 双向 HMAC-SHA256 握手（`handshake_initiator` / `handshake_responder`、`HANDSHAKE_TIMEOUT = 5s`、32-hex `SessionToken` 生成与校验、常量时间比对）。
- `frame.rs`：4 字节小端 `u32` 长度前缀帧读写（`MAX_MESSAGE = 64 MiB`、`MAX_REPLY = 1 GiB`、`WRITE_TIMEOUT = 10s`）。
- `client.rs`：JSON-RPC 2.0 并发多路复用客户端（`MAX_INFLIGHT = 200`、`DEFAULT_CREDIT = 4`、`DEFAULT_BATCH_MS = 16`、`MAX_BATCH_BYTES = 51_200`）、`$/cancel` 请求与流取消、`$/credit` 背压流（`IpcStream<T>` / `IpcStreamItem<T>`）。
- `types.rs` & `api.rs`：面向双版本兼容（`v0.1.1+3` 与上游 `main`）的 44 个核心方法强类型 DTO 与方法封装（`SUPPORTED_METHODS`）。
- `process.rs`：`ConcordProcess` 子进程启动与生命周期托管（`0700` 私有目录监听 `0600` Socket、向 `stdin` 写入 `<token>\n` 后关闭 `stdin`、优雅停机与清理超时保护）。
- `error.rs`：结构化 `IpcError` 与 JSON-RPC 错误码常量（`ERR_CANCELLED`、`ERR_CONFLICT`、`ERR_REJECTED`、`ERR_TIMEOUT`、`ERR_UNAVAILABLE` 等）。

## 5. `crates/cordd`：路线 2 常驻守护进程

二进制名 `cordd`，依赖 `domain`、`concord-ipc`、`profile-store`，模块划分见 `crates/cordd/src/`：
- `main.rs` & `cli.rs`：命令行与环境变量解析（`CORDD_CONFIG_DIR`、`CORDD_STATE_DIR`、`CORDD_SOCKET`、`CORDD_CORE_SOCKET`、`CORDD_CONCORD_BIN`、`CORDD_UPDATE_INTERVAL_SECS`、`CORDD_LOG_LEVEL`）及 `CorddPaths` 路径推导：
  - 系统级（`/etc/cordtui` 或 `/var/lib/cordtui`）默认 `ctl.sock` 为 `/run/cordtui/ctl.sock`；单用户优先 `$XDG_RUNTIME_DIR/cordtui/ctl.sock`，回退 `<config_dir>/ctl.sock`；
  - 默认内核私有 IPC Socket 位于 `<state_dir>/ipc/core.sock`；流量账本位于 `<state_dir>/traffic_ledger.json`；最近成功应用元数据位于 `<state_dir>/last_apply.json`。
- `core_manager.rs`：托管 `concord` 子进程全生命周期，崩溃后按 `500ms → 1s → 2s → 5s` 退避自动重启（运行稳定满 30 秒后重置退避计数，重启优先 `config.apply(source: replay)` 快速恢复）；同时调度 30 秒脏写周期的账本落盘与可选定时订阅更新任务。
- `hub.rs`：核心状态中枢 `DaemonHub`：
  - 实现 `events.watch (state: true)` + `config.general` 的单调 `seq` 四步同步与 `Resync` 自愈；
  - 维护引用计数按需流扇出（无订阅者自动发送 `$/cancel` 退订内核流）；
  - 通过 `stage_config_into_state_dir` 拒绝符号链接并将外部配置原子同步至 `<state_dir>/runtime/active.yaml`（权限 `0640`）后再调用 `config.apply(whole)`；
  - 提供 `start_engine` / `stop_engine` 引擎控制、精确 `started_at_unix` 跟踪、`dns.watch` 最近记录缓冲、MITM / Tailscale 桥接与远程 `ProfileStore` 代理（以 `ControllerLockMode::StripExternalController` 剥离外部 HTTP 控制器键）。
- `ledger.rs`：`PersistentLedger` 封装 `domain::TrafficLedger`，后台 24h 持续消费流量与连接快照；加载时拒绝符号链接并在文件损坏时安全降级为空账本；每 30 秒仅在 `dirty == true` 时及优雅退出前通过同目录临时文件 + `sync_all` + 原子 `rename` 持久化到 `<state_dir>/traffic_ledger.json`（使用 `AsyncMutex` 串行化防止并发写盘竞态）。
- `probe.rs`：统一出口 IP 探测、本机内网 IP 检测与服务延迟探针调度，避免多终端重复请求。
- `convert.rs`：`concord-ipc` DTO 与 `domain` 领域类型及错误之间的无损转换。
- `server.rs`：`CtlServer` 监听多客户端 Unix Domain Socket（父目录 `0750`、Socket `0660`，启动前安全清理无监听者的残留 Socket，退出时清理），线协议为 **4 字节小端 `u32` 长度前缀 + UTF-8 JSON 编码的 `CtlEnvelope`**（单帧上限 `64 MiB`，写超时 `10s`，单连接发送队列有界容量 `256`）。

## 6. `crates/backend-daemon`：路线 2 控制面客户端适配器

仅依赖 `domain`，实现 `CoreBackend`（`DaemonBackend`）与远程 `ProfileStore` 代理（`DaemonProfileStore`），模块划分见 `crates/backend-daemon/src/`：
- `lib.rs`：`DaemonBackend`（支持 `connect` / `connect_or_fallback` 与 `GetCapabilities` 动态能力协商，以及全部 `CoreBackend` 方法包括 `start_engine` / `stop_engine`、`runtime_info`、`capture_overview`、`traffic_report`、`tailnet_*`、`mitm_*`、`subscribe_dns`、`subscribe_proxies`、`subscribe_tailnet`）。
- `frame.rs`：`ctl.sock` 线协议编解码与单次 unary RPC 交换（与 `cordd/src/server.rs` 严格一致：4B LE `u32` + JSON `CtlEnvelope`，单帧上限 `64 MiB`，禁止 0 字节帧，写超时 `10s`）。
- `profile.rs`：`DaemonProfileStore` 将 `ProfileStore` 全部读写与激活操作转发至 `cordd` 串行执行，避免多客户端并发直写配置目录。
- `stream.rs`：按需流订阅器，每条订阅流独占一条 Unix Socket 长连接，支持指数退避重连（`500ms → 1s → 2s → 5s`）；当 `StreamSubscription` 被取消或 `Drop` 时尽力发送 `Unsubscribe`（200ms 超时）并立即关闭连接，零泄漏。

## 7. `crates/profile-store`：本地配置、覆写锁定与多订阅管理

### 配置加载优先级（`crates/app`）
`crates/app` 统一按 **`CLI 参数 > 环境变量（CORDTUI_*） > app.toml > 默认值`** 合并配置。

### `app.toml` 中的路线 2 字段与 `socket` 默认推导规则
`[backend]` 支持 `mode = "rest" | "daemon"`（CLI：`--backend-mode`，环境变量：`CORDTUI_BACKEND_MODE`）与 `socket`（CLI：`--socket`，环境变量：`CORDTUI_SOCKET`）。未显式指定 `socket` 时按 `default_daemon_socket_path`（`crates/app/src/config.rs`）依次推导：
1. 若 `deployment == "system"` 或宿主机已存在 `/run/cordtui/ctl.sock` → `/run/cordtui/ctl.sock`；
2. 否则若设置了非空 `XDG_RUNTIME_DIR` → `$XDG_RUNTIME_DIR/cordtui/ctl.sock`；
3. 否则回退至 `<config_dir>/ctl.sock`。

### 双模式目录布局
1. **用户级部署（默认，XDG 规范，权限 `0700`）**：
   ```text
   $XDG_CONFIG_HOME/cordtui/          # 默认 $HOME/.config/cordtui/
   ├── app.toml                       # 客户端配置（0600，含 controller secret 或 daemon socket）
   ├── profiles.json                  # 多订阅元数据
   ├── overrides.yaml                 # 全局覆写补丁
   ├── sources/                       # 原始订阅文件（<profile_id>.yaml）
   ├── ipc/core.sock                  # 路线 2 单用户内核私有 IPC Socket（0700/0600）
   ├── traffic_ledger.json            # 路线 2 单用户 24h 流量账本
   └── runtime/
       └── active.yaml                # 合并覆写后供 concord 加载的最终配置
   ```
2. **系统级 `systemd` 部署（`concord.service` 或 `cordd.service`）**：
   - `config_dir` = `/etc/cordtui`（`cordtui:cordtui`，`2770`/`0770`；存放 `app.toml`、`profiles.json`、`overrides.yaml`、`active.yaml`）；
   - `state_dir` = `/var/lib/cordtui`（`cordtui:cordtui`，`2770`/`0770`；存放 Concord geodata、provider 缓存、`sources/`；路线 2 下额外存放 `ipc/core.sock`、`runtime/active.yaml` staging 副本、`traffic_ledger.json` 与 `last_apply.json`）；
   - 路线 2 系统级控制 Socket 位于 `/run/cordtui/ctl.sock`（`RuntimeDirectoryMode=0750`，Socket 文件 `0660`）。

### `app.toml` 脱敏示例
```toml
[backend]
mode = "daemon"                        # "rest" (路线 1，默认) | "daemon" (路线 2)
socket = "/run/cordtui/ctl.sock"       # 路线 2 生效；省略时按部署模式自动推导
controller = "http://127.0.0.1:9090"   # 路线 1 生效
secret = "<generated-random-secret>"   # 路线 1 生效
concord_bin = "/usr/local/bin/concord"
deployment = "system"                  # "user" | "system"

[ui]
delay_test_url = "https://example.com/generate_204"
delay_test_timeout_ms = 5000
delay_test_concurrency = 16
log_buffer_capacity = 2000
mouse_enabled = true
language = "zh-CN"                     # "zh-CN" | "en-US"
probe_exit_ip = true

[logging]
level = "info"
```

### 外部控制器锁定策略（`ControllerLockMode`）与校验流水线
`crates/profile-store/src/merge.rs` 提供两种模式：
- **`ControllerLockMode::Enforce { controller_addr, secret }`（路线 1 默认）**：合并 `overrides.yaml` 后强制锁定本地 `external-controller` 与 `secret`，防止远端订阅覆盖导致 TUI 失联。
- **`ControllerLockMode::StripExternalController`（路线 2 `FileProfileStore::new_daemon_hosted`）**：主动剥离远端订阅或覆写文件中可能残留的外部 HTTP/TLS 控制器键，确保路线 2 仅通过私有 Unix Socket IPC 控制内核，不意外暴露 HTTP 端口。

配置激活流水线：
1. 读取 `sources/<id>.yaml`，拒绝 HTML/XML 错误页并校验顶层为非空 YAML Mapping；
2. 深度合并 `overrides.yaml` 并应用 `ControllerLockMode`；
3. 在 `StorePaths.active_config_path` 的同级目录创建临时文件（拒绝跟随符号链接）；
4. 异步调用 `concord -t -c <tmp>` 解析结构化 JSON（`warnings` / `error`）：失败中止并清理临时文件；成功则原子 `rename` 到 `active_config_path` 并返回 `ConfigReloadSource::Path(active_config_path)`（路线 1 权限不足时可按开关降级返回 `ConfigReloadSource::Payload`）。

## 8. `crates/tui`：TEA 状态机、6 大页面与鼠标交互

### 实际模块划分（`crates/tui/src/`）
```text
crates/tui/src/
├── lib.rs              # run(backend, profiles, sysproxy, config) 公共入口与 TerminalGuard RAII 保护
├── action.rs           # Action（用户意图）、BackendEvent、ModalState 与 COMMAND_SPECS 命令面板定义
├── state.rs            # AppState 及 6 大页面子状态（Dashboard/Proxies/Profiles/Requests/Traffic/Tools）
├── hit_map.rs          # HitMap(Vec<(Rect, MouseTarget)>)、ScrollRegion 与 300ms 双击检测
├── input.rs            # crossterm KeyEvent / MouseEvent -> Action 映射
├── effects.rs          # 异步 Effect 执行器（双后端 RPC、Semaphore 并发测速、按需 StreamManager）
├── i18n.rs             # 中英双语（zh-CN / en-US）热切换文案映射
├── theme.rs            # FlClash 暖碳黑 + 琥珀橙无硬边框配色令牌与纯单宽零错位图标表（icons）
└── views/
    ├── mod.rs          # 左侧固定垂直导航栏（含底部常驻遥测）、页面标题、底栏与主布局分发
    ├── overview.rs     # 1 仪表盘（4 行卡片网格、Braille 波形、ON/OFF 引擎启停按钮、3 胶囊切换）
    ├── proxies.rs      # 2 代理（横向策略组胶囊 + 多列节点卡片网格，单击直接切换）
    ├── profiles.rs     # 3 配置（3 列订阅卡片，带流量/到期进度条）
    ├── requests.rs     # 4 请求（双栏：活跃连接/DNS 流 + 抓包概览/吞吐/分流质量/热点主机）
    ├── traffic.rs      # 5 流量统计（日/周/月 + 堆叠柱图 + 应用/域名/节点三榜 + 24h 持久化/附着采样徽章）
    ├── tools.rs        # 6 工具（分组菜单 + 二级子页：资源/网络/DNS/日志/Tailscale/MITM/设置）
    └── modals.rs       # 命令面板、帮助浮层、导入/DNS 查询/端口编辑弹窗、二次确认与告警明细弹窗
```

### 单向数据流与终端安全 RAII 守护（`TerminalGuard`）
- 主循环以 `tokio::select!` 合并终端事件、异步 `BackendEvent` 与 50ms 节流渲染定时器。
- 进入 TUI 时构造 `TerminalGuard`（开启 `RawMode`、`EnterAlternateScreen`、按配置开启 `EnableMouseCapture`）；`Drop` 与自定义 `panic::set_hook` 共用同一份幂等终端恢复逻辑，保证异常退出不损坏 SSH 终端。

## 9. 构建、发布与测试策略

### 跨发行版静态构建与双产物发布（`.github/workflows/release.yml`）
- Release 工作流使用 `cargo zigbuild --release --locked -p cordtui-app -p cordtui-cordd` 一次性产出 `cordtui` 与 `cordd` 两个二进制，覆盖 4 个 Linux 目标：
  - `x86_64-unknown-linux-gnu`（glibc 2.31 基线）
  - `x86_64-unknown-linux-musl`（全静态链接，零宿主机 glibc/OpenSSL 依赖）
  - `aarch64-unknown-linux-gnu`（glibc 2.31 基线）
  - `aarch64-unknown-linux-musl`（全静态链接）
- 打包产物 `cordtui-<tag>-<target>.tar.gz` 同时包含 `cordtui`、`cordd`、`LICENSE`、`THIRD_PARTY_NOTICES.md`，并生成 `SHA256SUMS`。
- 本地手动静态编译命令：
  ```bash
  rustup target add x86_64-unknown-linux-musl
  cargo build --release -p cordtui-app -p cordtui-cordd --target x86_64-unknown-linux-musl
  ```

### 全 8-Crate 测试策略（无需真实内核即可跑全套 CI）
1. **`domain`**：模型序列化、排序/过滤、`TrafficLedger` 分桶与三榜、`CtlEnvelope`/`CtlError` 双向往返、`MockBackend` 单测。
2. **`concord-ipc`**：基于上游 `schema/api.json` 夹具（`crates/concord-ipc/tests/fixtures/concord_api_schema.json`）的契约测试，以及双向 HMAC 握手、4B LE 帧、并发多路复用、`$/cancel` 与 `$/credit` 背压集成测试。
3. **`cordd`**：Mock Concord IPC 子进程端到端集成测试，验证 `seq` 四步同步与 `Resync` 自愈、`source: replay` 恢复、`stage_config_into_state_dir` 防符号链接与原子落盘、`traffic_ledger.json` 跨重启持久化、`start_engine`/`stop_engine` 与多客户端 `ctl.sock` 并发流扇出。
4. **`backend-rest`**：本地临时 HTTP/WS Mock Server 集成测试，验证鉴权头、`PATCH /configs`、`PUT /proxies/:name`、WebSocket 推送解析、出口/服务探针与断线退避重连。
5. **`backend-daemon`**：本地临时 Unix Socket Mock `ctl.sock` 集成测试，验证 `CtlEnvelope` 帧编解码、能力协商、全部 unary RPC、`DaemonProfileStore` 代理与按需流断线重连/取消释放。
6. **`profile-store`**：基于零外部依赖的 RAII 临时目录（`TestDir`）验证多订阅 CRUD、HTML 错误页拦截、覆写深度合并、`ControllerLockMode::Enforce` 与 `StripExternalController` 及符号链接防御。
7. **`tui`**：注入 `MockBackend` + `ratatui::backend::TestBackend`，验证 6 大主页面与工具二级子页渲染、纯单宽零错位图标宽度检查、键盘/鼠标点击（含 `ON`/`OFF` 核心启停按钮与弹窗遮罩拦截）及切页流取消。
8. **`app`**：CLI 解析、`app.toml` / 环境变量 / CLI 优先级合并（含 `daemon` 模式与 `socket` 推导）、`sysproxy` / `proxy-env`、以及 `upgrade` / `uninstall`（含 `cordd` 与 `cordd.service` 联动）集成测试。
