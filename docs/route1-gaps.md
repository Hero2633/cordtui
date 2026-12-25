# 路线 1 相对 FlClash 桌面端的能力差距与路线 2 补齐清单

本文档对照 FlClash 桌面端核心界面细节，系统记录 `cordtui` 在**路线 1（独立运行 `concord run` + 本机 REST/WebSocket 控制面）**下暂时无法原生实现或能力受限的项目，明确每一项的协议受限依据、路线 1 的工程降级/替代方案，以及在**路线 2（`cordd` 常驻守护进程 + Concord 原生 IPC / JSON-RPC 2.0）**下的补齐接口与路线图任务编号。

> **依据基线与当前状态**：
> - Concord 协议契约：[docs/concord-protocol.md](concord-protocol.md)（第一、二节）
> - 后端能力协商定义：`BackendCapabilities`（`crates/domain/src/backend.rs`）
> - 路线图任务队列：[docs/roadmap.md](roadmap.md)（Phase 2.5 `UI-1`~`UI-4`、Phase 2.6 `FL-1`~`FL-4` 与 Phase 3 `T12`~`T14` 均已验收完成）
> - **路线 2 已落地**：启用 `cordd` + `--backend-mode daemon`（连接 `/run/cordtui/ctl.sock`）后，下表第 1~4、6~9 项受限能力均已按 `BackendCapabilities::daemon_native()` 自动解锁；唯独规则启禁用因上游原生 IPC 仅提供 `rule.list`（无 `rule.disable`），在 daemon 模式下返回明确的 `Unsupported("rule disable")` 提示。

---

## 一、FlClash 六大主页面精确能力边界对照（Phase 2.6 基线）

Phase 2.6 按 FlClash 真实信息架构 1:1 复刻全部 6 大主页面。下表明确每个主页面及二级子页在**路线 1（`concord run` + REST/WS）**下可原生实现的范围、受协议限制的精确边界，以及**路线 2（`cordd` + 原生 JSON-RPC 2.0）**的补齐方式：

| # | 主页面 / 子模块 | 路线 1 已完整覆盖能力 | 路线 1 精确受限边界与降级口径 | 路线 2 补齐机制（`BackendCapabilities` / 接口） |
| :-: | :--- | :--- | :--- | :--- |
| ① | **仪表盘（Dashboard）** | 运行状态、出口 IP/归属组织（公开 GeoIP 探测）、Braille 实时上下行速率波形、Rule/Global/Direct 模式、**系统代理（System Proxy）开关**、TUN 开关、内网 IP + **Allow LAN** / 配额 / 2×2 服务探针 / 内存、策略组快捷卡、左下 **3 胶囊（连接/请求/DNS）** 切换 | 1) 无内核 `started_at`，展示会话时长；2) 不支持在线热停/启核心引擎（点击右侧 `ON`/`OFF` 按钮提示需路线 2）；3) 系统代理覆盖 `profile.d`/APT/`proxy.env` 与可选 Bash 钩子，**运行中非 Shell 后台进程仍须依靠 TUN**；4) 左下「请求」为客户端附着期快照累计/活跃连接统计、「DNS」为本地主动查询记录数，而非内核持久化历史或实时 DNS 流 | `supports_core_uptime`（`cordd` 记录精确 `started_at_unix`）、`supports_engine_control`（右侧 `ON`/`OFF` 按钮调用 `start_engine`/`stop_engine`）、`connection.watch` / `events.watch` + `dns.watch` 解锁内核级历史请求与实时 DNS 计数 |
| ② | **代理（Proxies）** | 顶部策略组胶囊、4/3/2/1 列高密度节点卡、**鼠标单击直接切换**、单节点/整组并发测速（`Semaphore(16)`）、排序、模糊搜索、取消固定 | REST 无 `proxy.watch` 主动推送流，外部修改策略组时需手动刷新或切页重新拉取 | `proxy.watch`（`Latest` 流）实时同步策略组变更 |
| ③ | **配置（Profiles）** | 3 列紧凑订阅卡片（含流量/到期进度条）、本地 YAML 与 HTTP 订阅导入、多 Profile 切换、全局覆写合并、`concord -t` 校验告警展示、原子落盘与 `PUT /configs` 热重载 | 定时无感更新在路线 1 依赖宿主机 `systemd` timer，而非内嵌后台常驻调度器 | `cordd` 内置订阅定时更新调度与 `config.apply`（`source: replay` 快速恢复） |
| ④ | **请求（Requests）** | 双栏布局：左栏 **连接 / DNS** 切换（实时活跃连接过滤/排序/断开 + `GET /dns/query` 主动 DNS 查询记录）；右栏 **实时吞吐、分流与质量、热点主机**（基于活跃连接快照实时派生） | 1) **抓包概览（HTTP 抓包数 / 失败数）**：路线 1 REST/WS 仅推送 1s 全量活跃连接快照，**无应用层 HTTP 抓包明细与完整失败连接/HTTP 错误事件流**（极短连接失败或 HTTP 4xx/5xx 无法捕获），界面须如实标明「仅统计可观测连接/规则拒绝或需路线 2 解锁」，绝不伪造 HTTP 抓包数；2) **DNS 页签**：仅支持主动单次 `GET /dns/query` 与历史记录展示，不自动捕获全流量实时 DNS 解析 | `supports_incremental_streams`（`connection.watch` / `events.watch`）捕获短连接与完整结果；`supports_dns_watch`（`dns.watch`）解锁全流量实时 DNS 流；`supports_mitm` 解锁真实 HTTP 抓包概览与失败统计 |
| ⑤ | **流量统计（Traffic）** | 日/周/月维度切换、总量占比、堆叠柱图、**应用 / 域名 / 节点三榜**（由 `crates/domain` `TrafficLedger` 引擎聚合） | **客户端附着采样 vs 24h 全天候持久化**：路线 1 无后台常驻守护进程汇总内核历史，`TrafficLedger` 仅在 **TUI 客户端附着运行期间**消费 `/traffic` 与 `/connections` 快照做采样聚合，退出 TUI 或 SSH 断线即停止采样；界面须清晰标注「附着采样」口径 | 路线 2 由 `systemd` 托管的 `cordd` 24h 全天候后台消费 `traffic.watch` + `connection.watch` 并持久化日/周/月分桶与三榜数据，客户端随连随查全天完整历史 |
| ⑥ | **工具（Tools）** | 分组菜单 + 二级子页：**资源**（代理集/规则集/Geo 更新、规则启用禁用）、**核心 → 网络 / DNS / 日志**（热改参数、清 DNS/Fake-IP 缓存、按需 `/logs` 流）、**设置**（语言热切换、主题、快捷键、备份/路径） | **工具 → 核心 → Tailscale** 与 **工具 → MITM**：**保留 FlClash 1:1 分组菜单与二级子页入口**，不直接消失；路线 1 下依据 `BackendCapabilities::supports_tailnet = false` / `supports_mitm = false` 展示能力边界说明与路线 2 解锁提示，禁止空操作或报错崩溃 | `supports_tailnet = true`（`mesh.watch`）解锁 Tailscale 面板；`supports_mitm = true`（原生 IPC MITM 能力集）解锁 MITM 抓包控制与证书管理 |

---

## 二、差距总览矩阵

| # | 能力项 | 对应 FlClash 界面位置 | 路线 1 状态 | 路线 1 替代方案 | 对应 `BackendCapabilities` | 路线 2 补齐任务 |
| :-: | :--- | :--- | :--- | :--- | :--- | :--- |
| 1 | 最近请求历史持久化计数与抓包概览（HTTP/失败数） | Dashboard 左下「请求」胶囊 / Requests 右栏「抓包概览」 | 受限（仅瞬时活跃连接，无 HTTP 抓包与完整失败流） | 展示活跃连接派生统计（实时吞吐、分流质量、热点主机），如实标注 HTTP 抓包/失败数受限口径 | `supports_incremental_streams`、`supports_mitm` | `T12`、`T13`、`T14` |
| 2 | DNS 查询实时流与历史计数 | Dashboard 左下「DNS」胶囊 / Requests「DNS」页签 | 受限（无实时流） | 提供主动 `GET /dns/query` 查询与本地查询记录、清缓存快捷入口，标注实时流需路线 2 | `supports_dns_watch` | `T12`、`T13`、`T14` |
| 3 | 内核原生出口探针与 IP 风险/住宅属性 | Dashboard 顶部出口信息卡 | 受限（无内核原生探针与风控库） | 经本地 `mixed-port` 调公开 GeoIP 接口获取出口 IP / 国旗 / 组织（ASN） | 由 `cordd` 统一调度探针并复用结果（`ProbeExitIp` / `ProbeServiceDelay`） | `T13`、`T14` |
| 4 | 精确内核启动运行时长与引擎热启停 | 左侧导航栏底部运行状态 / 仪表盘状态卡及右侧 `ON`/`OFF` 按钮 | 受限（REST 无启动时间戳且不支持独立模式热停引擎） | 以 TUI 会话连接时长近似展示并标注语义；点击 `ON`/`OFF` 提示需路线 2 | `supports_core_uptime`、`supports_engine_control` | `T13`、`T14` |
| 5 | 系统代理（System Proxy）全局桌面开关 | Dashboard 第 2 行中卡 | 已部分实现（无头 Linux 环境代理模式） | 写入 `/etc/profile.d/cordtui-proxy.sh`、`/etc/apt/apt.conf.d/99cordtui-proxy`、`/etc/cordtui/proxy.env`（用户级 `$XDG_CONFIG_HOME/cordtui/proxy.env`）+ 可选 `~/.bashrc` `PROMPT_COMMAND` 钩子 + GNOME `gsettings` 尽力同步；运行中非 Shell 进程仍须开 TUN | 纯宿主机环境控制（独立 `SystemProxyController` 端口） | 已通过 `cordtui sysproxy` / `proxy-env` 实现 |
| 6 | 流量统计 24h 持久化与进程级/分应用白名单 | Traffic 流量统计页（日/周/月与三榜） / 规则分应用 | 采样周期与场景受限 | `TrafficLedger` 在客户端附着期间采样聚合日/周/月与应用/域名/节点三榜（显式标注“附着采样”）；不做桌面分应用白名单 | `supports_persistent_traffic`、`supports_incremental_streams` | `T13`、`T14` |
| 7 | 增量连接流与高并发低开销推送 | Requests 实时连接页 | 受限（每帧全量推送） | 仅在请求/统计页激活时按需订阅 WS `/connections`，切离立即取消 | `supports_incremental_streams` | `T12`、`T13`、`T14` |
| 8 | MITM 抓包控制与详情审查 | Tools → MITM 二级子页 / Requests 抓包概览 | 协议未开放（保留 1:1 入口） | 保留「工具 → MITM」1:1 菜单与子页入口，按 `supports_mitm = false` 展示能力提示与路线 2 解锁说明 | `supports_mitm` | `T12`、`T13`、`T14` |
| 9 | Tailnet / Tailscale 组网面板 | Tools → 核心 → Tailscale 二级子页 | 协议未开放（保留 1:1 入口） | 保留「工具 → 核心 → Tailscale」1:1 子页入口，按 `supports_tailnet = false` 展示能力提示与路线 2 解锁说明 | `supports_tailnet` | `T12`、`T13`、`T14` |
| 10 | 多主题色板与零错位单宽图标兼容 | Tools → 设置（外观主题） / 全局图标与国旗显示 | 客户端持续演进 + 终端差异 | Phase 2.6 `FL-2` 全面禁绝 East Asian Ambiguous/Wide 符号，统一纯单宽 `N`/`Na` 图标；国旗支持 `[CC]` 回退；设置页提供主题与快捷键入口 | 纯 TUI 客户端能力，不依赖后端协议 | Phase 2.6 `FL-2`、`FL-3` |

---

## 三、逐项差距分析与补齐方案

### 1. 最近请求历史持久化计数与「请求」页抓包概览（HTTP / 失败数）

- **① 对应界面位置与表现**
  - FlClash 桌面端 Dashboard 左下 3 胶囊提供「连接 / 请求 / DNS」切换，并在第 4 主页「请求（Requests）」采用双栏布局：左栏切换「连接 / DNS」，右栏汇总「抓包概览（HTTP 抓包数、失败数）、实时吞吐、分流与质量、热点主机」，其中历史请求记录与失败统计在连接关闭后仍可回溯。
- **② 路线 1 受限原因**（对照 [docs/concord-protocol.md](concord-protocol.md) 第一节第 3、4 点）
  - 独立模式 REST 仅提供 `GET /connections` 与 `GET /connections` (WS)，两者均只返回**当前仍在活跃的连接瞬时快照**（`{downloadTotal, uploadTotal, connections: [...]}`），Concord 独立控制器并不在内核中维护跨请求的历史连接表。
  - 路线 1 控制器**不提供 HTTP 应用层抓包事件流与失败连接明细端点**：在两次 1 秒全量快照之间瞬时结束或建连失败的短连接，以及应用层 HTTP 4xx/5xx 失败响应，REST 客户端均无法完整观测；且 TUI 退出或重连后，客户端内存计数随之重置。
- **③ 当前路线 1 的合理降级/替代方案**
  - Dashboard 左下 3 胶囊与 Requests 右栏如实基于实时连接快照派生**实时吞吐、分流与质量（直连/代理/拒绝及规则命中分布）与热点主机排行**。
  - 对「抓包概览」中的 **HTTP 抓包数 / 失败数**，在路线 1 明确区分可观测派生口径（例如仅反映快照观测到的规则拒绝/受限状态，并对 HTTP 应用层抓包标注需路线 2 `supports_mitm` 与增量事件流解锁），绝不以活跃连接数冒充 HTTP 抓包数或虚报历史持久化请求数。
- **④ 路线 2 对应的补齐接口与任务编号**
  - **补齐接口**：通过原生 JSON-RPC 2.0 的 `connection.watch` 与 `events.watch`（均属 `Resync` 流，配合 `$/credit` 背压与单调 `seq`）由 `cordd` 在后台常驻消费并维护有界环形历史请求表与连接结果统计；进一步结合 `supports_mitm = true` 解锁应用层 HTTP 抓包计数与失败详情。
  - **对应任务**：`T12`（`crates/concord-ipc` 协议与流订阅）、`T13`（`crates/cordd` 常驻聚合与持久化环形缓冲）、`T14`（`crates/backend-daemon` 接入与 UI 能力解锁）。

---

### 2. 「DNS 查询」实时流与历史计数（Dashboard 胶囊 / Requests DNS 页签）

- **① 对应界面位置与表现**
  - FlClash 桌面端 Dashboard 左下 3 胶囊包含「DNS」入口，第 4 主页「请求（Requests）」左栏提供「DNS」页签，用于持续观察每一次域名解析的请求类型（A/AAAA/HTTPS 等）、命中的上游 DNS 服务器、Fake-IP / 真实 IP 应答及解析耗时。
- **② 路线 1 受限原因**（对照 [docs/concord-protocol.md](concord-protocol.md) 第一节第 3、4 点）
  - 路线 1 的 REST 接口仅提供**按需单次主动探测**端点 `GET /dns/query?name=<domain>&type=<A|AAAA|...>`；四个流式 WebSocket 端点仅覆盖 `/traffic`、`/memory`、`/connections`、`/logs`，**不存在**内核级实时 DNS 查询事件推送流，因此无法实时捕获代理流量触发的每次 DNS 查询。
  - `BackendCapabilities::rest_standalone()` 中 `supports_dns_watch` 为 `false`。
- **③ 当前路线 1 的合理降级/替代方案**
  - 在 Dashboard「DNS」胶囊、Requests「DNS」页签与「工具 → 核心 → DNS」二级子页提供「主动 DNS 查询」（调用 `CoreBackend::dns_query` → `GET /dns/query`）、客户端本地查询历史记录以及一键清理 DNS / Fake-IP 缓存操作（`POST /cache/dns/flush`、`POST /cache/fakeip/flush`）；对「全流量实时 DNS 流」清晰标注需路线 2 支持，不以空列表误导用户。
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
  - **补齐接口**：已由 `cordd`（`crates/cordd/src/probe.rs`）提供统一的出口探针与服务延迟调度，通过 `ctl.sock` 的 `ProbeExitIp` / `ProbeServiceDelay` / `LocalIntranetIp` 向多客户端复用探测结果，避免多 TUI 会话重复发外部请求（商业 IP 风控/住宅评级仍保持不做伪造）。
  - **对应任务**：`T13`（`cordd` 统一探针调度与缓存）、`T14`（`backend-daemon` 对接与 UI 增强展示）。

---

### 4. 精确内核启动运行时长与核心引擎热启停

- **① 对应界面位置与表现**
  - FlClash 桌面端左侧导航栏底部与 Dashboard 状态卡实时展示内核自启动以来的精确运行时长（如 `02:14:35` 或 `3d 04:12`），关闭重新打开客户端窗口后计时连续不归零；Dashboard 状态卡右侧 `ON`/`OFF` 纯色块按钮支持一键热停/重启核心引擎。
- **② 路线 1 受限原因**（对照 [docs/concord-protocol.md](concord-protocol.md) 第一节第 3 点）
  - 独立模式下 `GET /version` 仅返回 `{"meta": true, "version": "vX.Y.Z"}`，`GET /configs` 仅返回通用运行配置项，REST 控制器不暴露内核进程启动时间戳（`started_at`）或运行时长字段，也不提供热停/重启引擎的 REST 端点。
  - 在远端或权限隔离场景下，`cordtui` 仅通过 HTTP/WS 通信，不应依赖跨用户扫描 `/proc/<pid>` 获取 `concord` 进程启动时间。
- **③ 当前路线 1 的合理降级/替代方案**
  - 路线 1 下在侧边栏底部与状态卡以 **TUI 会话已连接时长** 展示并明确标注语义；点击右侧 `ON`/`OFF` 按钮时提示「独立模式不支持热停核心，请切换至路线 2 守护进程模式」。
- **④ 路线 2 对应的补齐接口与任务编号**
  - **补齐接口**：在路线 2 中 `concord` 作为 `cordd` 直接托管的子进程启动（[docs/concord-protocol.md](concord-protocol.md) 第二节第 1、3 点，`engine.start` / `engine.stop` / `engine.state` 生命周期由 `cordd` 掌握），`cordd` 记录精确启动时间戳 `started_at_unix` 并通过 `/run/cordtui/ctl.sock` 透传给所有附着客户端，由 `BackendCapabilities::supports_core_uptime` 与 `supports_engine_control` 分别解锁精确运行时长与仪表盘 `ON`/`OFF` 核心启停控制。
  - **对应任务**：`T13`（`cordd` 记录子进程及引擎 `started_at_unix` 与启停控制）、`T14`（`backend-daemon` 透传精确内核运行时长与 `start_engine` / `stop_engine`）。

---

### 5. 系统代理（System Proxy）全局桌面开关

- **① 对应界面位置与表现**
  - FlClash 桌面端 Dashboard 第 2 行包含「系统代理（System Proxy）」一键切换卡，并在「工具 → 网络」提供独立开关与命令行快捷控制，将 Allow LAN 开关收纳在 Row 3 左一「内网 IP」卡底部，1:1 复刻桌面版布局。
- **② 路线 1 边界与内核限制**
  - `cordtui` 主要面向**无头 Linux Server**，操作系统没有统一的全局代理注册表可热推给已启动的任意进程；Concord REST 接口本身也不修改宿主机代理环境变量。
  - 因此，即使开启了环境级系统代理，**已经启动且非 Bash 交互式的后台守护进程（Daemon）仍不会自动读取新环境变量**，需要透明接管全部流量时仍须开启 **TUN**（`PATCH /configs` 修改 `tun.enable`）。
- **③ 当前已落地的无头 Linux 系统代理方案**
  - **系统级**（`root` 运行）：原子写入/移除 `/etc/profile.d/cordtui-proxy.sh`、`/etc/apt/apt.conf.d/99cordtui-proxy`（目录存在时）与 `/etc/cordtui/proxy.env`（目录存在时），权限 `0644`（不含任何 secret），默认 `no_proxy` 排除回环与 RFC1918 私网。
  - **用户级**：原子写入/移除 `$XDG_CONFIG_HOME/cordtui/proxy.env`。
  - **空闲 Bash 会话热同步**：提供 `cordtui sysproxy install-hook` / `uninstall-hook`，向 `~/.bashrc` 幂等安装带标记的轻量 `PROMPT_COMMAND` 钩子，已开着的 Bash 窗口回车一次即自动 `source` / `unset` 同步。
  - **桌面环境可选联动**：若检测到 `DISPLAY`/`WAYLAND_DISPLAY` 且存在 `gsettings`，尽力同步 `org.gnome.system.proxy`（失败静默降级不阻塞无头服务器）。
  - **CLI 与 TUI 入口**：`cordtui sysproxy <on|off|status|install-hook|uninstall-hook>`、`cordtui proxy-env [--port N] [--unset]`、Dashboard Row 2 中卡、「工具 → 网络」以及命令面板 `sysproxy on/off/toggle`。
- **④ 路线 2 演进方向**
  - 系统代理目前保持独立的宿主机环境控制端口（`SystemProxyController`），在路线 1 与路线 2 均可用；后续可按需进一步将系统级代理文件写入收敛至特权辅助流程。

---

### 6. 「流量统计」客户端附着采样 vs 24h 全天候持久化与分应用白名单

- **① 对应界面位置与表现**
  - FlClash 桌面端第 5 主页「流量统计（Traffic）」提供日/周/月时间维度切换、上下行总量占比、堆叠柱图以及「应用 / 域名 / 节点」三榜排行；同时桌面端还提供分应用代理白名单/黑名单（如跳过指定桌面 App）。
- **② 路线 1 受限原因**（对照 [docs/concord-protocol.md](concord-protocol.md) 第一节第 3、4 点与 [docs/roadmap.md](roadmap.md) 第 2 节）
  - 路线 1 下没有后台常驻的 `cordd` 聚合服务，独立模式 Concord REST 控制器本身不提供历史日/周/月流量分桶存储，也不提供跨时间的按应用/域名/节点累计流量聚合端点；`/connections` 快照虽可携带内核识别的进程元数据（依赖 `find-process-mode`），但仅覆盖当前活跃连接。
  - 因此，一旦 `cordtui` 退出或 SSH 断开，客户端侧无法获知断线期间经过内核的流量分布；同时无头 Linux Server 场景已明确将「桌面分应用白名单」划出范围（[docs/roadmap.md](roadmap.md) 第 2 节）。
- **③ 当前路线 1 的合理降级/替代方案**
  - 在 Phase 2.6 `FL-1` / `FL-3` 中，由 `crates/domain` 提供纯内存/可序列化聚合引擎 **`TrafficLedger`**，在 **TUI 客户端附着运行期间**根据 `/traffic` 与 `/connections` 快照按日/周/月分桶并实时统计总量占比、堆叠柱图与「应用 / 域名 / 节点」三榜。
  - 界面必须显式标注当前为**「客户端附着采样」**口径（明确提示退出 TUI 后不计入后台离线流量），避免用户误以为是 24h 内核全天候账单。
  - 分应用规则继续由 Connections 进程字段展示、`GET /rules` / `PATCH /rules/disable` 以及 `overrides.yaml` 自定义 `PROCESS-NAME` 规则承接。
- **④ 路线 2 对应的补齐接口与任务编号**
  - **补齐接口**：路线 2 中由 `systemd` 常驻托管的 `cordd` 在后台 24h 持续消费 `traffic.watch` 与 `connection.watch` 增量流，将日/周/月分桶及「应用 / 域名 / 节点」三榜周期性原子持久化至 `<state_dir>/traffic_ledger.json`；由 `BackendCapabilities::supports_persistent_traffic = true` 解锁流量统计页 `24h 持久化` 徽章与跨重启历史查询（仍不引入桌面 GUI 分应用白名单耦合）。
  - **对应任务**：`T13`（`cordd` 24h 后台连接与流量持久化聚合）、`T14`（`backend-daemon` 暴露历史流量账本查询接口）。

---

### 7. 增量连接流与高并发低开销推送

- **① 对应界面位置与表现**
  - FlClash 桌面端连接管理页在高并发连接下（数百至数千条连接）仍能平滑更新新增/变化/关闭的连接条目，保持低 CPU 与低内存占用。
- **② 路线 1 受限原因**（对照 [docs/concord-protocol.md](concord-protocol.md) 第一节第 4 点与 [docs/architecture.md](architecture.md) 第 4 节）
  - 独立模式下的 `GET /connections` (WS) 默认每秒推送一次**完整的全量连接表 JSON**，无增量 Diff，也没有消费端背压协商机制。连接数激增时，序列化与反序列化全量快照会带来额外 CPU/带宽开销。
  - `BackendCapabilities::rest_standalone()` 中 `supports_incremental_streams` 为 `false`。
- **③ 当前路线 1 的合理降级/替代方案**
  - 严格执行按需订阅策略（见 [docs/architecture.md](architecture.md) 第 5 节与 `AGENTS.md` 第 4.2 节）：仅在用户切入「请求（Requests）」或「流量统计（Traffic）」等需要实时连接快照的页面时开启 `/connections` WebSocket，切离页面立即触发 `StreamSubscription` 的 `CancellationToken` 关闭流；页面内支持 `Space` 暂停刷新、50ms 渲染节流与本地过滤缓存，确保空闲及其他页面 CPU < 1%。
- **④ 路线 2 对应的补齐接口与任务编号**
  - **补齐接口**：原生 JSON-RPC 2.0 `connection.watch` 流（`Resync` 策略）配合 `$/credit` 消费端额度背压控制与溢出重同步机制（[docs/concord-protocol.md](concord-protocol.md) 第二节第 4 点），通过 `BackendCapabilities::supports_incremental_streams = true` 启用增量更新路径。
  - **对应任务**：`T12`（`concord-ipc` 实现 `$/credit` 背压与 `Resync` 状态机）、`T13`（`cordd` 增量状态扇出）、`T14`（`backend-daemon` 对接增量连接流）。

---

### 8. MITM 抓包控制与详情审查（工具 → MITM）

- **① 对应界面位置与表现**
  - FlClash 桌面端第 6 主页「工具（Tools）」设有独立 **MITM** 分组与二级子页，提供 MITM 开关、CA 证书管理以及 HTTPS 解密后的请求/响应头与报文审查，并与「请求」页抓包概览联动。
- **② 路线 1 受限原因**（对照 [docs/concord-protocol.md](concord-protocol.md) 第一节与 [docs/roadmap.md](roadmap.md) 第 2 节）
  - 路线 1 独立模式 REST/WS 接口不包含 MITM 会话事件流与证书/捕获控制端点；`BackendCapabilities::rest_standalone()` 中 `supports_mitm` 为 `false`。
- **③ 当前路线 1 的合理降级/替代方案**
  - **保留 FlClash 1:1 入口**：在「工具 → MITM」保留完整分组菜单项与二级子页骨架，不隐藏该页面入口；进入子页后根据 `BackendCapabilities::supports_mitm == false` 明确展示「当前为路线 1 独立模式，MITM 抓包与证书管理需切换至路线 2（`cordd` + 原生 JSON-RPC 2.0）解锁」的状态提示，并引导基础排障跳转至「工具 → 核心 → 日志」与「请求」页。
- **④ 路线 2 对应的补齐接口与任务编号**
  - **补齐接口**：通过路线 2 原生 JSON-RPC 2.0 扩展能力协商（`core.hello` 能力集）并由 `BackendCapabilities::supports_mitm = true` 无缝激活「工具 → MITM」二级子页控制项与「请求」页抓包明细。
  - **对应任务**：`T12`（协议协商与 schema 契约）、`T13`（`cordd` 流转发与权限隔离）、`T14`（`backend-daemon` 能力透传与 TUI 视图接入）。

---

### 9. Tailnet / Tailscale 组网面板（工具 → 核心 → Tailscale）

- **① 对应界面位置与表现**
  - FlClash 桌面端第 6 主页「工具 → 核心」子分组内包含 **Tailscale** 二级子页，用于查看虚拟组网本机节点在线状态、对端 Peer 列表、中继/直连路径与子网路由状态。
- **② 路线 1 受限原因**（对照 [docs/concord-protocol.md](concord-protocol.md) 第一节与 [docs/roadmap.md](roadmap.md) 第 2 节）
  - 路线 1 的 REST/WS 控制面不暴露 `mesh.watch` 或 Tailnet 状态查询端点；`BackendCapabilities::rest_standalone()` 中 `supports_tailnet` 为 `false`。
- **③ 当前路线 1 的合理降级/替代方案**
  - **保留 FlClash 1:1 入口**：在「工具 → 核心 → Tailscale」保留完整菜单入口与二级子页，依据 `BackendCapabilities::supports_tailnet == false` 展示能力受限说明与路线 2（`cordd` + `mesh.watch`）解锁指引；若用户在配置文件中自行启用了内核底层组网配置，仍可通过「配置」管理与「工具 → 核心 → 日志」观察运行状态。
- **④ 路线 2 对应的补齐接口与任务编号**
  - **补齐接口**：原生 JSON-RPC 2.0 `mesh.watch` 流（`Latest` 策略，见 [docs/concord-protocol.md](concord-protocol.md) 第二节第 4 点）与 `core.hello` 能力协商，经 `BackendCapabilities::supports_tailnet = true` 直接激活「工具 → 核心 → Tailscale」实时面板。
  - **对应任务**：`T12`（`mesh.watch` 协议支持）、`T13`（`cordd` 状态缓存与扇出）、`T14`（`backend-daemon` 接入与 Tailnet 视图渲染）。

---

### 10. 多主题色板与零错位单宽图标兼容

- **① 对应界面位置与表现**
  - FlClash 桌面端在「工具 → 设置」提供多套视觉主题色板、语言与快捷键配置，并在导航、卡片标题与节点列表中使用图标与国旗标识。
- **② 路线 1 / 终端环境受限原因**
  - 该项不属于 Concord 内核协议限制，而属于 **SSH / 多终端模拟器的 Unicode 宽度与字体渲染差异边界**：
    - 在不同终端（`xterm`、`tmux`、`screen`、Windows Terminal、iTerm2、常见 Linux SSH 终端）中，East Asian Ambiguous（`A`）、Wide（`W`）字符以及偏门几何/符号字形（如 `⊞`/`◎`/`▤`/`⇄`/`⚙`/`⌫`/`⚡`/`●`）在不同字体与 `CJK Ambiguous Width` 设置下会被渲染为 1 列、2 列或缺失方块，导致 TUI 卡片边缘对齐破坏与视觉错位；
    - 区域指示符国旗 Emoji（Regional Indicator Symbols）在无彩色 Emoji 字体或旧终端下同样存在错位风险。
- **③ 当前路线 1 的合理降级/替代方案**
  - **零错位单宽图标体系（Phase 2.6 `FL-2`）**：全面禁绝 East Asian Ambiguous/Wide 与缺失字形符号（如 `⊞`/`◎`/`▤`/`⇄`/`⚙`/`⌫`/`⚡`/`●`），统一收口为严格单宽（`N`/`Na`、`unicode_width == 1`）的图标符号集，配合无硬边框纯色块浮起卡片美学，保证各类 SSH 终端下 0 错位、0 乱码。
  - **国旗与主题色板**：出口与节点国旗支持在受限终端优雅回退为两位 ISO 国家码（`[US]`、`[JP]`、`[SG]`、`[HK]`）；主题色板集中收敛于 `crates/tui/src/theme.rs`，在「工具 → 设置 → 主题」提供统一入口与扩展能力。
- **④ 后续演进路径**
  - 更多视觉主题色板与 256 色降级选项属于纯客户端 UI 演进，不阻塞路线 2，并与路线 2 新增视图（实时 DNS 流、MITM、Tailscale）共享同一套单宽图标与主题令牌。

---

## 四、开发与验收时的能力门控约定

1. **禁止硬编码后端类型**：`crates/tui` 仅读取 `CoreBackend::capabilities()` 返回的 `BackendCapabilities`，严禁通过“是否 REST 后端”写分支逻辑。
2. **保留 1:1 入口并如实标注降级语义**：对于路线 1 受限但属于 FlClash 六大主页架构的入口（「工具 → MITM」、「工具 → 核心 → Tailscale」），保留 1:1 导航入口并按 `BackendCapabilities` 展示路线 2 解锁提示；对于路线 1 降级采样数据（会话时长、客户端附着采样 `TrafficLedger`、活跃连接派生的抓包概览、公开 GeoIP 探测结果），文案必须准确反映数据来源，绝不在 UI 上伪装成内核原生持久化数据。
3. **路线 2 能力解锁状态**：Phase 3（`T12`~`T14`）已完整交付 `crates/concord-ipc`、`crates/cordd` 与 `crates/backend-daemon`，在切换至 `backend.mode = "daemon"`（或 `--backend-mode daemon --socket /run/cordtui/ctl.sock`）后，本文档第 1~4、6~9 项受限能力已按 `BackendCapabilities::daemon_native()` 全数解锁并通过远端真机验证；规则启禁用因上游原生 IPC 无 `rule.disable` 方法，在路线 1（REST）保持可用，在路线 2 返回明确 `Unsupported("rule disable")` 提示。
