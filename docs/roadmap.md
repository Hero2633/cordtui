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
- **6 大主页面（1:1 复刻 FlClash 信息架构，支持中英双语热切换与纯单宽零错位图标）**：
  - **仪表盘**：运行状态、右侧 `ON`/`OFF` 核心启停按钮、精确内核运行时长、出口 IP 与归属组织、代理模式切换（Rule / Global / Direct）、系统代理（无头 Linux 环境代理）与 TUN 开关、Braille 实时上下行波形与总流量、内网 IP/Allow LAN、2×2 服务延迟探针、内存占用、3 胶囊（连接/请求/DNS）与策略组快捷卡；未导入订阅时仅显示轻量提示，不弹窗。
  - **代理**：横向策略组胶囊、多列高密度节点卡（单击直接切换）、单节点与整组并发延迟测试、排序、模糊搜索、定位与取消固定。
  - **配置**：3 列订阅卡片（流量/到期进度条）、本地 YAML 与 HTTP 订阅导入、多 Profile 切换、覆写合并与外部控制器剥离、`concord -t` 预校验告警展示与热重载。
  - **请求**：双栏分析台（活跃连接过滤/排序/断开、主动 DNS 查询与 `dns.watch` 全流量实时流；右栏抓包概览、实时吞吐、分流质量与热点主机）。
  - **流量统计**：日/周/月周期切换、堆叠柱图与「应用 / 域名 / 节点」三榜（`cordd` 提供 24h 持久化账本，跨重启恢复）。
  - **工具**：分组菜单与二级子页——资源（规则与代理集/规则集/Geo 更新）、核心（网络热改、DNS、实时日志流、Tailscale 面板）、MITM（抓包开关、CA 生成与交换记录）及设置（中英双语、主题、订阅自动更新间隔、快捷键、路径信息）。
- **无头服务器运维与部署**：全套非交互 CLI 子命令（`status` / `mode` / `switch` / `tun` / `sysproxy` / `proxy-env` / `profile` / `upgrade` / `uninstall`）、一键安装脚本 `scripts/install.sh` 及单一服务单元 `packaging/systemd/cordd.service`。

### 明确不纳入范围
- 桌面/移动端专属功能：系统托盘图标、桌面通知、分应用白名单、GUI 主题字体缩放、WebDAV 同步。
- 修改 Concord 内核源码或内嵌 Flutter/Web 运行时。
- 旧式直连 HTTP 控制器模式与旧式非 systemd 托管部署（已于本次收敛中彻底移除）。

## 3. 分阶段里程碑与历史记录

> 注：Phase 1 ~ Phase 2.6 为早期历史里程碑，期间基于直连 HTTP 控制器的旧模式及其适配 crate 已在「架构收敛：零配置守护进程模式」任务中彻底移除，相关能力已统一由 `cordd` + 原生 IPC 承载。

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
