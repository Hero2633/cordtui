# 项目规划（Roadmap）

## 1. 项目定位

`cordtui` 是一款面向无头 Linux Server 场景的现代终端代理客户端，基于 Rust (`ratatui` + `crossterm` + `tokio`) 构建，通过常驻守护进程 `cordd` 与原生 IPC / JSON-RPC 2.0 驱动上游 Concord 内核运行。

- **协议与归属**：采用 `GPL-3.0-or-later` 开源协议，为独立开源项目，与 Concord 及 FlClash 官方无隶属关系。
- **核心目标**：
  - 在无桌面环境的 Linux 服务器上，复刻 FlClash 核心代理管理能力；
  - 零配置一键安装：安装即启动 `cordd.service`，打开 `cordtui` 在界面内导入订阅与设置自动更新间隔；
  - 提供类 Codex / OpenCode 级别的现代终端交互：全鼠标点击/滚轮支持、常用快捷键、命令面板、弹窗表单；
  - 退出 TUI 或 SSH 断线不影响后台代理和 TUN 持续运行；
  - 上游 Concord 内核零侵入，支持低成本跟踪上游内核补丁。

## 2. 范围边界

### 纳入范围
- **6 大主页面（默认 Obsidian，支持中英双语热切换、侧栏与窄屏顶栏）**：
  - **仪表盘**：运行状态、右侧 `ON`/`OFF` 核心启停按钮、精确内核运行时长、出口 IP 与归属组织、代理模式切换（Rule / Global / Direct）、系统代理（无头 Linux 环境代理）与 TUN 开关、Braille 实时上下行波形与总流量、内网 IP/Allow LAN、服务延迟列表、内存占用、3 胶囊（连接/请求/DNS）与策略组快捷卡；支持直接导入订阅与出口旗帜切换。出口探测遵循本机混合端口的分流规则。
  - **代理**：横向策略组胶囊、多列高密度节点卡（单击直接切换）、单节点与整组并发延迟测试、排序、模糊搜索、定位与取消固定。
  - **配置**：单列订阅列表与行内启用（流量/到期进度条）、本地 YAML 与 HTTP 订阅导入、多 Profile 切换、覆写合并与外部控制器剥离、`concord -t` 预校验告警展示与热重载。
  - **请求**：双栏分析台（活跃连接过滤/排序/断开、[最近 64 条已关闭连接](design/activity.md)、主动 DNS 查询与 `dns.watch` 全流量实时流；右栏抓包概览、实时吞吐、分流质量与热点主机）。
  - **流量统计**：日/周/月周期切换、堆叠柱图与「应用 / 域名 / 节点」三榜（`cordd` 提供 24h 持久化账本，跨重启恢复）。
  - **工具**：分组菜单与二级子页——资源（规则与代理集/规则集/Geo 更新）、核心（网络热改、DNS、实时日志流、Tailscale 面板）、MITM（抓包开关、CA 生成与交换记录）及设置（中英双语、主题、订阅自动更新间隔、快捷键、路径信息）。
- **无头服务器运维与部署**：全套非交互 CLI 子命令（`status` / `mode` / `switch` / `tun` / `sysproxy` / `proxy-env` / `profile` / `upgrade` / `uninstall`）、一键安装脚本 `scripts/install.sh` 及单一服务单元 `packaging/systemd/cordd.service`。

### 明确不纳入范围
- 桌面/移动端专属功能：系统托盘图标、桌面通知、分应用白名单、GUI 主题字体缩放、WebDAV 同步。
- 修改 Concord 内核源码或内嵌 Flutter/Web 运行时。
- 旧式直连 HTTP 控制器模式与旧式非 systemd 托管部署（已于本次收敛中彻底移除）。

## 3. 分阶段里程碑与历史记录

> 注：Phase 1 ~ Phase 2.6 为早期历史里程碑，期间基于直连 HTTP 控制器的旧模式及其适配 crate 已在「架构收敛：零配置守护进程模式」任务中彻底移除，相关能力已统一由 `cordd` + 原生 IPC 承载。

历史阶段中的版本号为规划标识。正式发布从 Cargo Workspace 的 `v0.1.0` 开始。

### Phase 0：工程基建与规范（已完成）
- [x] 项目规划、架构设计、实现方案、Concord 协议速查、快捷键规范与 `AGENTS.md`。
- [x] Rust Cargo Workspace 目录布局与各 Crate 编译骨架。
- [x] `LICENSE`、`THIRD_PARTY_NOTICES.md`、`CONTRIBUTING.md`、`CHANGELOG.md`、`.editorconfig`、`.gitignore`、`systemd` 模板、GitHub Actions CI/Release 配置。

### Phase 1：最小闭环（v0.1.0 MVP，历史里程碑；原 REST 后端已于后续收敛中移除）
- [x] **T1 — 完善 `crates/domain` 模型与 `CoreBackend` Trait**
- [x] **T2 — 实现原 HTTP/WS 后端适配 crate**（已于本次架构收敛中移除，由 `concord-ipc` + `cordd` + `backend-daemon` 取代）
- [x] **T3 — 实现 `crates/tui` 核心运行时、事件循环与 `HitMap`**
- [x] **T4 — 实现页面 1（Overview）与页面 2（Proxies）**
- [x] **T5 — 实现页面 5（Logs）与基础页面 6（Settings）**
- [x] **T6 — 实现 `crates/app` 配置加载与装配入口**
- [x] **T7 — MVP 性能与质量验收（打 `v0.1.0`）**

### Phase 2：完整复刻与运维增强（v0.2.0，历史里程碑）
- [x] **T8 — 实现 `crates/profile-store`**：多订阅下载（解析 `Subscription-Userinfo`）、本地 YAML 导入、全局覆写合并、`concord -t` 预校验、原子落盘并触发热重载。
- [x] **T9 — 实现页面 3（Profiles）与页面 4（Connections）**：多配置管理、导入弹窗、校验告警弹窗、实时连接表。
- [x] **T10 — 完善页面 6（Resources & Rules）+ 命令面板（`Ctrl+P` / `:`）**
- [x] **T11 — 非交互 CLI 子命令**：`status`、`mode`、`switch`、`tun`、`profile update` 等。

### Phase 2.5：FlClash 桌面级视觉与交互重构（历史里程碑）
- [x] **UI-1 — 探针与双语契约补齐**
- [x] **UI-2 — FlClash 暖碳黑主题、双语热切换、侧边导航与 Dashboard 重构**
- [x] **UI-3 — 全页面视觉与交互统一重构及 `TestBackend` 集成测试**
- [x] **UI-4 — Workspace 门禁验收与远端 AMD Linux 实机全链路实测**

### Phase 2.6：FlClash 1:1 六大页面功能对齐与零错位图标重塑（历史里程碑）
- [x] **FL-1 — 领域层请求分析与流量统计聚合引擎及文档同步**
- [x] **FL-2 — 终端零错位单宽图标体系重设计**
- [x] **FL-3 — 1:1 复刻 FlClash 全部 6 大主页面与 `TestBackend` 集成测试**
- [x] **FL-4 — Workspace 门禁验收与远端 AMD Linux 真机 6 大页面全链路实测**

### Phase 3：原生守护进程架构（v0.3.0+，已完成）
- [x] **T12 — 新增 `crates/concord-ipc`**：实现 `concord-ipc/1` 双向 HMAC 握手、4 字节小端帧、JSON-RPC 2.0 请求/取消（`$/cancel`）、`$/credit` 背压流、44 个核心方法强类型 DTO 与上游 `schema/api.json` 契约测试。
- [x] **T13 — 新增 `crates/cordd`**：守护进程托管 `concord` 子进程与 `profile-store`（剥离外部控制器），实现 `seq` 四步状态同步与 `Resync` 自愈、`source: replay` 快速恢复、24h 持久化 `TrafficLedger`、按需引用计数流扇出、内置定时更新订阅与 `/run/cordtui/ctl.sock` 多客户端控制面。
- [x] **T14 — 新增 `crates/backend-daemon` 与 TUI/CLI/部署收口**：实现 `CoreBackend` 与 `ProfileStore` 远程代理对接 `ctl.sock`，解锁精确内核运行时长、`dns.watch` 实时流、24h 持久化流量报表、原生探针、MITM 与 Tailnet 视图，并补齐 `cordd.service`、`release.yml` 与 `upgrade`/`uninstall` 支持。

### Phase 3.1：单一架构收敛与零配置安装（已完成）
- [x] **T15 — 移除旧直连模式，收敛为 `cordd` 单一架构与零配置安装**：
  - 移除旧 HTTP 后端 crate、旧 systemd 单元（独立内核服务与定时更新器）及旧差距对比文档；Cargo Workspace 收敛为 7 个 crate。
  - 精简 `scripts/install.sh`：自动安装 `concord`、`cordd`、`cordtui` 与 `cordd.service` 并 `systemctl enable --now cordd.service`，自动将 `$SUDO_USER` 加入 `cordtui` 组，零配置开箱即用。
  - 订阅定时更新改为 `cordd` 内置并在 TUI「工具」页设置持久化；首次未导入订阅时仪表盘仅显示轻量提示，不弹窗。
  - 清理全部 TUI、CLI、文档与 CI 中的旧式直连模式与多模式切换残留。

### Phase 4：FlClash 功能与 UI 选项全面对标（FC-1 至 FC-12 已完成）
- [x] **P0（FC-1 ~ FC-4）**：拆分 MITM 5 个独立二级子页与主机名/选项/CA/模块运维；实现本地备份归档导出/校验/回滚安全恢复；补齐 Tailscale 全量配置、`mesh.login`/`logout`/`ping` 与 Peer 详情；分离冷启动与慢操作 RPC 超时。
- [x] **P1（FC-5 ~ FC-8）**：`Requests` 新增 `HTTP` 页签、右侧结构化详情与按需正文预览及热点主机联动筛选；`Profiles` 支持单条编辑/排序/合并 YAML 预览/私有导出；`Dashboard` 新增内存/配置/服务详情弹窗、释放内存、混合端口副标与策略组翻页滚动；`Proxies` 补齐折叠列表视图、密度/卡片尺寸、隐藏超时、溢出下拉选择器、单击延迟单测与 `queued` 排队态。
- [x] **P2（FC-9）** 已实现 General、Network、TUN、DNS、Sniffer、NTP 覆写及 YAML 编辑。
- [x] **P2（FC-10）** 已实现 Geo 分项与定时更新、Provider YAML 导入与规则集预览、日志筛选和导出、流量单柱与交叉明细。
- [x] **P2（FC-11）** 单条配置扩展 YAML、规则与节点筛选、脚本绑定、节点和组编辑、分享链接编解码及拨号链环检测。
- [x] **P3（FC-12）** 五套主题、快捷键管理、今日流量卡片、关于与 copyEnv 输出。历史差距与交付范围见 [docs/flclash-parity-gaps.md](flclash-parity-gaps.md)。

### Phase 5 · 现代 TUI 设计系统与用户体验（Obsidian 正式界面与首版发布）

[接手与阶段决策](design/README.md) · [功能基线](design/baseline.md) · [设计规范](design/system.md) · [性能与验收](design/acceptance.md) · [项目 Skill](../.agents/skills/cordtui-design/SKILL.md)

目标是让专业代理工具在 SSH 中保持现代、精致、舒展和高效。保留 Phase 4 业务语义及六大导航，早期固定列数、卡片造型仅作为历史基线。按下列阶段依赖推进，编号沿用原计划。未特别标记的任务为 P0。无论优先级，每个界面变更均须执行性能与交互检查。

#### P5-0 基线和 P5-1 设计准备

- [x] UI-5.01 建立独立集成分支和稳定基线 `8d956c5`。
- [x] UI-5.02 采集六个首页、工具子页和代表性弹窗，记录高影响排版问题。
- [x] UI-5.03 建立功能与交互回归矩阵，关联现有按键表与测试。
- [x] UI-5.31 建立稳定版客户端空闲 CPU、RSS 与终端输出基线，注明短测范围。
- [x] UI-5.04 建立仓库内可复用的 cordtui-design Skill 与无插件接手路径。
- [x] UI-5.05 建立设计规范与开发流程入口。
- [x] UI-5.06 准备脱敏单元格采集与彩色 PNG 导出，验证中英文七种窗口。
- [x] UI-5.41 将 Apple、Fluent、Material、Geist、Primer、Carbon、Ant 等设计原则转成终端检查项。
- [x] UI-5.42 确定现代、舒展、有辨识度的设计语言与反例。
- [x] UI-5.44 定义品牌、状态、流量和交互颜色角色，具体值见 `theme.rs`。
- [x] UI-5.45 定义文字层级、间距与密度建议。
- [x] UI-5.46 定义组件状态和焦点、键鼠、错误恢复约定。
- [x] UI-5.47 数据展示规范，覆盖刻度、单位、配色和缺测值（P1）。
- [x] UI-5.48 表单规范，区分继承、覆写、应用状态和错误恢复（P1）。
- [x] UI-5.50 建立设计评审、回归证据及两个用户确认点。

#### P5-2 原型与选型

[第二轮运行方法、实测与取舍](design/round2.md) · [三种尺寸终端实拍](design/round2/index.html) · [首轮记录](design/preview.md)

第二轮补齐 1～6 导航，演示空配置引导、订阅管理及工具下的常规设置。135×31 同屏显示 12 个节点或 9 项设置。用户确认按当前原型完成全部业务页并在测试后发布。正式方向采用 Obsidian、Aurora 的延迟比较与真实探测地区旗帜。详见[实测与未验边界](design/obsidian.md)。

- [x] UI-5.07 Obsidian，突出出口与主次层级。
- [x] UI-5.08 Aurora，以实时趋势和横向比较为中心。
- [x] UI-5.09 Ember，验证暖色分组与舒适密度。
- [x] UI-5.10 决策 A。交付三套可切换样例、九张基准彩色图及窄屏对照，记录用户选择后再改正式页面。

#### v0.1.1 配置与重启恢复

- [x] 完成[配置持久化审计、跨端同步与重启验证](persistence.md)，覆盖显式选组、全局覆写、失败回滚及客户端偏好。升级前需记录旧版未落盘的临时选择。

#### P5-3 设计系统和 P5-4 全局交互

- [x] UI-5.43 在 Rust 中实现基础、语义、组件三级设计变量并验证映射。
- [x] UI-5.11 引入语义主题与旧配置兼容测试。
- [x] UI-5.34 组件直接使用样式，移除整帧主题替换并对比耗时。
- [x] UI-5.12 实现自适应布局及舒适、均衡、紧凑密度。见[密度与窄屏实测](design/density.md)。
- [x] UI-5.13 抽取重复组件，覆盖状态、键盘与鼠标命中。
- [x] UI-5.14 重构侧栏、标题、全局状态和上下文提示。
- [x] UI-5.15 统一焦点、返回、滚动、悬停与弹层拦截。
- [x] UI-5.16 命令面板支持分类、最近操作及节点、配置、设置搜索（P1）。见[搜索实测](design/search.md)。
- [x] UI-5.32 建立渲染耗时、首屏、输入与切页的可重复测量。
- [x] UI-5.33 优化事件合并、数据采集与重绘调度，验证无变化时的行为。

#### P5-5 页面实施

- [x] UI-5.17 仪表盘优先显示运行状态、出口、速率与高频控制。
- [x] UI-5.18 代理页区分生效、焦点、测速和超时。决策 B 已并入用户对整套重构的确认。
- [x] UI-5.19 配置页重排激活项、用量、编辑与低频操作（P1）。
- [x] UI-5.20 请求页优化实时列表、筛选、HTTP 与 DNS 详情（P1）。
- [x] UI-5.21 流量统计突出趋势，保留周期、单柱与排行下钻（P1）。
- [x] UI-5.22 工具按任务分组，常规、资源、运维和高级覆写保持可达（P1）。
- [x] UI-5.35 按需构建大列表可见行和命中区域，验证筛选与滚动稳定性。

#### P5-6 打磨与性能

v0.1.2 在 v0.1.1 的[编辑与弹窗](design/interaction.md)基础上，完善提交反馈、断连恢复、窄屏布局和终端配色。[隔离实机复验](design/vm-checks.md)列明已通过的操作与外部依赖限制。

- [x] UI-5.23 统一弹窗、编辑、通知、危险操作和保存反馈（P1）。 [回执隔离与确认实测](design/interaction.md)，双客户端及真实键鼠已复验。
- [x] UI-5.24 补齐空态、加载、断连重试与双语文案（P1）。 [配置空态与断连实测](design/interaction.md)。 [资源与代理复验](design/vm-checks.md)。
- [x] UI-5.25 多语言、窗口、主题与终端能力适配。 [单色和尺寸实测](design/interaction.md)。
- [x] UI-5.49 验证色彩对比、无色辨识与纯键盘可达性。 [单色和尺寸实测](design/interaction.md)。
- [x] UI-5.26 优化渲染热点及 CPU、内存实际开销。
- [x] UI-5.36 验证缓存上限、正文预览和退订释放。
- [x] UI-5.37 降低 SSH 终端冗余输出，实测静态与实时页面。
- [x] UI-5.38 验证三种刷新模式及偏好持久化（P1）。

#### P5-7 验收和交付

- [x] UI-5.27 将选定设计的视觉差异检查和交互回归接入测试流程。
- [ ] UI-5.39 完成大数据、反复切换及 8～24 小时稳定性验证。 [六项短压实测](design/performance.md)，本轮取消长稳。
- [x] UI-5.40 报告基线与候选性能差异，解释超过 10% 的变化。
- [x] UI-5.28 在授权 VM 完成真实终端、代理与兼容性验收。
- [x] UI-5.29 同步 README、脱敏效果图、按键表与操作指南（P1）。
- [x] UI-5.30 首版范围完成审查、偏好回退演练及稳定分支集成。长稳等未验项继续单列跟踪。

<a id="node-sync"></a>

### 本地配置节点同步（Node Sync）

[实施说明、接口与验收用例](node-sync.md)包含完整需求。按下列顺序从首个未完成项接手。仅更新托管副本，跟随远程订阅，无独立调度周期。

- [x] NS-1 定义关联模型、持久化和兼容策略，覆盖旧索引、重启与备份恢复。
- [x] NS-2 实现指定来源、按名称匹配、同名覆盖、别名与手动关联预览。
- [x] NS-3 局部替换托管 YAML 节点，验证其他内容不变及失败不写入。
- [x] NS-4 扩展控制面与客户端，支持查询、预览、保存和手动同步。
- [x] NS-5 接入定时、TUI 和 CLI 更新，合并批量同步，验证事务与回滚。
- [x] NS-6 实现配置级和节点级暂停、恢复、解除关联与来源删除处理。
- [x] NS-7 实现配置页同步管理、来源排序、关联编辑及双语键鼠操作。
- [x] NS-8 代理页将上游缺失显示为超时，覆盖过滤、重新出现和切换配置。
- [x] NS-9 完成集成、并发、故障恢复、性能及终端验收，记录脱敏证据。
- [x] NS-10 同步用户指南、按键、协议、持久化与发布说明，核对未验项。
