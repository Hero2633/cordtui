# 路线 1 相对 FlClash 桌面端的能力差距与路线 2 补齐清单

本文档对照 FlClash 桌面端核心界面细节，系统记录 `cordtui` 在**路线 1（独立运行 `concord run` + 本机 REST/WebSocket 控制面）**下暂时无法原生实现或能力受限的项目，明确每一项的协议受限依据、路线 1 的工程降级/替代方案，以及在**路线 2（`cordd` 常驻守护进程 + Concord 原生 IPC / JSON-RPC 2.0）**下的补齐接口与路线图任务编号。

> **依据基线**：
> - Concord 协议契约：[docs/concord-protocol.md](concord-protocol.md)（第一、二节）
> - 后端能力协商定义：`BackendCapabilities`（`crates/domain/src/backend.rs`）
> - 路线图任务队列：[docs/roadmap.md](roadmap.md)（Phase 2.5 `UI-1`~`UI-4` 与 Phase 3 `T12`~`T14`）

---

## 一、差距总览矩阵

| # | 能力项 | 对应 FlClash 界面位置 | 路线 1 状态 | 路线 1 替代方案 | 对应 `BackendCapabilities` | 路线 2 补齐任务 |
| :-: | :--- | :--- | :--- | :--- | :--- | :--- |
| 1 | 最近请求历史持久化计数与列表 | Dashboard 左下「最近请求」卡 | 受限（仅瞬时活跃连接） | 展示当前活跃连接数/会话累计估算 + 跳转 Connections | `supports_incremental_streams`（配合 `cordd` 持久化聚合） | `T12`、`T13`、`T14` |
| 2 | DNS 查询实时流与历史计数 | Dashboard 左下「DNS 查询」卡 | 受限（无实时流） | 展示单次 DNS 查询入口（`GET /dns/query`）与缓存清理快捷入口 | `supports_dns_watch` | `T12`、`T13`、`T14` |
| 3 | 内核原生出口探针与 IP 风险/住宅属性 | Dashboard 顶部出口信息卡 | 受限（无内核原生探针与风控库） | 经本地 `mixed-port` 调公开 GeoIP 接口获取出口 IP / 国旗 / 组织（ASN） | 路线 2 原生探针扩展（待增能力位） | `T13`、`T14` |
| 4 | 精确内核启动运行时长 | 左侧导航栏底部运行状态 | 受限（REST 无启动时间戳） | 以 TUI 会话连接时长或首个连接时间近似展示并标注语义 | 由 `cordd` 托管子进程记录精确 `started_at` | `T13`、`T14` |
| 5 | 系统代理（System Proxy）全局桌面开关 | Dashboard 第 2 行中卡 | 场景不适用（无头 Linux Server） | 替换为「局域网代理 Allow LAN + Mixed Port」开关 | 无头服务器不启用桌面系统代理 | `T13`/`T14`（可选导出 shell 代理环境变量助手） |
| 6 | 进程级/分应用流量统计与规则白名单 | Dashboard / Connections / 规则分应用 | 场景与协议受限 | 连接表按 `find-process-mode` 展示内核返回的进程元数据，不做桌面分应用白名单 | 无头场景不纳入桌面应用白名单 | `T13`/`T14`（可基于 `connection.watch` 做按进程聚合统计） |
| 7 | 增量连接流与高并发低开销推送 | Connections 实时连接页 | 受限（每帧全量推送） | 仅在连接页激活时订阅 WS `/connections`，切离立即取消 | `supports_incremental_streams` | `T12`、`T13`、`T14` |
| 8 | MITM 抓包详情审查 | 高级抓包 / 工具视图 | 未开放 | 依据能力位隐藏入口，保留占位说明 | `supports_mitm` | `T12`、`T13`、`T14` |
| 9 | Tailnet / Mesh 组网面板 | 组网 / 工具视图 | 未开放 | 依据能力位隐藏入口，保留占位说明 | `supports_tailnet` | `T12`、`T13`、`T14` |
| 10 | 多主题色板与终端字形兼容 | 设置页外观主题 / 国旗显示 | 分阶段交付 + 终端差异 | 首批锁定 FlClash 暖碳黑 + 琥珀橙主题；国旗 Emoji 自动回退 `[CC]` | 纯 TUI 客户端能力，不依赖后端协议 | Phase 2.5 后续迭代（纯客户端演进） |

---

## 二、逐项差距分析与补齐方案

### 1. 仪表盘左下「最近请求」历史持久化计数与列表

- **① 对应界面位置与表现**
  - FlClash 桌面端 Dashboard 左下区域提供「最近请求」指标卡与列表入口，展示跨连接生命周期保留的历史请求总计数，以及已关闭连接的近期请求记录（目标域名、命中规则、代理链、耗时与状态），即便短连接已结束也不会立即消失。
- **② 路线 1 受限原因**（对照 [docs/concord-protocol.md](concord-protocol.md) 第一节第 3、4 点）
  - 独立模式 REST 仅提供 `GET /connections` 与 `GET /connections` (WS)，两者均只返回**当前仍在活跃的连接瞬时快照**（`{downloadTotal, uploadTotal, connections: [...]}`），Concord 独立控制器并不在内核中维护跨请求的历史连接表。
  - 若某条 HTTP/DNS 短连接在两次 1 秒轮询间隔之间完成并关闭，REST 客户端无法观测到该请求；且 TUI 退出或重连后，客户端侧内存计数也会重置。
- **③ 当前路线 1 的合理降级/替代方案**
  - Dashboard 左下区域如实展示当前活跃连接数与内核累计上下行流量（来自 `/connections` 快照或 `/traffic` 累计），并在标签/提示中明确区分「当前活跃」与「历史请求」，点击卡片或按 `4` 直达 Connections 页面查看实时活跃连接；避免在卡片上虚报历史持久化请求数。
- **④ 路线 2 对应的补齐接口与任务编号**
  - **补齐接口**：通过原生 JSON-RPC 2.0 的 `connection.watch` 与 `events.watch`（均属 `Resync` 流，配合 `$/credit` 背压与单调 `seq`）由 `cordd` 在后台常驻消费并在守护进程侧维护有界环形历史请求表；客户端通过 `BackendCapabilities::supports_incremental_streams` 识别并拉取历史请求摘要与分页列表。
  - **对应任务**：`T12`（`crates/concord-ipc` 协议与流订阅）、`T13`（`crates/cordd` 常驻聚合与持久化环形缓冲）、`T14`（`crates/backend-daemon` 接入与 UI 能力解锁）。

---

### 2. 仪表盘左下「DNS 查询」实时流与历史计数

- **① 对应界面位置与表现**
  - FlClash 桌面端 Dashboard 左下区域展示「DNS 查询」实时计数与明细入口，可持续观察每一次域名解析的请求类型（A/AAAA/HTTPS 等）、命中的上游 DNS 服务器、Fake-IP / 真实 IP 应答及解析耗时。
- **② 路线 1 受限原因**（对照 [docs/concord-protocol.md](concord-protocol.md) 第一节第 3、4 点）
  - 路线 1 的 REST 接口仅提供**按需单次主动探测**端点 `GET /dns/query?name=<domain>&type=<A|AAAA|...>`；四个流式 WebSocket 端点仅覆盖 `/traffic`、`/memory`、`/connections`、`/logs`，**不存在**内核级实时 DNS 查询事件推送流，因此无法实时捕获代理流量触发的每次 DNS 查询。
  - `BackendCapabilities::rest_standalone()` 中 `supports_dns_watch` 为 `false`。
- **③ 当前路线 1 的合理降级/替代方案**
  - 在 Dashboard / Tools(Settings) 提供「单次 DNS 诊断查询」（调用 `CoreBackend::dns_query` → `GET /dns/query`）以及一键清理 DNS / Fake-IP 缓存操作（`POST /cache/dns/flush`、`POST /cache/fakeip/flush`）；对「实时 DNS 流」位置清晰标注需路线 2 支持，不以空列表误导用户。
- **④ 路线 2 对应的补齐接口与任务编号**
  - **补齐接口**：原生 JSON-RPC 2.0 `dns.watch` 流（`DropOldest` 策略 + `$/credit` 背压，上报丢弃计数），并经 `BackendCapabilities::supports_dns_watch = true`（已在 `crates/domain/src/backend.rs` 预定义）解锁 UI 实时 DNS 查询流与 `cordd` 聚合计数。
  - **对应任务**：`T12`（`dns.watch` 流帧与背压实现）、`T13`（`cordd` 按需引用计数流扇出与计数统计）、`T14`（`backend-daemon` 实现订阅接口并开放 UI 视图）。

---

### 3. 内核原生出口探针与 IP 风险/住宅属性（机房/住宅、质量评级）

- **① 对应界面位置与表现**
  - FlClash 桌面端 Dashboard 顶部出口卡片展示当前出口公网 IP、国家/地区国旗、归属组织（ASN/ISP），以及部分增强视图中的 IP 类型（数据中心/住宅）、纯净度与风控质量评级。
- **② 路线 1 受限原因**（对照 [docs/concord-protocol.md](concord-protocol.md) 第一节第 3 点）
  - Concord REST 控制器不提供内核原生的出口 IP 探针端点，也没有内置商业 IP 风险库（如住宅/机房分类、欺诈分值或流媒体解锁评级）。
  - 节点测速端点仅提供 `GET /proxies/:name/delay` 与 `GET /group/:name/delay` 的单次 HTTP 延迟探测（返回 `{"delay": <ms>}`），不返回出口 IP 或 GeoIP 元数据。
- **③ 当前路线 1 的合理降级/替代方案**
  - 在 Phase 2.5 `UI-1` 中，由 `crates/backend-rest` 在后台异步任务中通过本机 Concord `mixed-port` 代理主动请求公开 GeoIP 接口，解析当前出口公网 IP、国家/地区代码（映射为国旗 Emoji，终端不支持时回退 `[CC]`）与归属组织（ASN/Org）；同时通过独立 2×2 服务延迟探针检测常见目标站点连通延迟。
  - 不在路线 1 伪造“住宅/机房”或“IP 质量评级”字段；若公开 GeoIP 服务不可达或超时，卡片展示降级状态与手动刷新入口，不影响代理运行。
- **④ 路线 2 对应的补齐接口与任务编号**
  - **补齐接口**：由 `cordd` 提供统一的出口探针调度与缓存服务（规划在路线 2 结合原生 IPC 策略路由/出口信息与可配置探针源，通过新增能力位或扩展接口向多客户端复用探测结果，避免多 TUI 会话重复发外部请求）。
  - **对应任务**：`T13`（`cordd` 统一探针调度与缓存）、`T14`（`backend-daemon` 对接与 UI 增强展示）。

---

### 4. 精确内核启动运行时长

- **① 对应界面位置与表现**
  - FlClash 桌面端左侧导航栏底部或运行状态卡片实时展示内核自启动以来的精确运行时长（如 `02:14:35` 或 `3d 04:12`），反映代理服务持续在线时间，且关闭重新打开客户端窗口后计时连续不归零。
- **② 路线 1 受限原因**（对照 [docs/concord-protocol.md](concord-protocol.md) 第一节第 3 点）
  - 独立模式下 `GET /version` 仅返回 `{"meta": true, "version": "vX.Y.Z"}`，`GET /configs` 仅返回通用运行配置项，REST 控制器不暴露内核进程启动时间戳（`started_at`）或运行时长字段。
  - 在远端或权限隔离场景下，`cordtui` 仅通过 HTTP/WS 通信，不应依赖跨用户扫描 `/proc/<pid>` 获取 `concord` 进程启动时间。
- **③ 当前路线 1 的合理降级/替代方案**
  - 路线 1 下在侧边栏底部以 **TUI 会话已连接时长**（或当存在活跃连接时参考最早活跃连接时间的近似提示）进行展示，并在文案/标签上如实标明语义（如「会话时长」或连接状态），不将其伪装为精确内核 Uptime。
- **④ 路线 2 对应的补齐接口与任务编号**
  - **补齐接口**：在路线 2 中 `concord` 作为 `cordd` 直接托管的子进程启动（[docs/concord-protocol.md](concord-protocol.md) 第二节第 1、3 点，`engine.start` / `engine.state` 生命周期由 `cordd` 掌握），`cordd` 记录精确的内核启动时间戳 `started_at` 并通过 `/run/cordtui/ctl.sock` 返回给所有附着客户端，实现跨会话连续计时。
  - **对应任务**：`T13`（`cordd` 记录子进程及引擎 `started_at`）、`T14`（`backend-daemon` 透传精确内核运行时长）。

---

### 5. 系统代理（System Proxy）全局桌面开关

- **① 对应界面位置与表现**
  - FlClash 桌面端 Dashboard 第 2 行包含「系统代理（System Proxy）」一键切换卡，用于修改操作系统桌面环境（macOS System Preferences / Windows Internet Settings / Linux GNOME·KDE 桌面代理设置）的 HTTP/SOCKS 系统代理配置。
- **② 路线 1 受限原因**
  - `cordtui` 的核心定位是**无头 Linux Server 终端客户端**（见 [docs/roadmap.md](roadmap.md) 第 1、2 节），目标主机通常没有 GNOME/KDE 桌面环境、D-Bus 桌面会话或图形化系统代理注册表；Concord REST 接口（[docs/concord-protocol.md](concord-protocol.md) 第一节）本身也不负责修改宿主机桌面系统代理。
- **③ 当前路线 1 的合理降级/替代方案**
  - 将 Dashboard 第 2 行中卡替换为 Linux Server 场景下更实用的**「局域网代理（Allow LAN）+ 混合端口（Mixed Port）」**快捷状态与开关卡：直接通过 `PATCH /configs` 热切换 `allow-lan`（独立模式明确支持，见 [docs/concord-protocol.md](concord-protocol.md) 第一节），并清晰展示本机内网 IP 与 `mixed-port`，方便局域网其他设备或本机终端配置代理。
  - 服务器全局透明流量接管继续由一旁的 **TUN 开关**（`PATCH /configs` 修改 `tun.enable`）承担。
- **④ 路线 2 对应的补齐接口与任务编号**
  - **补齐定位**：无头 Linux 服务器仍不引入桌面系统代理依赖；路线 2 可按需在 `cordd` / CLI 侧提供轻量化的 **Shell 环境变量导出助手**（例如输出 `export http_proxy=... https_proxy=... all_proxy=...` 片段），与本机 `mixed-port` 及配置状态保持一致。
  - **对应任务**：`T13` / `T14`（可选运维增强项，非阻塞核心协议）。

---

### 6. 进程级/分应用流量统计与规则白名单

- **① 对应界面位置与表现**
  - FlClash 桌面端支持查看按应用程序/进程维度的流量统计，并在桌面端提供分应用代理白名单/黑名单（如跳过指定桌面 App 或仅代理特定进程）。
- **② 路线 1 受限原因**（对照 [docs/concord-protocol.md](concord-protocol.md) 第一节第 3 点与 [docs/roadmap.md](roadmap.md) 第 2 节）
  - 路线 1 的 `/connections` 快照虽可携带内核识别的进程元数据（依赖 `find-process-mode` 配置项，允许通过 `PATCH /configs` 热修改），但仅覆盖当前活跃连接，不提供跨时间的按进程累计流量聚合表。
  - 同时，无头 Linux Server 场景已明确将「桌面分应用白名单」划出初期范围（[docs/roadmap.md](roadmap.md) 第 2 节），且 Linux 服务器流量常涉及多用户、容器或转发流量，与桌面 App 包名白名单模型不同。
- **③ 当前路线 1 的合理降级/替代方案**
  - 在 Connections 页面保留 `find-process-mode` 提供的进程字段展示与 `/` 关键词过滤能力，允许运维按进程名快速定位和断开活跃连接；配置层保留规则列表查看与单条规则启用/禁用（`GET /rules`、`PATCH /rules/disable`）及 `overrides.yaml` 自定义 `PROCESS-NAME` 规则能力。
- **④ 路线 2 对应的补齐接口与任务编号**
  - **补齐接口**：路线 2 中 `cordd` 可基于 `connection.watch` 增量事件在后台按进程名聚合阶段性流量统计（仅作观测统计，不引入桌面 GUI 分应用白名单耦合）。
  - **对应任务**：`T13`（`cordd` 连接事件聚合）、`T14`（`backend-daemon` 暴露聚合查询）。

---

### 7. 增量连接流与高并发低开销推送

- **① 对应界面位置与表现**
  - FlClash 桌面端连接管理页在高并发连接下（数百至数千条连接）仍能平滑更新新增/变化/关闭的连接条目，保持低 CPU 与低内存占用。
- **② 路线 1 受限原因**（对照 [docs/concord-protocol.md](concord-protocol.md) 第一节第 4 点与 [docs/architecture.md](architecture.md) 第 4 节）
  - 独立模式下的 `GET /connections` (WS) 默认每秒推送一次**完整的全量连接表 JSON**，无增量 Diff，也没有消费端背压协商机制。连接数激增时，序列化与反序列化全量快照会带来额外 CPU/带宽开销。
  - `BackendCapabilities::rest_standalone()` 中 `supports_incremental_streams` 为 `false`。
- **③ 当前路线 1 的合理降级/替代方案**
  - 严格执行按需订阅策略（见 [docs/architecture.md](architecture.md) 第 5 节与 `AGENTS.md` 第 4.2 节）：仅在用户切入 Connections 页面时开启 `/connections` WebSocket，切离页面立即触发 `StreamSubscription` 的 `CancellationToken` 关闭流；页面内支持 `Space` 暂停刷新、50ms 渲染节流与本地过滤缓存，确保空闲及其他页面 CPU < 1%。
- **④ 路线 2 对应的补齐接口与任务编号**
  - **补齐接口**：原生 JSON-RPC 2.0 `connection.watch` 流（`Resync` 策略）配合 `$/credit` 消费端额度背压控制与溢出重同步机制（[docs/concord-protocol.md](concord-protocol.md) 第二节第 4 点），通过 `BackendCapabilities::supports_incremental_streams = true` 启用增量更新路径。
  - **对应任务**：`T12`（`concord-ipc` 实现 `$/credit` 背压与 `Resync` 状态机）、`T13`（`cordd` 增量状态扇出）、`T14`（`backend-daemon` 对接增量连接流）。

---

### 8. MITM 抓包详情审查

- **① 对应界面位置与表现**
  - 面向高级调试的 MITM（HTTPS 中间人解密）请求/响应头与报文审查界面，支持开关 MITM、管理 CA 证书及查看解密后的请求明细。
- **② 路线 1 受限原因**（对照 [docs/concord-protocol.md](concord-protocol.md) 第一节与 [docs/roadmap.md](roadmap.md) 第 2 节）
  - 路线 1 独立模式 REST/WS 接口不包含 MITM 会话事件流与证书/捕获控制端点；`BackendCapabilities::rest_standalone()` 中 `supports_mitm` 为 `false`。
- **③ 当前路线 1 的合理降级/替代方案**
  - UI 根据 `BackendCapabilities::supports_mitm` 动态隐藏 MITM 抓包审查入口；基础排障继续使用 Logs 实时日志流（`GET /logs` WS，支持级别过滤与搜索）及 Connections 活跃连接元数据。
- **④ 路线 2 对应的补齐接口与任务编号**
  - **补齐接口**：通过路线 2 原生 JSON-RPC 2.0 扩展能力协商（`core.hello` 能力集）并由 `BackendCapabilities::supports_mitm = true` 解锁对应视图与控制接口。
  - **对应任务**：`T12`（协议协商与 schema 契约）、`T13`（`cordd` 流转发与权限隔离）、`T14`（`backend-daemon` 能力透传与 TUI 视图接入）。

---

### 9. Tailnet / Mesh 组网面板

- **① 对应界面位置与表现**
  - 虚拟组网（Tailscale / Mesh）状态总览面板，展示本机节点在线状态、对端 Peer 列表、中继/直连路径与子网路由状态。
- **② 路线 1 受限原因**（对照 [docs/concord-protocol.md](concord-protocol.md) 第一节与 [docs/roadmap.md](roadmap.md) 第 2 节）
  - 路线 1 的 REST/WS 控制面不暴露 `mesh.watch` 或 Tailnet 状态查询端点；`BackendCapabilities::rest_standalone()` 中 `supports_tailnet` 为 `false`。
- **③ 当前路线 1 的合理降级/替代方案**
  - UI 依据 `BackendCapabilities::supports_tailnet` 自动隐藏 Tailnet/Mesh 视图；若用户在配置文件中自行启用了内核底层组网配置，仍可通过 Profiles 配置管理与 Logs/Connections 观察基础运行日志。
- **④ 路线 2 对应的补齐接口与任务编号**
  - **补齐接口**：原生 JSON-RPC 2.0 `mesh.watch` 流（`Latest` 策略，见 [docs/concord-protocol.md](concord-protocol.md) 第二节第 4 点）与 `core.hello` 能力协商，经 `BackendCapabilities::supports_tailnet = true` 解锁组网面板。
  - **对应任务**：`T12`（`mesh.watch` 协议支持）、`T13`（`cordd` 状态缓存与扇出）、`T14`（`backend-daemon` 接入与 Tailnet 视图渲染）。

---

### 10. 多主题色板与终端兼容说明

- **① 对应界面位置与表现**
  - FlClash 桌面端在设置页提供多套视觉主题色板（如暖碳黑/琥珀橙、冰川蓝、浅色模式等），并普遍使用彩色国旗图标与矢量图形展示节点地区和流量曲线。
- **② 路线 1 / 终端环境受限原因**
  - 该项不属于 Concord 内核协议限制，而属于 **Phase 2.5 分阶段范围取舍与 SSH 终端渲染兼容边界**：
    - 为优先保证 FlClash 桌面级视觉层次与对比度一致性，Phase 2.5 首批视觉重构聚焦单一高质量主主题，不首期铺开多套主题色板；
    - 无头 Linux Server 常通过不同 SSH 客户端、终端模拟器（`xterm`、`tmux`、`screen`、Windows Terminal、iTerm2 等）访问，各终端对 TrueColor（24-bit RGB）、Unicode Braille 盲文字符以及区域指示符国旗 Emoji（Regional Indicator Symbols，双宽字形）的支持程度不一，强行输出 Emoji 在旧终端下可能导致列宽错位或乱码方块。
- **③ 当前路线 1 的合理降级/替代方案**
  - **主题色板**：Phase 2.5（`UI-2`~`UI-3`）首批锁定 **FlClash 暖碳黑背景 + 琥珀橙主强调色** TrueColor 分层主题，同时将所有颜色收敛在 `crates/tui/src/theme.rs` 语义化色板中，为后续扩展「冰川蓝」等额外主题及 256 色终端回退留出清晰接口。
  - **国旗与字形兼容**：出口卡片与节点列表优先在现代终端显示国旗 Emoji，同时提供/支持在旧终端或受限字体环境下优雅回退为标准两位 ISO 国家码（如 `[US]`、`[JP]`、`[SG]`、`[HK]`），避免表格边框错位；流量曲线使用标准 Unicode Braille 字符渲染，兼顾细腻度与终端通用性。
- **④ 后续演进路径**
  - 多主题色板切换（如冰川蓝、高对比/浅色主题及 256 色降级配置项）属于纯客户端 UI 演进，不阻塞路线 2，可在 Phase 2.5 验收稳定后作为独立 UI 增量迭代，并与路线 2 新增视图（DNS 流、MITM、Tailnet）共用同一套主题令牌。

---

## 三、开发与验收时的能力门控约定

1. **禁止硬编码后端类型**：`crates/tui` 仅读取 `CoreBackend::capabilities()` 返回的 `BackendCapabilities`，严禁通过“是否 REST 后端”写分支逻辑。
2. **如实标注降级语义**：对于路线 1 降级展示的数据（如会话连接时长、活跃连接数、公开 GeoIP 探测结果），文案必须准确反映数据来源，不得在 UI 上伪装成内核原生持久化数据。
3. **路线 2 增量解锁检查**：当 `T12`~`T14` 落地并切换 `BackendCapabilities::daemon_native()` 时，本文档第 1~9 项中对应的受限项将按能力位逐一解锁，并同步更新本文档与 [docs/roadmap.md](roadmap.md)。
