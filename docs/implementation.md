# 实现方案（Implementation）

本地配置节点同步的待办见[节点同步实施说明](node-sync.md)，按[路线图 NS-1～NS-10](roadmap.md#node-sync)推进。

## 1. 技术栈与核心依赖

- **Rust**：Stable，Workspace `edition = "2024"`、`rust-version = "1.85"`、`resolver = "3"`，`unsafe_code = "forbid"`，`unused_must_use = "deny"`（不依赖 Concord 内部 `vendor/` 补丁）。
- **TUI 与终端**：`ratatui`（`0.29`）、`crossterm`（`0.28`，开启 `event-stream`）。
- **异步运行时**：`tokio`、`tokio-util`（`CancellationToken`）、`futures-util`。
- **网络、加密与序列化**：`reqwest`（`rustls-tls`、`json`，用于 `profile-store` 与 `cordd` 的订阅下载及探针）、`hmac` / `sha2` / `hex` / `rand`（`concord-ipc/1` 双向 HMAC 握手与摘要校验）、`serde`、`serde_json`、`serde_yaml_ng`、`toml`。
- **CLI 与日志**：`clap`（derive + env）、`thiserror`（库 crate）、`anyhow`（二进制入口 `app` / `cordd`）、`tracing`、`tracing-subscriber`（交互式 TUI 日志仅写入 `$XDG_STATE_HOME/cordtui/cordtui.log` 或指定文件，严禁写 stdout/stderr 破坏画面）。

## 2. `crates/domain`：领域模型、端口契约与控制面线协议

所有内部 crate 通过 `crates/domain` 共享类型定义（零网络/UI/文件系统 I/O），核心模块划分见 `crates/domain/src/`：
- `model.rs`：核心领域数据结构（含 `ProxyCatalog`、向前兼容的 `ProxyGroupType::Other(String)`、`ConfigReloadSource`、`CoreRuntimeInfo`（含 `has_active_profile`）、`DaemonSettings { subscription_update_interval_secs }`、`CaptureOverview`、`ExitIpInfo`、`ServiceProbeTarget`/`ServiceProbeResult`、`TailnetStatus`/`TailnetPeer`、`MitmStatus`/`MitmCaInfo`、`UiLanguage`）。
- `error.rs`：结构化 `BackendError`（含 `status`/`code`/`timeout_ms` 元数据与 `is_retryable()` 判断）。
- `backend.rs`：`BackendCapabilities`（9 项能力位）、`StreamEvent<T>`（`Data`/`Reconnecting`/`ResyncRequired`/`Closed`）、`StreamSubscription<T>`（Drop 自动取消后台流）与 `CoreBackend` 异步 Trait（含 `daemon_settings()` / `set_daemon_settings()`）。
- `daemon_proto.rs`：`cordd` 与 `backend-daemon` 共享的纯领域控制面协议（`CTL_PROTOCOL_VERSION = 1`、`CtlEnvelope`、`CtlMessage`、`CtlRequest`、`CtlResponse`、`CtlStreamKind`、`CtlStreamEvent<T>`、`CtlStreamFrame`、`CtlError`），覆盖 `CoreBackend` 全部 unary 方法、`ProfileStore` 全部方法、`GetDaemonSettings` / `SetDaemonSettings` 及按需流订阅控制。
- `profile.rs`：`ProfileStore` 异步 Trait（Port）、`ProfileEntry`、`ProfileValidationReport` 与 `ValidationWarning`。
- `stats.rs`：请求分析与流量统计聚合引擎 `TrafficLedger`（支持 `Day`/`Week`/`Month` 分桶，以及应用/域名/节点三榜与 `DnsQueryRecord`、`TrafficStatsReport`）。
- `sysproxy.rs`：无头 Linux 系统代理端口 Trait（`SystemProxyController`）与 `SystemProxyStatus`。
- `mock.rs`：全功能 `MockBackend` / `MockProfileStore`，支持 TUI 与 CLI 离线测试。

## 3. `crates/concord-ipc`：原生 IPC / JSON-RPC 2.0 客户端

精确对接上游 Concord（`PROTOCOL_VERSION = 1`，详见 [docs/concord-protocol.md](concord-protocol.md) 第一节），不依赖任何其他内部 crate，模块划分见 `crates/concord-ipc/src/`：
- `auth.rs`：`concord-ipc/1` 双向 HMAC-SHA256 握手（`handshake_initiator` / `handshake_responder`、`HANDSHAKE_TIMEOUT = 5s`、32-hex `SessionToken` 生成与校验、常量时间比对）。
- `frame.rs`：4 字节小端 `u32` 长度前缀帧读写（`MAX_MESSAGE = 64 MiB`、`MAX_REPLY = 1 GiB`、`WRITE_TIMEOUT = 10s`）。
- `client.rs`：JSON-RPC 2.0 并发多路复用客户端（`MAX_INFLIGHT = 200`、`DEFAULT_CREDIT = 4`、`DEFAULT_BATCH_MS = 16`、`MAX_BATCH_BYTES = 51_200`）、`$/cancel` 请求与流取消、`$/credit` 背压流（`IpcStream<T>` / `IpcStreamItem<T>`）。
- `types.rs` & `api.rs`：面向双版本兼容（`v0.1.1+3` 与上游 `main`）的核心方法强类型 DTO 与方法封装（`SUPPORTED_METHODS`）。
- `process.rs`：`ConcordProcess` 子进程启动与生命周期托管（`0700` 私有目录监听 `0600` Socket、向 `stdin` 写入 `<token>\n` 后关闭 `stdin`、优雅停机与清理超时保护）。
- `error.rs`：结构化 `IpcError` 与 JSON-RPC 错误码常量（`ERR_CANCELLED`、`ERR_CONFLICT`、`ERR_REJECTED`、`ERR_TIMEOUT`、`ERR_UNAVAILABLE` 等）。

## 4. `crates/cordd`：常驻守护进程

二进制名 `cordd`，依赖 `domain`、`concord-ipc`、`profile-store`，模块划分见 `crates/cordd/src/`：
- `main.rs` & `cli.rs`：命令行与环境变量解析（固定系统级默认值：`/etc/cordtui`、`/var/lib/cordtui`、控制面 Socket `/run/cordtui/ctl.sock`、内核私有 IPC Socket `<state_dir>/ipc/core.sock`、流量账本 `<state_dir>/traffic_ledger.json`、守护进程设置 `<state_dir>/cordd-settings.json`、最近成功应用元数据 `<state_dir>/last_apply.json`）。
- `settings.rs`：`PersistentSettings` 原子写入 `<state_dir>/cordd-settings.json`（权限 `0640`），通过 `watch::Receiver<u64>` 动态重设订阅自动更新间隔。
- `core_manager.rs`：托管 `concord` 子进程全生命周期，崩溃后按 `500ms → 1s → 2s → 5s` 退避自动重启（运行稳定满 30 秒后重置退避计数，重启优先 `config.apply(source: replay)` 快速恢复）；同时调度 30 秒脏写周期的账本落盘与内置定时订阅更新任务。
- `hub.rs`：核心状态中枢 `DaemonHub`：
  - 实现 `events.watch (state: true)` + `config.general` 的单调 `seq` 四步同步与 `Resync` 自愈；
  - 维护引用计数按需流扇出（无订阅者自动发送 `$/cancel` 退订内核流）；
  - 通过 `stage_config_into_state_dir` 拒绝符号链接并将外部配置原子同步至 `<state_dir>/runtime/active.yaml`（权限 `0640`）后再调用 `config.apply(whole)`；
  - 提供 `start_engine` / `stop_engine` 引擎控制、精确 `started_at_unix` 跟踪、`dns.watch` 最近记录缓冲、MITM / Tailscale 桥接与远程 `ProfileStore` 代理（剥离外部 HTTP 控制器键）。
  - 连接增量先合并打开项和计数，再结算关闭项。以首次移除为准，避免 `ended` 与 `closed` 重复。最近 64 条关闭记录只保存在内存中，账本只使用活跃列表。
- `ledger.rs`：`PersistentLedger` 封装 `domain::TrafficLedger`，后台 24h 持续消费流量与连接快照；加载时拒绝符号链接并在文件损坏时安全降级为空账本；每 30 秒仅在 `dirty == true` 时及优雅退出前原子持久化到 `<state_dir>/traffic_ledger.json`。
- `probe.rs`：出口 IP 与服务探针优先通过本机混合端口，让内核按实际目的地分流。缓存有效期 60 秒，路由变更后旧探针不能覆盖新缓存。内网 IP 优先通过默认网关选源，跳过常见 TUN 保留地址。
- `convert.rs`：`concord-ipc` DTO 与 `domain` 领域类型及错误之间的无损转换。
- `server.rs`：`CtlServer` 监听多客户端 Unix Domain Socket（父目录 `0750`、Socket `0660`，启动前安全清理无监听者的残留 Socket，退出时清理），线协议为 **4 字节小端 `u32` 长度前缀 + UTF-8 JSON 编码的 `CtlEnvelope`**（单帧上限 `64 MiB`，写超时 `10s`，单连接发送队列有界容量 `256`）。

## 5. `crates/backend-daemon`：控制面客户端适配器

仅依赖 `domain`，实现 `CoreBackend`（`DaemonBackend`）与远程 `ProfileStore` 代理（`DaemonProfileStore`），模块划分见 `crates/backend-daemon/src/`：
- `lib.rs`：`DaemonBackend`（`GetCapabilities` 动态能力协商及全部 `CoreBackend` 方法）。
- `frame.rs`：`ctl.sock` 线协议编解码与单次 unary RPC 交换（与 `cordd/src/server.rs` 严格一致）。
- `profile.rs`：`DaemonProfileStore` 将 `ProfileStore` 全部读写与激活操作转发至 `cordd` 串行执行。
- `stream.rs`：按需流订阅器，每条订阅流独占一条 Unix Socket 长连接，支持指数退避重连（`500ms → 1s → 2s → 5s`）；`StreamSubscription` 取消或 `Drop` 时尽力发送 `Unsubscribe`（200ms 超时）并立即关闭连接。

## 6. `crates/profile-store`：订阅管理、覆写合并与外部控制器剥离

系统级目录布局：
- `config_dir` = `/etc/cordtui`（`cordtui:cordtui`，`2770`/`0770`；存放 `profiles.json`、`overrides.yaml`、`active.yaml`）；
- `state_dir` = `/var/lib/cordtui`（`cordtui:cordtui`，`2770`/`0770`；存放 Concord geodata、provider 缓存、`sources/`、`ipc/core.sock`、`runtime/active.yaml` staging 副本、`traffic_ledger.json`、`last_apply.json` 与 `cordd-settings.json`）；
- 控制面 Socket 位于 `/run/cordtui/ctl.sock`（`RuntimeDirectoryMode=0750`，Socket 文件 `0660`）。

配置激活流水线：
1. 读取 `sources/<id>.yaml`，拒绝 HTML/XML 错误页并校验顶层为非空 YAML Mapping；
2. 深度合并 `overrides.yaml` 并无条件剥离远端订阅或覆写文件中可能残留的外部控制器键（`external-controller`、`external-controller-tls`、`external-controller-unix`、`external-controller-pipe`、`secret`），确保仅通过私有 Unix Socket IPC 控制内核；
3. 在同级目录创建临时文件（拒绝跟随符号链接）；
4. 异步调用 `concord -t -c <tmp>` 解析结构化 JSON（`warnings` / `error`）：失败中止并清理临时文件；成功则原子 `rename` 到 `active_config_path` 并触发 `cordd` 热重载。

## 7. `crates/tui`：TEA 状态机、6 大页面与鼠标交互

```text
crates/tui/src/
├── lib.rs              # run(backend, profiles, sysproxy, config) 公共入口与 TerminalGuard RAII 保护
├── redraw.rs           # 根据可见状态和最早绘制期限合并后台事件
├── state/palette.rs    # 弹窗会话索引、最近五项与按稳定标识定位
├── action.rs           # Action（用户意图）、BackendEvent、ModalState 与 COMMAND_SPECS 命令面板定义
├── state.rs            # AppState 及 6 大页面子状态（Dashboard/Proxies/Profiles/Requests/Traffic/Tools）
├── hit_map.rs          # HitMap(Vec<(Rect, MouseTarget)>)、ScrollRegion 与 300ms 双击检测
├── input.rs            # crossterm KeyEvent / MouseEvent -> Action 映射
├── effects.rs          # 异步 Effect 执行器（Daemon RPC、Semaphore 并发测速、按需 StreamManager）
├── i18n.rs             # 中英双语（zh-CN / en-US）热切换文案映射
├── theme.rs            # 八套色板、语义颜色、组件样式与终端列宽工具
└── views/
    ├── mod.rs          # 100 列起侧栏，窄屏顶部导航、页面标题、底栏与主布局分发
    ├── overview.rs     # 1 仪表盘（出口与地区旗帜、订阅导入、Braille 波形、ON/OFF 引擎启停按钮、3 胶囊切换）
    ├── proxies.rs      # 2 代理（横向策略组胶囊 + 多列节点卡片网格，单击直接切换）
    ├── profiles.rs     # 3 配置（单列订阅列表，带流量/到期进度条）
    ├── requests.rs     # 4 请求（双栏：活跃连接/HTTP/DNS 流 + 抓包概览/吞吐/分流质量/热点主机）
    ├── traffic.rs      # 5 流量统计（日/周/月 + 堆叠柱图 + 应用/域名/节点三榜 + 24h 持久化）
    ├── tools.rs        # 6 工具（分组菜单 + 二级子页：资源/网络/DNS/日志/Tailscale/MITM/设置）
    └── modals.rs       # 命令面板、帮助浮层、导入/DNS 查询/端口编辑弹窗、二次确认与告警明细弹窗
```

- `state/rows.rs` 复用当前快照和筛选条件对应的行号。代理目录按需展开组，默认顺序直接引用成员，连接与历史分别保存索引。可变借用前清除旧索引。选择、测速和关闭连接前用命中表核对组、节点或连接标识与起始时间，防止重绘前发错命令。
- 主循环用 `tokio::select!` 等待终端和后端事件。按键和点击立即绘制并重建命中表，悬停、控制面响应和重连按 50 ms 合并。流量、活动和内存事件按[三档刷新策略](user-guide.md#常规主题与快捷键)安排下一帧。取最早期限，绘制时使用全部最新状态，不向守护进程请求额外样本。每批最多处理 32 件后台消息或用时 2 ms，任一达到即重新检查输入，单条操作不会被中断。弹窗出现或消失立即更新命中表。`theme::with_palette` 仅在同步绘制期间绑定色板，弹层背景预先计算暗色，返回时恢复原值。
- 进入 TUI 时构造 `TerminalGuard`（开启 `RawMode`、`EnterAlternateScreen`、按配置开启 `EnableMouseCapture`）；`Drop` 与自定义 `panic::set_hook` 共用同一份幂等终端恢复逻辑。

## 8. 构建、发布与测试策略

### 跨发行版静态构建与双产物发布（`.github/workflows/release.yml`）
- Release 工作流使用 `cargo zigbuild --release --locked -p cordtui-app -p cordtui-cordd` 产出 `cordtui` 与 `cordd` 两个二进制，覆盖 4 个 Linux 目标：
  - `x86_64-unknown-linux-gnu`（glibc 2.31 基线）
  - `x86_64-unknown-linux-musl`（全静态链接）
  - `aarch64-unknown-linux-gnu`（glibc 2.31 基线）
  - `aarch64-unknown-linux-musl`（全静态链接）
- 打包产物 `cordtui-<tag>-<target>.tar.gz` 同时包含 `cordtui`、`cordd`、`LICENSE`、`THIRD_PARTY_NOTICES.md`，并生成 `SHA256SUMS`。

### 全 7-Crate 测试策略（无需真实内核即可跑全套 CI）
1. **`domain`**：模型序列化、排序/过滤、`TrafficLedger` 分桶与三榜、`CtlEnvelope`/`CtlError` 双向往返、`MockBackend` 单测。
2. **`concord-ipc`**：基于上游 `schema/api.json` 夹具的契约测试，以及双向 HMAC 握手、4B LE 帧、并发多路复用、`$/cancel` 与 `$/credit` 背压集成测试。
3. **`cordd`**：Mock Concord IPC 子进程端到端集成测试，验证 `seq` 四步同步与 `Resync` 自愈、`source: replay` 恢复、`stage_config_into_state_dir` 防符号链接与原子落盘、`traffic_ledger.json` 跨重启持久化、`settings` 读写与内置订阅定时更新、`start_engine`/`stop_engine` 与多客户端 `ctl.sock` 并发流扇出。
4. **`backend-daemon`**：本地临时 Unix Socket Mock `ctl.sock` 集成测试，验证 `CtlEnvelope` 帧编解码、能力协商、全部 unary RPC、`DaemonProfileStore` 代理与按需流断线重连/取消释放。
5. **`profile-store`**：基于 RAII 临时目录验证多订阅 CRUD、HTML 错误页拦截、覆写深度合并、外部控制器剥离及符号链接防御。
6. **`tui`**：注入 `MockBackend`（默认 `daemon_native()`）+ `ratatui::backend::TestBackend`，验证 6 大主页面（含首次无订阅提示且不弹窗）、工具二级子页（含「备份与恢复」内的自动更新间隔设置）、纯单宽零错位图标宽度检查、键盘/鼠标点击与切页流取消。
7. **`app`**：CLI 解析、`sysproxy` / `proxy-env`、以及 `upgrade` / `uninstall` 集成测试。

## v0.1.1 配置一致性回归

- `cordd/src/hub/config.rs` 串行化变更，执行验证和必要的内核补偿。`profile-store/src/transaction.rs` 的日志只接受预定义目标与已校验的订阅 ID。恢复支持重复执行，事务期间断开客户端不会取消正在写盘的 RPC。
- `effects.rs` 串行提交配置操作，取消已被更新请求取代的同类快照。历史流量查询仍保留各时间范围的独立结果。原始 YAML 和表单保留编辑基准，发生冲突时保留用户草稿。订阅扩展保存也携带原文。配置预览、分享、扩展读取使用同一请求序号，晚到的结果不能打开已关闭的弹窗。
- 使用 `cargo test -p cordtui-profile-store --test profile_store` 和 `cargo test -p cordtui-cordd --test daemon_integration` 验证索引、写前日志、过期写入、按项更新及原生 IPC。真实回滚步骤和数据边界见[持久化验证](persistence.md)。

## 节点同步回归

- `profile-store/src/store/node_sync.rs` 生成只读建议和版本，`candidate.rs` 按最新绑定与暂停范围筛选，`splice.rs` 通过 Saphyr 解析事件定位原文，仅局部替换节点并重新解析校验。缺失与相同内容只需提交索引。
- `cordd/src/hub/node_sync.rs` 在目标事务中应用变更。校验器即使成功退出也可能隔离不支持的节点；若本轮改动节点被隔离，拒绝该目标。来源与另一目标的已提交结果保留。
- `tui/src/node_sync.rs` 的草稿和请求序号隔离关闭后的回包。预览、来源名分页和保存均在后台执行。下载队列与控制写入队列分离，允许在下载期间暂停。卡片和列表使用相同的超时判定。[回归命令和终端证据](design/node-sync.md)。
