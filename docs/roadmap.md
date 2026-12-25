# 项目规划（Roadmap）

## 1. 项目定位

`cordtui` 是一款面向无头 Linux Server 场景的现代终端代理客户端，基于 Rust (`ratatui` + `crossterm` + `tokio`) 构建，驱动上游 Concord 内核运行。

- **协议与归属**：采用 `GPL-3.0-or-later` 开源协议，为独立开源项目，与 Concord 及 FlClash 官方无隶属关系。
- **核心目标**：
  - 在无桌面环境的 Linux 服务器上，复刻 FlClash 核心代理管理能力；
  - 提供类 Codex / OpenCode 级别的现代终端交互：全鼠标点击/滚轮支持、常用快捷键、命令面板、弹窗表单；
  - 退出 TUI 或 SSH 断线不影响后台代理和 TUN 持续运行；
  - 上游 Concord 内核零侵入，支持低成本跟踪上游内核补丁。

## 2. 范围边界

### 纳入范围
- **6 大主页面（1:1 复刻 FlClash 信息架构，支持中英双语热切换与纯单宽零错位图标）**：
  - **仪表盘**：运行状态、右侧 `ON`/`OFF` 核心启停按钮（路线 2）、出口 IP 与归属组织、代理模式切换（Rule / Global / Direct）、系统代理（无头 Linux 环境代理）与 TUN 开关、Braille 实时上下行波形与总流量、内网 IP/Allow LAN、2×2 服务延迟探针、内存占用、3 胶囊（连接/请求/DNS）与策略组快捷卡。
  - **代理**：横向策略组胶囊、多列高密度节点卡（单击直接切换）、单节点与整组并发延迟测试、排序、模糊搜索、定位与取消固定。
  - **配置**：3 列订阅卡片（流量/到期进度条）、本地 YAML 与 HTTP 订阅导入、多 Profile 切换、覆写合并与控制器锁定/剥离、`concord -t` 预校验告警展示与热重载。
  - **请求**：双栏分析台（活跃连接过滤/排序/断开、主动 DNS 查询与路线 2 `dns.watch` 全流量实时流；右栏抓包概览、实时吞吐、分流质量与热点主机）。
  - **流量统计**：日/周/月周期切换、堆叠柱图与「应用 / 域名 / 节点」三榜（路线 1 附着采样，路线 2 由 `cordd` 提供 24h 持久化账本）。
  - **工具**：分组菜单与二级子页——资源（规则与代理集/规则集/Geo 更新）、核心（网络热改、DNS、实时日志流、路线 2 Tailscale 面板）、路线 2 MITM（抓包开关、CA 生成与交换记录）及设置（中英双语、主题、快捷键、备份）。
- **无头服务器运维与部署**：全套非交互 CLI 子命令（`status` / `mode` / `switch` / `tun` / `sysproxy` / `proxy-env` / `profile` / `upgrade` / `uninstall`）、一键安装脚本及 `systemd` 4 个服务单元模板（`concord.service`、`cordd.service`、`cordtui-update.service`、`cordtui-update.timer`）。

### 明确不纳入范围
- 桌面/移动端专属功能：系统托盘图标、桌面通知、分应用白名单、GUI 主题字体缩放、WebDAV 同步。
- 修改 Concord 内核源码或内嵌 Flutter/Web 运行时。
- 路线 1 独立模式下不强行模拟 MITM 抓包详情与 Tailscale 面板（二者均已在 Phase 3 路线 2 中通过原生 IPC 与 `BackendCapabilities` 正式解锁，详见 [docs/route1-gaps.md](route1-gaps.md)）。

## 3. 分阶段里程碑与可执行任务队列

### Phase 0：工程基建与规范（已完成）
- [x] 项目规划、架构设计、实现方案、Concord 协议速查、快捷键规范与 `AGENTS.md`。
- [x] Rust Cargo Workspace 目录布局与各 Crate 编译骨架。
- [x] `LICENSE`、`THIRD_PARTY_NOTICES.md`、`CONTRIBUTING.md`、`CHANGELOG.md`、`.editorconfig`、`.gitignore`、`systemd` 模板、GitHub Actions CI/Release 配置。

---

### Phase 1：路线 1 最小闭环（v0.1.0 MVP）

> **接手 Agent 按 `T1 → T7` 顺序推进，每个任务独立提交 PR/Commit 并附带单测；每完成一项并通过验收后，必须在收尾提交中同步将对应条目勾选为 `- [x]` 并更新 `AGENTS.md` 的当前阶段进度。**

- [x] **T1 — 完善 `crates/domain` 模型与 `CoreBackend` Trait**
  - 交付：补全所有领域结构体（`ProxyCatalog`、`GeneralConfig`、`TrafficSample`、`MemorySample`、`ConnectionSnapshot`、`LogEntry`、`RuleItem`、`ProviderCatalog`）与 `CoreBackend` Trait + `MockBackend`（供测试使用）。
  - DoD：零网络与 UI 依赖；`cargo test -p cordtui-domain` 全绿。
- [x] **T2 — 实现 `crates/backend-rest` HTTP 客户端与 WS 流**
  - 交付：实现 [docs/concord-protocol.md](concord-protocol.md) 第一节中的全部核心 REST 方法及 `/traffic`、`/memory`、`/connections`、`/logs` WebSocket 订阅（含断线指数退避重连与 `CancellationToken` 清理）。
  - DoD：基于本地 mock HTTP/WS server 的集成测试全绿；所有 JSON 解析对未知字段宽容处理。
- [x] **T3 — 实现 `crates/tui` 核心运行时、事件循环与 `HitMap`**
  - 交付：终端初始化/安全恢复（含 `panic::set_hook`）、零空转 `tokio::select!` 事件循环（50ms 渲染节流）、`AppState` / `Action` / `Effect` 单向数据流、`HitMap` 鼠标命中与双点击检测、顶栏/Tab 栏/底栏骨架。
  - DoD：使用 `ratatui::backend::TestBackend` 验证键盘切 Tab、鼠标点击 Tab、弹窗遮罩拦截与正常退出。
- [x] **T4 — 实现页面 1（Overview）与页面 2（Proxies）**
  - 交付：概览页（实时速率 `Sparkline`、流量统计、内存、Mode/TUN 快捷切换）+ 节点页（左策略组/右节点、切换、并发测速 `Semaphore(16)`、排序、`/` 过滤、鼠标点击/双击/滚轮）。
  - DoD：批量测速期间 UI 事件响应延迟 < 50ms；单测覆盖排序、过滤与状态更新。
- [x] **T5 — 实现页面 5（Logs）与基础页面 6（Settings）**
  - 交付：日志页（按需订阅、2000 条 `VecDeque` 环形缓冲、级别着色与过滤、`Space` 暂停、`/` 搜索）+ 设置页（`mode`/`tun`/`allow-lan`/`ipv6`/`log-level`/`mixed-port` 热修改与清理 DNS/Fake-IP 缓存）。
  - DoD：切离日志页后 WebSocket 连接自动关闭（单测验证 cancellation）。
- [x] **T6 — 实现 `crates/app` 配置加载与装配入口**
  - 交付：`$XDG_CONFIG_HOME/cordtui/app.toml` 读写、CLI 参数（`--controller`、`--secret`、`--config`）、文件日志（不污染终端）、组装 `RestBackend` 并启动 TUI。
  - DoD：配合本机 `concord run` 完成端到端联调验收。
- [x] **T7 — MVP 性能与质量验收（打 `v0.1.0`）**
  - 验收指标：空闲 CPU < 1%、常驻内存 < 15 MB、退出 TUI 后代理不受影响、`fmt`/`clippy`/`test` 与脱敏检查全绿。

---

### Phase 2：完整复刻与运维增强（v0.2.0）
- [x] **T8 — 实现 `crates/profile-store`**：多订阅下载（解析 `Subscription-Userinfo`）、本地 YAML 导入、全局覆写合并（保护 `external-controller` 与 `secret`）、`concord -t` 预校验、原子替换并触发 `PUT /configs` 热重载。
- [x] **T9 — 实现页面 3（Profiles）与页面 4（Connections）**：多配置管理、导入弹窗、校验告警弹窗、实时连接表（按需订阅、过滤/排序/单条与全量断开）。
- [x] **T10 — 完善页面 6（Resources & Rules）+ 命令面板（`Ctrl+P` / `:`）**：代理集/规则集更新、Geo 更新、规则查看与禁用切换、模糊搜索命令面板与帮助浮层。
- [x] **T11 — 非交互 CLI 子命令**：`cordtui status`、`cordtui mode <rule|global|direct>`、`cordtui switch <group> <node>`、`cordtui tun <on|off>`、`cordtui profile update`。

---

### Phase 2.5：FlClash 桌面级视觉与交互重构（路线 1 体验打磨）

> **说明**：在路线 1 既有功能闭环基础上，对标 FlClash 桌面端完成视觉层次、信息密度与鼠标/双语交互重构；路线 1 协议层受限项统一登记于 [docs/route1-gaps.md](route1-gaps.md)，留待 Phase 3 按 `BackendCapabilities` 补齐。每项子任务须经代码与测试验收后方可勾选为 `- [x]`。

- [x] **UI-1 — 路线 1 差距建档与探针/双语契约补齐**
  - 交付：新增路线 1 能力差距文档 [docs/route1-gaps.md](route1-gaps.md)；在 `crates/domain`、`crates/backend-rest`、`crates/app` 补齐出口 IP 探测（含国旗 Emoji / `[CC]` 回退与归属组织）、本机内网 IP 获取、2×2 服务延迟探针及中英双语配置契约。
  - DoD：保持 Crate 依赖边界零违规；`domain`/`backend-rest`/`app` 新增单测与契约测试全绿。
- [x] **UI-2 — FlClash 暖碳黑主题、双语热切换、侧边导航与 Dashboard 重构**
  - 交付：`crates/tui` 重构为 FlClash 暖碳黑 + 琥珀橙 TrueColor 分层主题、支持中英双语（`zh-CN`/`en-US`）热切换、左侧垂直导航栏（含底部实时上下行速率与运行状态），以及 Dashboard 4 行完整卡片网格（含 Braille 实时速率波形、2×2 服务探针、Allow LAN + Mixed Port 快捷卡与 2 列策略组快捷卡）。
  - DoD：不破坏事件驱动 50ms 渲染节流与空闲 CPU < 1% 红线；核心组件均注册 `HitMap`。
- [x] **UI-3 — 全页面视觉与交互统一重构及 `TestBackend` 集成测试**
  - 交付：`crates/tui` 全页面视觉与交互统一升级——Proxies 顶部策略组胶囊 + 多列节点卡片网格 + **鼠标单击直接切换**、Profiles 2 列订阅卡片带流量/到期进度条、Connections / Logs / Tools(Settings) / 悬浮命令面板与弹窗统一样式，并补齐覆盖新布局与鼠标交互的全套 `TestBackend` 集成测试。
  - DoD：键盘与鼠标操作完全对等，弹窗遮罩反向命中拦截验证通过，`cargo test -p cordtui-tui` 全绿。
- [x] **UI-4 — Workspace 门禁验收与远端 AMD Linux 实机全链路实测**
  - 交付：通过全 Workspace 格式化/静态检查/测试/脱敏门禁，并在远端 AMD Linux 虚拟机使用真实订阅完成全链路实测（验证新 FlClash UI 渲染、国旗/出口 IP/2×2 服务延迟探针、鼠标单击切节点、中英双语热切换及 T7 空闲 CPU < 1%、内存 < 15 MB 性能指标）。
  - DoD：全链路实测报告确认无回归，同步更新任务勾选状态与交接文档。

---

### Phase 2.6：FlClash 1:1 六大页面功能对齐与零错位图标重塑

> **说明**：承接 Phase 2.5 的视觉与交互基础，按 FlClash 真实 6 大主页面结构完成功能与信息架构 1:1 对齐，并彻底根治跨终端模糊宽/缺失字形导致的错位与乱码问题；6 大页面在路线 1 下的精确能力边界及路线 2 解锁映射详见 [docs/route1-gaps.md](route1-gaps.md)。

- [x] **FL-1 — 领域层请求分析与流量统计聚合引擎及文档同步**
  - 交付：在 `crates/domain` 补齐请求分析模型（分流与质量统计、热点主机排行、DNS 查询记录）与流量统计聚合引擎（`TrafficLedger`：支持日/周/月时间分桶，以及应用/域名/节点三榜聚合），并同步更新路线规划、路线 1 能力边界与交接文档。
  - DoD：严格遵守 `domain` 零网络/零 UI/零文件系统 I/O 边界；新增聚合与统计单测全绿。
- [x] **FL-2 — 终端零错位单宽图标体系重设计**
  - 交付：全面禁绝 East Asian Ambiguous/Wide 与常见终端缺失字形符号（如 `⊞`/`◎`/`▤`/`⇄`/`⚙`/`⌫`/`⚡`/`●`），在 `crates/tui` 建立统一纯单宽 `N`/`Na` 符号图标表，并结合无硬边框纯色块浮起卡片美学重构视觉基元。
  - DoD：图标注册表与渲染测试校验所有图标 `unicode_width == 1` 且不含 Ambiguous/Wide 符号，跨终端列宽零错位。
- [x] **FL-3 — 1:1 复刻 FlClash 全部 6 大主页面与 `TestBackend` 集成测试**
  - 交付：完整实现 FlClash 6 大主页面及其键盘/鼠标对等交互——① **仪表盘**（含 3 胶囊连接/请求/DNS 切换）、② **代理**（4/3/2/1 列高密度节点卡 + 单击切换）、③ **配置**（3 列紧凑卡片）、④ **请求**（双栏：连接/DNS + 抓包概览/实时吞吐/分流质量/热点主机）、⑤ **流量统计**（日/周/月 + 总量占比 + 堆叠柱图 + 应用/域名/节点三榜）、⑥ **工具**（分组菜单 + 二级子页：资源 / 核心[网络·DNS·日志·Tailscale] / MITM / 设置[语言·主题·快捷键·备份]），按 `BackendCapabilities` 优雅展示路线 2 待解锁能力，并补齐覆盖 6 大页面与二级子页的全套 `TestBackend` 集成测试。
  - DoD：保持事件驱动 50ms 节流与按需流取消红线；`cargo test -p cordtui-tui` 全绿。
- [x] **FL-4 — Workspace 门禁验收与远端 AMD Linux 真机 6 大页面全链路实测**
  - 交付：通过全 Workspace 格式化/静态检查/测试/脱敏门禁，在远端 AMD Linux 真机使用真实订阅完成 6 大主页面全链路实测，重点验证 0 模糊宽/乱码字符、真实 DNS 查询、热点主机、流量统计、节点单击切换、工具二级子页以及 T7 空闲 CPU < 1% / 内存 < 15 MB 性能指标。
  - DoD：实测无回归并形成验收记录，同步勾选 Phase 2.6 任务状态与交接文档。

---

### Phase 3：路线 2 原生守护进程演进（v0.3.0+，已完成）
- [x] **T12 — 新增 `crates/concord-ipc`**：实现 `concord-ipc/1` 双向 HMAC 握手、4 字节小端帧、JSON-RPC 2.0 请求/取消（`$/cancel`）、`$/credit` 背压流、44 个核心方法强类型 DTO 与上游 `schema/api.json` 契约测试。
- [x] **T13 — 新增 `crates/cordd`**：守护进程托管 `concord` 子进程与 `profile-store`（宿主模式剥离外部控制器），实现 `seq` 四步状态同步与 `Resync` 自愈、`source: replay` 快速恢复、24h 持久化 `TrafficLedger`、按需引用计数流扇出、后台定时更新订阅与 `/run/cordtui/ctl.sock` 多客户端控制面。
- [x] **T14 — 新增 `crates/backend-daemon` 与 TUI/CLI/部署收口**：实现 `CoreBackend` 与 `ProfileStore` 远程代理对接 `ctl.sock`，按 `BackendCapabilities` 解锁精确内核运行时长、`dns.watch` 实时流、24h 持久化流量报表、原生探针、MITM 与 Tailnet 视图，并补齐 `cordd.service`、`install.sh --backend daemon`、`release.yml` 与 `upgrade`/`uninstall` 支持。
