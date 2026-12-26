# Changelog

本项目变更记录遵循 [Keep a Changelog](https://keepachangelog.com/zh-CN/1.1.0/) 规范，版本号遵循 [语义化版本（SemVer）](https://semver.org/lang/zh-CN/)。

## [Unreleased]

## [0.1.2] - 2026-12-27

### 交互与恢复

- 停止引擎、恢复备份和清除密钥时默认选中取消。等待回执时阻止重复提交，关闭后迟到的回执不再改写新表单。
- 导入、端口和日志导出失败时在表单内显示原因并保留草稿。保存超时或断连后提示先核对结果，等待重载的恢复不再显示为已生效。
- 按数据流显示重连状态，重连后刷新当前页，修正日志空闲时的残留提示。配置和外部集合区分加载、失败重试和空列表，忽略过期的集合预览。

### 终端显示

- 单色终端用文字区分成功、警告和错误，确认框反显当前焦点。改善 Ocean 选中行与 Light 警告文字在 256 色终端下的对比度。
- 资源页在窄屏优先显示完整的“更新全部”按钮，空间不足时缩短页签并隐藏计数。

## [0.1.1] - 2026-12-26

- 适配 `NO_COLOR` 和 256 色终端。修复迟到的保存通知关闭其他编辑框、队列满时误解除保存锁、资源预览后仍提示加载中。导入外部集合后在当前页补查一次下载结果。

- 统一单字段弹窗，长输入保留光标前的字符，短预览按内容调整高度。订阅链接失焦后隐藏路径与查询参数。

- YAML 编辑器可移动光标、点击定位并在放弃草稿前确认。单条配置扩展保存前检查更新冲突，需配套升级守护进程。修复集合文件路径误拒绝 `./` 前缀。

- 外观页新增省资源、均衡和流畅三档刷新，可按 `f` 切换，按用户保存。所有档位保留真实采样、日志和即时键鼠响应。

- 修复代理列表键盘定位到屏幕外、折叠组直接切换节点和异步排序后点错行。代理与连接复用排序索引，按视口构建卡片和命中区域。

- 仅在仪表盘订阅内存，工具页等静态画面跳过未变化的流量刷新。限制每批后台事件用时，弹窗按色板直接绘制。按 Linux 实际 RSS 统计客户端内存，兼容非 4 KiB 页大小。

- 本地配置可从多个已导入订阅同步静态节点。支持同名建议、别名、双层暂停、批量更新和删除来源前的影响确认。只更新托管副本。缺失时保留本地节点，并在激活配置显示超时。[操作与验证](docs/design/node-sync.md)。

- 订阅下载失败时隐藏请求地址、错误响应和自定义头参数。分块下载也会在接收时检查大小限制。

- 新增三档全局界面密度和色板预览，改进窄屏请求数值、流量缺样本提示、订阅更新状态与英文快捷键显示。

- Ctrl+P 搜索命令、节点、策略组、订阅与设置。支持按 YAML 键名定位和最近五项，保留原有命令和确认操作。

- 修复模式、TUN 和网络热改在重载与重启后丢失的问题。按订阅恢复手动节点和自动组固定，保留自动策略的正常选择。旧版升级说明见[持久化审计与恢复验证](docs/persistence.md)。
- 合并配置激活与内核校验，保存失败时回滚，多客户端收到更新通知。表单和 YAML 编辑可检测过期写入。按 `R` 并确认可放弃表单修改。修复单条订阅无法重新跟随全局更新策略。
- 保存语言和地区码偏好，并合并多客户端对不同设置的修改。

- 修复规则模式出口 IP 和地区误用首个策略组、内网 IP 显示 TUN 地址的问题。按 `i` 可立即重测。
- 修复仪表盘最近请求计数和列表不符、短连接消失的问题。请求页按 `b` 或点击“历史”可查看最近 64 条已关闭连接。请同时升级 `cordd` 和 `cordtui`。

- 自动保存代理页排序、视图、密度、卡片大小、隐藏超时、当前组和折叠状态，退出前等待最后一次偏好写入。

- 修复节点卡片协议样式覆盖延迟颜色的问题。代理页和仪表盘统一加粗延迟并分级显示，保留单击数字测速。

## [0.1.0]

### 界面与体验

- 首次发布采用 Obsidian，支持 100 列自适应侧栏、六页连续导航、仪表盘导入订阅和出口旗帜切换。
- 节点列表分开显示当前焦点和生效状态，点击延迟单独测速。配置列表增加「启用」，工具首项为常规设置。
- 保留旧主题名，新增 Obsidian、Aurora 和 Ember。修复 Geo 自动更新点击区域、色板重叠和流量单柱下钻文字残留。
- 终端输入立即反馈，后台事件合并绘制。详见[实测与适用范围](docs/design/obsidian.md)。

### Breaking Changes
- **移除路线 1（独立 REST/WS 模式）与双模式切换，收敛为单一 `cordd` 守护进程架构**：
  - 删除 `crates/backend-rest` crate，Cargo Workspace 收敛为 7 个 crate（`domain`、`concord-ipc`、`cordd`、`backend-daemon`、`profile-store`、`tui`、`app`）。
  - 删除 `packaging/systemd/concord.service`、`cordtui-update.service`、`cordtui-update.timer` 与 `docs/route1-gaps.md`；`cordd.service` 移除 `Conflicts=concord.service`。
  - `scripts/install.sh` 移除 `--backend`、`--mode user`、单用户部署模式以及 `app.toml` / `overrides.yaml` 模板生成，改为 root 一键安装 `concord`、`cordd`、`cordtui` 与 `cordd.service` 并立即 `systemctl enable --now cordd.service`，同时自动将 `$SUDO_USER` 加入 `cordtui` 组。
  - 移除 TUI 中与路线 1 对应的降级文案与「附着采样」回退逻辑；订阅定时更新改为由 `cordd` 内置调度，间隔可在 TUI 中设置并持久化。
  - 不再保留旧版配置兼容迁移（早期开发版本）。

### Added
- **零配置安装与首次启动体验**：安装后无需任何手动配置即可运行 `cordtui`；未导入订阅时仪表盘仅显示轻量提示，不弹窗；支持在「工具 → 设置 → 备份与恢复」配置并持久化订阅自动更新间隔（`<state_dir>/cordd-settings.json`）。
- **原生守护进程架构（原 Phase 3 `T12` ~ `T14`）**：
  - `crates/concord-ipc`：上游 Concord 原生 IPC 协议客户端（`PROTOCOL_VERSION = 1`、`concord-ipc/1` 双向 HMAC-SHA256 握手、4B LE 帧、JSON-RPC 2.0 并发多路复用、`$/cancel`、`$/credit` 背压流、双版本兼容 DTO 与 `ConcordProcess` 子进程托管）。
  - `crates/cordd`：常驻守护进程（二进制名 `cordd`），托管 `concord` 子进程与崩溃退避重启、单调 `seq` 四步同步与 `Resync` 自愈、引用计数按需流扇出、24h 持久化流量账本 `PersistentLedger`、统一出口/服务探针、外部配置防符号链接 Staging（`<state_dir>/runtime/active.yaml`）、内置订阅定时更新及 `/run/cordtui/ctl.sock` 多客户端控制面服务器。
  - `crates/backend-daemon` 与 `domain::daemon_proto`：纯领域控制面协议 `CtlEnvelope`、`DaemonBackend` 与 `DaemonProfileStore` 远程代理。
  - `profile-store`：宿主模式外部控制器剥离，实现纯 Unix Socket 隔离。
  - TUI 6 大主页面全量原生能力：精确内核运行时长、仪表盘右侧 `ON`/`OFF` 核心热启停按钮、`proxy.watch`、`dns.watch` 全流量实时 DNS 流、24h 持久化流量账本、`mesh.watch` Tailscale 节点/Exit Node 管理与 MITM 抓包/CA 管理。
  - `.github/workflows/release.yml`：`cargo zigbuild` 4 目标（`x86_64`/`aarch64` × `gnu`/`musl`）构建并打包 `cordtui` 与 `cordd` 双产物。
- **完整终端交互与运维 CLI**：交付Obsidian 六大主页面、按显示列宽布局的图标、中英双语热切换、键盘/鼠标全对等交互、模糊搜索命令面板，以及 `status`、`mode`、`switch`、`tun`、`sysproxy`、`proxy-env`、`profile`、`upgrade`、`uninstall` 非交互子命令。

### Changed
- **文档与打包精简**：全部项目文档、安装脚本与 systemd unit 统一对齐单一 `cordd` 守护进程架构与零配置安装流程。
- **底栏提示体验优化**：移除系统代理状态异步刷新时触发的冗长底栏横幅提示，保持底栏聚焦关键操作反馈与当前页快捷键提示。
