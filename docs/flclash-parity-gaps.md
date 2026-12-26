# FlClash 功能与 UI 选项差距对照及接手指南

本文档系统记录 `cordtui`（单一 `cordd` 守护进程架构）相对于同级目录参考源码 `../FlClash` 的**全部功能与界面选项差异**，并给出可立即执行的 **Phase 4 对标任务队列**，供后续 AI Agent 在零额外上下文的前提下直接接手开发。

---

## 0. 给新接手 Agent 的快速启动说明

1. **基线信息**
   - `cordtui` 基线：`main` @ `743003e`（7-crate Workspace：`domain` / `concord-ipc` / `cordd` / `backend-daemon` / `profile-store` / `tui` / `app`）。
   - `FlClash` 参考源码：`../FlClash` @ `3bd22c49`（核心视图位于 `../FlClash/lib/views/`）。
   - 上游 Concord 协议契约：`crates/concord-ipc/tests/fixtures/concord_api_schema.json`（与 [docs/concord-protocol.md](concord-protocol.md) 对齐）。
2. **动手前必读**
   - 工程规范与强制依赖禁区矩阵：[AGENTS.md](../AGENTS.md)（重点：`unsafe_code = "forbid"`、`tui` 仅依赖 `domain`、零 `unwrap`/`expect`、全单宽 `N`/`Na` 图标、所有交互注册 `HitMap`、按需流退出即取消）。
   - 协议与架构边界：[docs/architecture.md](architecture.md)、[docs/concord-protocol.md](concord-protocol.md)、[docs/keybindings.md](keybindings.md)。
3. **开工原则**
   - **只读取/参照 `../FlClash` 设计，禁止直接修改 `../FlClash` 或上游 `concord` 源码。**
   - 从下文「[九、Phase 4 推荐实施队列](#九phase-4-推荐实施队列)」按 `P0 → P3` 挑选任务 ID（如 `FC-1`）开工；**每完成一项并验收后，在本文档与 [docs/roadmap.md](roadmap.md) 同步勾选进度。**
   - 涉及 `concord` 内核能力（如 MITM 选项/模块、Tailscale 配置、DNS/TUN/Sniffer/NTP 覆写、`core.releaseMemory` 等），开工前先核查 `crates/concord-ipc/src/api.rs` 与 `crates/concord-ipc/tests/fixtures/concord_api_schema.json` 确认精确方法名与参数，严禁凭记忆编造字段。
   - **提交前门禁**：`cargo fmt --all -- --check`、`cargo clippy --workspace --all-targets -- -D warnings`、`cargo test --workspace` 与隐私脱敏检查；使用 `git commit -s` 并附 `Co-authored-by`。

### 判定口径与图例

| 状态标记 | 含义 |
| :--- | :--- |
| **已实现** | 核心能力与交互已落地（TUI 字符界面已做合理等价适配） |
| **部分实现** | 主干已存在，但缺少部分菜单项、弹窗、字段、交互或口径指标 |
| **完全缺失** | `cordtui` 当前无对应视图、设置项或交互入口 |
| **交互差异** | 功能已具备，但操作路径与 `FlClash` 不同（如按钮代替隐式二次点击） |
| **不适用** | 桌面 GUI / 移动端 / Android 专属特性，不适用于无头 Linux TUI |

---

## 一、最高优先级差距总览（6 大核心缺口）

1. **MITM 与 Tailscale 子页未补齐**：`Tools` 菜单虽列出了 5 项 MITM 入口（`index 5..=9`），但当前 `crates/tui/src/state.rs:1666-1678` 将其**全部路由到同一个 `render_mitm` 视图**；主机名白名单、4 项 MITM 选项、模块管理/脚本运行、CA 安装/导出/删除/重生成均缺失。Tailscale 缺全部节点配置、入站端口、Control URL/AuthKey、登出及 Peer 详情/Ping。
2. **核心配置覆写页缺失（`views/config/*`）**：缺 `General`（多端口/`testUrl`/`unifiedDelay`/入站认证/Hosts 等）、`TUN`（14 项）、`DNS`（31 项覆写配置）、`Sniffer`（11 项）、`NTP`（6 项）、`Override` 通用按需键覆写框架、`Scripts`/`Filters`/`UserAgents`。
3. **`Profiles` 自定义与扩展缺失（`extend/*` + `custom/*`）**：缺单条配置编辑（改名/改 URL/按订阅自动更新/Age 私钥/在线 YAML 编辑）、排序、预览、导出，及全部脚本绑定、附加规则、自定义节点、分享链接编解码、代理组编辑、拨号链。
4. **`Requests` 缺深层分析与 HTTP 抓包页签**：缺 `HTTP` 列表页签、选中行右侧详情面板（连接/HTTP/DNS 详情与关联跳转）、结构化筛选与热点主机点击联动。
5. **`Backup & Restore` 名实不符**：菜单名为「备份与恢复」，但 `render_backup` 当前仅展示路径、订阅自动更新间隔与重载/更新快捷按钮，**无任何本地归档导入导出或 WebDAV 备份/恢复能力**。
6. **`Dashboard` 缺可定制与详情弹窗**：缺顶部「实时状态」堆叠、编辑/槽位替换、`UsageTodayCard`、IP 质量/配置/服务/内存详情弹窗及「释放内存」按钮。

> **注**：下文所有 `FlClash` 路径相对 `../FlClash/lib/views/`，所有 `cordtui` 路径相对仓库根 `crates/tui/src/`（注明其他 crate 路径时按全相对路径标注）。行号基于上述基线 commit，改动后请以符号名为准复核。

---

## 二、仪表盘（`dashboard/` vs `crates/tui/src/views/overview.rs`）

### 2.1 框架、布局与全局操作

| FlClash 能力 | FlClash 依据 | 状态 | 缺失与差异 |
| :--- | :--- | :--- | :--- |
| 3 档响应式布局（`phone`/`flow`/`grid`） | `dashboard/dashboard.dart:31-42, 120-142` | 部分实现 | `views/overview.rs:30-55` 固定 4 行网格，仅调高度/间距，无单/双列流式重排 |
| 顶栏「实时状态」胶囊与堆叠面板 (`LiveStatusButton`) | `dashboard/dashboard.dart:96`; `dashboard/widgets/live_status.dart:115-213` | 完全缺失 | 仅状态卡内联 `! N 异常` 与首条 fault（`views/overview.rs:249-295`）；无服务故障/更新/MITM 授权/配置警告/Tailnet 集中堆叠入口 |
| 顶栏「编辑」模式（增删/拖拽卡片） | `dashboard/dashboard.dart:97-111`; `dashboard/edit.dart:1-351`; `dashboard/flow.dart:51-762` | 完全缺失 | 不可重排或增删卡片 |
| 第 3 行 4 槽位替换器 (`DashboardSlotSheet`) | `dashboard/dashboard.dart:237-287`; `dashboard/slot_sheet.dart:26-110` | 完全缺失 | 第 3 行写死 4 卡（`views/overview.rs:687-706`），`usageToday` 无入口挂载 |
| 状态卡设置 (`StatusSettingsSheet`) | `dashboard/status_settings.dart:49-112` | 完全缺失 | 缺 `statusCardExitAddress`（出口 ↔ 运行时长视图）、`statusCardStyle`（`classic`/`bloom`） |
| 内存卡设置 (`_MemorySettingsSheet`) | `dashboard/status_settings.dart:114-156` | 完全缺失 | 缺 `memoryTrend`（分布条 ↔ 1 小时折线图） |

### 2.2 全部 12 个 `DashboardWidget` 逐项对照

枚举依据：`../FlClash/lib/enum/enum.dart:456-473`；注册表依据：`../FlClash/lib/views/dashboard/widget_registry.dart:7-68`。

| # | Widget | 状态 | 已实现 & 缺失的具体选项/交互 |
| :-: | :--- | :--- | :--- |
| 1 | `currentOutbound` | 部分实现 | 已实现：运行/停止/离线胶囊、出口 IP 与国旗/`[CC]` 回退、`[ 刷新 ]`、国家码/规则数/节点数/异常数胶囊、内核时长、组织/首条异常、右侧 `ON`/`OFF` 引擎启停按钮（`views/overview.rs:109-342`）。<br>**缺失**：`suspended` 暂停态（`status_card.dart:67, 168-172`）、`hideIp` 掩码（`current_outbound_exit.dart:173-176`）、点击 IP 弹 `showIpQualitySheet`、住宅/机房与风险等级胶囊（`current_outbound_exit.dart:103-108, 204-253`）、`RunTimeStatusContent`（大号时长 + 底部快捷切「配置」/「出站模式」下拉，`run_status.dart:120-154`）、出口失败点击国旗重试、`SuAccessGlow`（`status_card.dart:146-150`） |
| 2 | `networkSpeed` | 已实现 | 1:1 双卡（UP/DN、当前速率、峰值、累计、Braille 波形，自适应紧凑单位，`views/overview.rs:62-107, 345-502`） |
| 3 | `outboundMode` | 已实现 | Rule / Global / Direct 三段可点击胶囊（`views/overview.rs:554-639`）；轻微缺无配置时 `noProfileDirect` 说明（`outbound_mode.dart:166-170`） |
| 4 | `vpnButton` | 不适用 | Android 专属（`../FlClash/lib/enum/enum.dart:460`） |
| 5 | `networkTakeover` | 已实现 | 系统代理（含端口/未挂载）与 TUN 双开关卡（`views/overview.rs:519-551`） |
| 6 | `serviceStatus` | 部分实现 | 已实现 2×2 网格与 `[ 测速 ]`（`views/overview.rs:906-1057`）。<br>**缺失**：点击 `›` 打开 `ServiceStatusSheet`（全量服务出口 IP/地区/回退节点/单条复测）、`ServiceManageView`（启停/排序服务，至少保留 1 项，`service_status_sheet.dart:23-211, 318-397`）、窄列 1 列堆叠 |
| 7 | `profiles` | 部分实现 | 已实现无配置引导、名称/到期/配额/进度条/`[ 更新 ]`（`views/overview.rs:762-904`）。<br>**缺失**：点击打开 `ProfileDetailSheet`（4 格统计/订阅详情/扩展脚本/运行态配置预览/内嵌外部资源，`profile_detail.dart:59-163`）、快速切配置 `swap`、无配额时 3 项统计回退（策略组/节点/规则）、≤7 天到期/≥90% 用量警告着色、来源类型标签（`profiles.dart:58-131, 205-209, 392-394`） |
| 8 | `proxyGroups` | 部分实现 | 已实现数量标题、2 列网格、首字徽章、当前节点/延迟、点击跳转（`views/overview.rs:1456-1575`）。<br>**缺失**：超时组警示 `_TimeoutChip`、`›` 打开全部策略组选择器、网格内滚动（当前 `take(max_cards)` 截断，`views/overview.rs:1496`）、空态文案、窄屏摘要卡 `ProxyGroupsSummaryCard` |
| 9 | `connectionStats` | 部分实现 | 已实现 3 胶囊（实时连接/最近请求/DNS 查询）计数、右上 `TCP/UDP`、紧凑预览与点击跳转（`views/overview.rs:1220-1454`）。<br>**缺失**：表头点击排序、列宽调整、滚动浏览（当前 `take` 截断）、来源进程名/徽章、匹配规则、持续时间、请求时间、DNS 发起方、DNS `缓存` 标签、DNS 错误高亮（`connections_table.dart:562-900`） |
| 10 | `intranetIp` | 部分实现 | 已实现内网 IP 与 `Allow LAN` 开关（`views/overview.rs:708-760`）。<br>**缺失**：复制 IP / `IP:port` 按钮（当前 `crates/tui/src/` 无 clipboard 能力）、`Allow LAN` 副标题显示混合端口/已禁用（`intranet_ip.dart:86-97, 130-132`） |
| 11 | `memoryInfo` | 部分实现 | 已实现总内存、内核/应用双色比例条（`views/overview.rs:1059-1203`）。<br>**缺失**：未注册点击目标，缺 `MemoryDetailSheet`、「释放内存」按钮（`core.releaseMemory`）、趋势折线图模式、分项内存拆解（Body/Capture/QuickJS/jq/Rules/Tailscale/Buffers）与可展开诊断行（`memory_detail.dart:124-132, 333-424`） |
| 12 | `usageToday` | 完全缺失 | 仪表盘内无「今日流量 + 7 日代理/直连柱状图」卡与统计未开启快捷按钮（仅独立 Tab 5 流量页） |

---

## 三、代理（`proxies/` vs `crates/tui/src/views/proxies.rs`）

| 菜单 / 选项 / 交互 | FlClash 依据 | 状态 | 缺失与差异 |
| :--- | :--- | :--- | :--- |
| 搜索 / 整组测速 / 定位当前节点 / 排序（默认/延迟/名称） | `proxies/proxies.dart:54-66, 116-130, 162-166` | 已实现 | `views/mod.rs:398-425`；排序为循环按钮（无下拉直选） |
| 视图样式 `ProxiesType`（`tab` / `list` 折叠列表） | `proxies/proxies.dart:44-53`; `proxies/list.dart:21-804` | 部分实现 | 仅有 `tab`，缺 `list` 多组并列展开/折叠及吸顶组头（每组独立定位/测速/折叠） |
| 布局密度 `ProxiesLayout`（`tight`/`standard`/`loose`） | `proxies/proxies.dart:67-79` | 完全缺失 | 列数阈值写死（`views/proxies.rs:211-219`） |
| 卡片尺寸 `ProxyCardType`（`compact`/`standard`/`loose`） | `proxies/proxies.dart:80-88` | 完全缺失 | 高度写死 `CARD_HEIGHT = 3`（`views/proxies.rs:15`） |
| 图标样式 `ProxiesIconStyle`（`filled`/`plain`/`hidden`） | `proxies/proxies.dart:89-102` | 完全缺失 | 随 `list` 模式缺失，组胶囊也无图标 |
| 隐藏超时节点 `hideTimeoutProxies` | `proxies/proxies.dart:103-112` | 完全缺失 | 无过滤开关 |
| 策略组溢出下拉速选菜单 (`chevronDown`) | `proxies/group_tabs.dart:126-150, 213-217` | 完全缺失 | 横向滚动时仅左侧不可点箭头指示符（`views/proxies.rs:91-100`） |
| 单击延迟数字独立测速 | `proxies/card.dart:301-305, 372-399` | 部分实现 | 整卡仅一个 `HitMap`（单击切换），单节点测速仅键盘 `t`（`views/proxies.rs:283`） |
| 右键菜单（选择/设为首选/添加到本地节点） | `proxies/card.dart:100-130` | 完全缺失 | 无右键菜单 |
| 再次点击已固定节点自动取消固定 | `proxies/card.dart:21-24` | 交互差异 | `cordtui` 提供显式 `[ 取消固定 ]` / `u` 键（`views/mod.rs:426-430`） |
| 测速 `queued` 排队中状态 | `proxies/card.dart:365-371` | 部分实现 | 仅有 `...` 测速中态 |
| `picker` 选择器模式（供仪表盘抽屉复用） | `proxies/proxies.dart:14-18` | 完全缺失 | — |
| 关联外部资源 (`providers.dart`) | `proxies/providers.dart:21-449` | 部分实现 | `cordtui` 收在 `Tools -> Resources -> Providers`，缺文本编辑、`.mrs` 规则预览（`dumpRules`）、旁加载（side-load）、订阅信息弹窗 |

> **`cordtui` 独有**：节点卡片额外显示 `UDP` 标签（`views/proxies.rs:393`）与显式 `[ 取消固定 ]` 按钮。

---

## 四、配置（`profiles/` vs `crates/tui/src/views/profiles.rs`）

| 功能项 | FlClash 依据 | 状态 | 缺失与差异 |
| :--- | :--- | :--- | :--- |
| 列表网格/卡片/切换/单条与全部更新/校验/删除 | `profiles/profiles.dart:48-594` | 已实现 | `cordtui` 额外提供 `/` 搜索与显式 `v` 校验告警弹窗；删前缺 provider 引用检测 |
| 导入订阅/本地文件 | `profiles/add.dart:14-248` | 部分实现 | 仅单条 URL 或本地路径（`views/modals.rs:469-520`）；缺批量 URL、Age 私钥、二维码、手机发送、新建自定义配置 |
| 配置排序 (`ReorderableProfilesSheet`) | `profiles/profiles.dart:68-79, 596-676` | 完全缺失 | 无排序入口 |
| 单条配置编辑 (`EditProfileView`) | `profiles/edit.dart:29-560` | 大幅缺失 | 仅支持全局小时数自动更新间隔（`views/modals.rs:735-780`）；缺改名、改 URL、Age 私钥、按订阅 `autoUpdate`+分钟级间隔、`trustInbounds`、内置 YAML 编辑与校验、上传替换 |
| 运行态配置预览 (`PreviewProfileView`) | `profiles/preview.dart:7-23` | 完全缺失 | 无预览入口 |
| 分享/导出（复制链接/二维码/导出 YAML） | `profiles/profiles.dart:391-418, 487-513` | 完全缺失 | — |
| 配置资源总览入口 (`ProfileResourcesView`) | `profiles/resources.dart:12-67` | 完全缺失 | 仅部分 Provider/Geo 散落在 `Tools -> Resources` |
| 扩展配置 `extend/*` | `profiles/extend/{extend,script,added_rules}.dart` | 完全缺失 | 缺未应用变更提示与立即应用、扩展脚本绑定、附加规则增删改/预设/多选批删/排序、全局附加规则逐条启停、自定义出口映射（`ExitsSection`） |
| 自定义配置总览与整包导入 (`custom/custom.dart`) | `profiles/custom/custom.dart:65-570` | 完全缺失 | 缺整份 YAML 转自定义配置、跳过项统计、问题汇总、NTP/Sniffer/TUN/拨号链入口 |
| 自定义节点与分享链接 (`custom/custom_proxy*.dart`) | `profiles/custom/custom_proxies.dart:17-445` 等 | 完全缺失 | 缺节点增删改查/批删/排序、分享链接批量与单条编解码、集合/Map/PEM 证书字段编辑 |
| 代理组编辑、成员选择器与图标 (`custom/group*.dart`, `member*.dart`, `icon.dart`) | `profiles/custom/groups.dart:21-327` 等 | 完全缺失 | 缺组增删改/复制/批删/排序/问题徽标、正则 filter 校验、高级项（`lazy`/`tolerance`/`strategy` 等）、成员拖拽编排、图标选择 |
| 自定义规则、Provider 覆写与拨号链 | `profiles/custom/{rules,providers,dialers}.dart` | 完全缺失 | 缺自定义规则快编/校验、Proxy Provider 覆写、节点 `dialer-proxy` 链式拨号与环检测 |

---

## 五、请求（`connection/` vs `crates/tui/src/views/requests.rs`）

| 功能项 | FlClash 依据 | 状态 | 缺失与差异 |
| :--- | :--- | :--- | :--- |
| 双栏布局与连接排序/暂停/关闭 | `connection/requests.dart:338-487`; `requests_connections.dart:112-262` | 已实现 | `cordtui` 连接排序维度更细（5 项）；缺右键「仅看该应用 / 隐藏该域名」快捷筛选 |
| 顶部页签 | `connection/requests.dart:54-104` | 部分实现 | 仅 `连接`/`DNS` 两页签（`views/requests.rs:56-107`）；缺 **`HTTP` 抓包列表页签** |
| 搜索与结构化筛选 | `connection/requests.dart:175-190`; `requests_memory.dart:24-77` | 部分实现 | 仅顶栏文本过滤；缺多条件/排除条件/分面计数/active·recent·all/合并重复项/筛选持久化 |
| 右侧单条详情面板 | `connection/requests_detail_pane.dart:64-172` | 完全缺失 | 右栏固定为概览/吞吐/分流/热点主机（`views/requests.rs:540-567`）；无法查看连接/HTTP 报文/DNS 详情或从 HTTP/DNS 跳转关联连接 |
| HTTP 抓包菜单与列表 | `connection/http_capture.dart:26-62, 110-208` | 完全缺失 | 无一键启停与保留条数上限 `captureEntries` 菜单（抓包开关位于 `Tools -> Mitm`） |
| DNS 列表与清缓存 | `connection/requests_dns.dart:62-140` | 部分差异 | `cordtui` 独有主动 DNS 查询弹窗（`n` 键）；本页无清缓存按钮（位于 `Tools -> Dns`） |
| 抓包概览 4 微卡 | `connection/capture_overview.dart:105-235`; `capture_stats.dart:9-40` | 部分实现（口径差异） | 缺 `rewritten` 改写数、DNS 缓存命中率、独立失败卡（第 4 卡当前为已关闭连接） |
| 实时吞吐 | `connection/capture_overview.dart:294-415` | 已实现 | Braille 波形仅下行单线（`views/requests.rs:789-853`） |
| 分流与质量 | `connection/capture_overview.dart:417-525` | 部分实现 | 缺 HTTP 平均耗时、HTTP 成功率、DNS 缓存命中率（`views/requests.rs:855-951`） |
| 热点主机排行 | `connection/capture_hosts.dart:13-429` | 部分实现 | 缺首字母徽标、`MITM` 标签、握手耗时 `handshakeMs` 列、点击行联动筛选（`views/requests.rs:968-1080`） |

---

## 六、流量统计（`usage/` vs `crates/tui/src/views/traffic.rs`）

| 功能项 | FlClash 依据 | 状态 | 缺失与差异 |
| :--- | :--- | :--- | :--- |
| 统计开关与未启用引导空态 | `usage/usage.dart:41-45, 221-286` | 完全缺失 | 仅顶栏显示 `24h 持久化`/`未启用` 徽章（`views/mod.rs:608-630`），无启停切换 |
| 日/周/月切换与翻页 | `usage/usage.dart:157-204` | 已实现 | 周期未持久化记住 |
| 周期总览卡片 | `usage/usage_summary.dart:18-681` | 已实现 | 圆环图适配为双色比例条 |
| 双色堆叠柱状图 + 点选单柱下钻 | `usage/usage_bars.dart:120-250` | 部分实现 | 不支持点击单根柱体联动切换总览与三榜时间范围（`views/traffic.rs:240-390`） |
| 应用/域名/节点三榜 | `usage/usage.dart:206-518` | 已实现 | 无真实应用图标、无名记录折叠、窄屏纵排 |
| 「全部 N ›」全量弹窗搜索 | `usage/usage_all.dart:15-158` | 部分实现 | 弹窗无关键词搜索过滤（`views/modals.rs:930-1074`） |
| 单项交叉维度下钻 (`UsageDetailSheet`) | `usage/usage_detail.dart:14-239` | 完全缺失 | 点击排行榜/弹窗行无法下钻专属柱图与交叉维度明细（应用↔域名↔节点） |

---

## 七、工具与核心配置（`tools.dart` + `config/*` 27 个文件 vs `crates/tui/src/views/tools.rs`）

### 7.1 菜单级差异
- `cordtui` `ToolsSubpage`（`action.rs:109-121`）共 10 个变体、主菜单 14 行。
- **完全缺失菜单入口**：`General`（通用设置整页）、`other` 组（免责声明 / 开发者模式 / 关于）；`AccessView`（Android 专属）不适用。
- **MITM 占位问题**：`views/tools.rs:138-180` 列出 `HTTPS 解密 / 证书 / 模块 / 主机名 / 选项` 5 项，但 `state.rs:1666-1678` 将 `index 5..=9` **全部跳转到同一个 `render_mitm` 视图**。
- **`cordtui` 独有入口**：顶组「资源」汇总入口、核心组「运行日志」。

### 7.2 `config/*` 逐页缺失选项对照

| FlClash 文件 | 状态 | 已实现 & 缺失的关键选项 |
| :--- | :--- | :--- |
| `config/general.dart` + `general/overrides.dart` + `general/port_form.dart` | 部分/大量缺失 | 已实现：`allowLan`、`ipv6`、`tcpConcurrent`、`findProcessMode`（含 `off`）、`mixedPort`（位于 `Tools -> Network`）。<br>**缺失**：独立 `port`/`socksPort`/`redirPort`/`tproxyPort` + 冲突校验/重置、`testUrl`、`unifiedDelay`、`delayTestTimeout`、`authentication` 账密、`closeConnections`（切节点自动断连）、`hosts` Map、`appendSystemDns`、`globalUa`、`checkCertificate`、`trafficStatistics`/`onlyStatisticsProxy`、`openLogs` 持久化开关。<br>*(架构有意剥离外控字段；桌面启动项/Android 通知不适用)* |
| `config/network.dart` | 部分实现 | 已实现：`TUN` 开关、`System Proxy` 开关。<br>**缺失**：`pacMode`/`pacScript`、`bypassDomain`、`interfaceNameMode`/`interfaceName`、`disableKeepAlive`/`keepAliveIdle`/`keepAliveInterval`、`routingMark`（Linux fwmark）。*(Android VPN / Windows Loopback 不适用)* |
| `config/tun.dart`（14 项） | 完全缺失 | `mtu`、`congestionController`、`strictRoute`、`routeAddress`、`routeExcludeAddress`、`dnsHijack`、`udpTimeout`、`disableIcmpForwarding`、`includeInterface`、`excludeInterface`、`includeUid`、`excludeUid`、`excludeSrcPort`、`excludeDstPort` |
| `config/dns.dart`（31 项） | 配置完全缺失 | `cordtui` 仅有清缓存与主动 DNS 查询/记录（`views/tools.rs:1010-1174`）。<br>**缺失全部 31 项覆写**：选项 12 项（`enable`/`listen`/`listenRoutingMark`/`useHosts`/`useSystemHosts`/`ipv6`/`ipv6Timeout`/`respectRules`/`preferH3`/`cacheAlgorithm`/`cacheMaxSize`/`enhancedMode`）、Fake-IP 5 项（`fakeIpRange`/`fakeIpRange6`/`fakeIpFilter`/`fakeIpFilterMode`/`fakeIpTtl`）、Nameserver 9 项（`defaultNameserver`/`nameserverPolicy`/`nameserver`/`fallback`/`fallbackLazyQuery`/`proxyServerNameserver`/`proxyServerNameserverPolicy`/`directNameserver`/`directNameserverFollowPolicy`）、Fallback Filter 5 项（`geoip`/`geoipCode`/`geosite`/`ipcidr`/`domain`） |
| `config/sniffer.dart`（11 项） | 完全缺失 | `enable`、`overrideDest`、`forceDnsMapping`、`parsePureIp`、`forceDomain`、`skipDomain`、`skipSrcAddress`、`skipDstAddress`、`sniffHttp`/`sniffTls`/`sniffQuic` |
| `config/ntp.dart`（6 项） | 完全缺失 | `enable`、`server`、`port`、`interval`、`dialerProxy`、`writeToSystem` |
| `config/override.dart` | 完全缺失 | 按需选择性键覆写框架（增删单键 + YAML 快速编辑 + 校验问题横幅） |
| `config/rules.dart` | 部分实现 | 已有运行态规则列表/搜索/启禁用；缺持久化的自定义规则增删改/预设/多选批删/拖拽排序 |
| `config/providers.dart` | 部分实现 | 已有列表/单条更新/代理集健康检查；缺新建/批量 URL 或文件导入/预览 `.mrs`/`dumpRules`/改配置/删除引用检查/排序 |
| `config/scripts.dart` | 完全缺失 | 脚本新建/编辑 JS 代码、URL/文件导入、同步、改 URL、删除、排序 |
| `config/filters.dart` | 完全缺失 | 节点正则筛选器增删改/正则校验/排序 |
| `config/icon_sets.dart` | 不适用 | 远程图形图标包（终端使用内置单宽符号集避免错位） |
| `config/user_agents.dart` | 完全缺失 | UA 列表管理与 `globalUa` 选择 |
| `config/on_demand.dart` | 不适用 | 移动/桌面按需连接与排除 Wi-Fi SSID |
| `config/tailscale*.dart` | 部分实现 | 已实现：状态/本机节点/IP/Exit Node 展示与切换清除、Peer 列表（`direct`/`relay`/RX·TX）。<br>**缺失**：`enableTailscale` 开关、`tailscaleDialerProxy`、`hostname`/`ephemeral`、`acceptRoutes`/`exitNodeAllowLanAccess`、`inbound.tcp`/`udp`、`controlUrl`/`authKey`、`signOut`、复制登录链接/重试、在线/离线分组、Peer 详情页与 **Peer Ping**（`mesh.ping`） |
| `config/mitm*.dart` | 大幅缺失 | 已实现：抓包开关、统计、近期 HTTP 会话列表、CA 基本信息与 `[ 生成 CA ]`。<br>**缺失**：开启前风险确认、CA **安装到系统信任库 / 导出 PEM / 删除 / 重生成 / 信任检查详情**、`MitmHostnameItem` 主机名白名单编辑、`MitmOptionsView` 4 开关（`skipServerCertVerify`/`autoQuicBlock`/`h2`/`decryptUntrusted`）、`mitm_modules` 全套管理/详情/参数表单/脚本运行 |

---

## 八、其他顶级页面（15 个文件）

| FlClash 页面 | 状态 | 说明与主要缺口 |
| :--- | :--- | :--- |
| `resources.dart` | 部分实现 | 缺 `geoAutoUpdate` 开关与间隔、Geo 分项（`MMDB`/`ASN`/`GEOSITE`）体积/时间/单项更新/URL 编辑与重置、跨类型「全部更新」、复制链接、脚本/MITM 模块远程同步 |
| `logs.dart` | 部分实现 | 已实现按需订阅/暂停/搜索/清空/最小级别筛选；缺 `All` 与精确单级别 Tab、导出日志到文件、日志页内切换内核日志级别（当前在 `Tools -> Network`）、独立 `source` 列、路由日志解析着色、单条详情弹窗与复制 |
| `backup_and_restore.dart` | 完全缺失 | `render_backup`（`views/tools.rs:2157-2301`）仅含配置状态、订阅自动更新间隔与快捷按钮；无本地归档备份/恢复、无 WebDAV 配置/连通测试/备份恢复、无恢复范围与策略选择 |
| `theme.dart` / `theme_color.dart` / `theme_summary.dart` | 部分实现 / 完全缺失 | 仅静态展示暖碳琥珀色块（`views/tools.rs:2024-2080`）；缺亮暗/纯黑 OLED 模式、预设色板切换、自定义色/Hex、`ColorStyle`、重置。（毛玻璃/动画/悬浮底栏/动态壁纸取色不适用） |
| `theme_preview.dart` / `theme_text_scale.dart` / `font_family.dart` / `access.dart` | 不适用 | 桌面/移动端图形缩略预览、字号缩放、字体选择、Android 分应用控制 |
| `hotkey.dart` | 部分实现 | 仅只读说明页与帮助浮层；缺自定义键位录制/冲突检测/移除与 `copyEnv`（复制 `export http_proxy=...`）。（OS 全局热键不适用） |
| `developer.dart` | 完全缺失 | 无开发者模式入口与消息横幅/日志压测/清数据/清存储碎片工具 |
| `about.dart` | 部分实现 | 仅侧栏版本号；缺独立关于页（TUI/内核双版本、GPL 徽章、检查更新/渠道、仓库文本链接） |
| `disclaimer.dart` | 完全缺失 | 无免责声明阅读页及首次同意/复述流程 |
| `navigation.dart` | 部分实现 | 固定 6 项侧栏；缺按运行态动态显隐/重排 |

---

## 九、Phase 4 推荐实施队列（可直接认领开工）

> 以下任务按「高用户价值 + 无头 Linux 服务器适用性 + 最小跨层风险」排序；每项开工前先核实对应 `concord-ipc` / `ctl.sock` 方法是否存在于 `crates/concord-ipc/src/api.rs` 与 `concord_api_schema.json`。

### P0 — 修补现有「有入口无实功能」与高频痛点
- [ ] **FC-1 — 拆分 MITM 5 个二级子页 + 补全主机名/选项/CA 运维**
  - 范围：`domain` / `cordd` / `backend-daemon` / `tui`（`views/tools.rs`、`state.rs:1666-1678`）。
  - 交付：拆分 `Mitm` 为独立视图（抓包、证书、模块、主机名、选项）；补齐主机名白名单编辑、4 项 MITM 选项、CA 导出 PEM / 重生成 / 安装信任库引导与信任检查。
- [ ] **FC-2 — 真正的本地备份与恢复（`Backup & Restore`）**
  - 范围：`domain` / `profile-store` / `cordd` / `backend-daemon` / `tui`（保留现有订阅自动更新间隔设置）。
  - 交付：支持将配置目录（`profiles.json`、`overrides.yaml`、`sources/`、`cordd-settings.json`）导出为本地归档并支持恢复（含范围选择与恢复前校验）；可选 WebDAV。
- [ ] **FC-3 — 补齐 `Tailscale` 配置与 Peer 详情/Ping**
  - 范围：`domain` / `concord-ipc`（补充 `mesh.ping` / `mesh.login` / `mesh.logout`）/ `cordd` / `backend-daemon` / `tui`。
  - 交付：启停开关、`hostname`/`ephemeral`/`acceptRoutes`/`exitNodeAllowLanAccess`、`controlUrl`/`authKey`、入站端口、登出、复制登录链接/重试、Peer 详情与 Ping 延迟测试。
- [ ] **FC-4 — 放宽冷启动/首次激活订阅的 `config.apply` RPC 超时**
  - 关联发现：空 `state_dir` 首次激活含 `geox-url` 的订阅时，上游 `concord` 冷下载 GeoIP 实测约 42.6s，而 `DEFAULT_DAEMON_REQUEST_TIMEOUT_MS`（`crates/backend-daemon/src/lib.rs:32`）为 `10_000`ms，易导致首次 `profile activate` 报超时。
  - 交付：为 `config.apply` / `reload_config` / `profile update` 单独设置更宽超时或异步进度状态反馈。

### P1 — 核心运维与分析体验对齐
- [ ] **FC-5 — `Requests` 增加 `HTTP` 列表页签 + 右侧详情面板 + 主机联动筛选**
  - 范围：`domain` / `cordd` / `backend-daemon` / `tui`（`views/requests.rs`）。
  - 交付：`HTTP` 页签（接 `mitm.exchanges`/`mitm.query`）与抓包上限开关；选中行切换右侧详情面板（连接/HTTP/DNS + 关联连接跳转）；热点主机点击联动筛选与 `MITM`/握手耗时列；补齐 DNS 缓存命中率与 HTTP 成功率/平均耗时。
- [ ] **FC-6 — `Profiles` 单条编辑、预览、排序与导出**
  - 范围：`domain` / `profile-store` / `cordd` / `backend-daemon` / `tui`（`views/profiles.rs`）。
  - 交付：改名/改 URL/按订阅自动更新/Age 私钥/运行态 YAML 只读预览/导出 YAML/排序/删前 provider 引用检查。
- [ ] **FC-7 — `Dashboard` 常用详情弹窗与释放内存**
  - 范围：`domain` / `cordd`（接 `core.stats` detail 与 `core.releaseMemory`）/ `backend-daemon` / `tui`（`views/overview.rs`）。
  - 交付：`MemoryDetailSheet`（分项拆解 + 一键释放内存）、`ProfileDetailSheet`、`ServiceStatusSheet`（全量服务 + 单条复测）、`IntranetIpCard` 端口副标、策略组超时警示与滚动。
- [ ] **FC-8 — `Proxies` 菜单与交互补齐**
  - 范围：`tui`（纯 TUI 改动为主，`views/proxies.rs`）。
  - 交付：`list` 折叠分组视图、布局密度/卡片尺寸、隐藏超时节点、策略组溢出下拉菜单、鼠标点击延迟数字单测速、测速 `queued` 排队态。

### P2 — 高级内核覆写与资源管理
- [ ] **FC-9 — `Tools -> General` 与 `Network`/`TUN`/`DNS`/`Sniffer`/`NTP` 覆写子页**
  - 范围：`profile-store` / `cordd` / `backend-daemon` / `tui`。
  - 交付：通用设置（多端口/冲突校验/重置、`testUrl`、`unifiedDelay`、`delayTestTimeout`、`authentication`、`closeConnections`、`hosts`、`appendSystemDns`、`globalUa`、`checkCertificate`）及基于统一覆写框架的 `TUN`（14 项）、`DNS`（31 项）、`Sniffer`（11 项）、`NTP`（6 项）和 YAML 快速编辑。
- [ ] **FC-10 — `Resources` / `Logs` / `Traffic` 深度补齐**
  - 范围：`domain` / `cordd` / `backend-daemon` / `tui`。
  - 交付：Geo 分项信息与自动更新间隔/URL 编辑、Provider 新建/导入/`.mrs` 预览、日志导出/精确级别/路由着色/详情弹窗、流量页单柱点击下钻/全量搜索/`UsageDetailSheet` 交叉明细。
- [ ] **FC-11 — `Profiles` `extend/*` 与 `custom/*` 进阶编排**
  - 范围：`profile-store` / `cordd` / `backend-daemon` / `tui`。
  - 交付：附加规则、脚本管理与绑定、节点正则筛选器、自定义节点与分享链接编解码、代理组编辑与拨号链环检测。

### P3 — 个性化与收尾体验
- [ ] **FC-12 — 多主题色板、自定义快捷键、`About` 与 `copyEnv`**
  - 范围：`app` / `tui`。
  - 交付：预设色板切换（含纯黑 OLED）、自定义键位配置与冲突检测、命令面板 `copyEnv`（输出/复制 `export http_proxy=...`）、独立「关于」子页（双版本/GPL/检查更新/仓库链接）、可选 `Dashboard` 编辑与 `UsageTodayCard` 槽位。
