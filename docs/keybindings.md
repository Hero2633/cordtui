# 快捷键与鼠标交互规范（Keybindings & Mouse）

所有页面均遵守本规范，保证**键盘与鼠标操作完全对等**（与 `crates/tui/src/{input,hit_map,action}.rs` 严格一致）。

---

## 一、全局快捷键（非文本输入模式下始终生效）

| 按键 | 对应 `Action` | 行为说明 |
| :--- | :--- | :--- |
| `1` ~ `6` | `SwitchTab(Tab)` | 直达 6 个主页面（`1` 仪表盘 / `2` 代理 / `3` 配置 / `4` 请求 / `5` 流量统计 / `6` 工具） |
| `Tab` / `Shift+Tab` | `NextTab` / `PrevTab` | 循环切换 6 个主页面 |
| `Ctrl+P` 或 `:` | `OpenCommandPalette` | 打开模糊搜索命令面板 |
| `?` | `ToggleHelpModal` | 打开/关闭快捷键帮助浮层 |
| `m` | `CycleMode` | 循环切换代理模式（Rule → Global → Direct） |
| `r` | `RefreshCurrentView` | 刷新当前页面数据 |
| `Esc` | `DismissOverlay` | 依次关闭弹窗 → 退出搜索模式 → 从工具二级子页返回菜单 → 清除临时提示 |
| `q` | `Quit` | 无弹窗且非输入模式时退出 TUI（不影响后台 `cordd` 与内核） |
| `Ctrl+C` | `ForceQuit` | 任何状态下立即恢复终端并退出 TUI |

---

## 二、通用列表与网格导航

| 按键 | 对应 `Action` | 行为说明 |
| :--- | :--- | :--- |
| `↑` / `k` | `MoveUp` | 列表/网格光标上移 |
| `↓` / `j` | `MoveDown` | 列表/网格光标下移 |
| `PageUp` / `Ctrl+U` | `PageUp` | 向上翻页 |
| `PageDown` / `Ctrl+D` | `PageDown` | 向下翻页 |
| `g` / `Home` | `JumpTop` | 跳至列表顶部 |
| `G` / `End` | `JumpBottom` | 跳至列表底部 |
| `←` / `h` | `FocusLeft` | 多栏/卡片网格向左移动焦点或切换子页签 |
| `→` / `l` | `FocusRight` | 多栏/卡片网格向右移动焦点或切换子页签 |
| `/` | `EnterSearch` | 进入当前页实时过滤输入（搜索态下 `Ctrl+U` 清空输入，`Esc` 退出） |
| `Enter` | `Confirm` | 执行当前焦点项的主操作 |

---

## 三、6 大主页面与工具二级子页专属快捷键

| 页面 / 子页 | 按键 | 行为说明 |
| :--- | :--- | :--- |
| **1 仪表盘（Dashboard）** | `T` / `Space` | 切换 TUN 虚拟网卡开关 |
| | `L` | 切换 Allow LAN（允许局域网代理）开关 |
| | `p` | 刷新仪表盘探测（受自动探测配置控制） |
| | `a` / `e` | 导入订阅 / 切换语言 |
| | `i` / `f` | 重新探测出口 / 在旗帜与两位地区码之间切换 |
| | `E` / `y` / `u` | 引擎启停 / 系统代理 / 更新当前配置 |
| | `M` / `P` / `S` | 查看内存、配置、服务详情 |
| **2 代理（Proxies）** | `[` / `]` | 切换上一个 / 下一个策略组 |
| | `Enter` | 切换当前策略组选中节点 |
| | `L` | 定位并滚动至当前策略组已选中节点 |
| | `Home` / `End` | 定位组内首尾。列表视图中首次 `Enter` 展开折叠组 |
| | `t` | 测试当前高亮节点延迟 |
| | `T` | 并发测试当前分组全部节点延迟（`Semaphore(16)`） |
| | `u` | 取消当前分组的固定节点（恢复自动选择） |
| | `s` | 循环切换节点排序（默认 / 延迟升序 / 名称字母序） |
| | `v` / `d` / `c` / `H` | 切换分组或列表、密度、卡片大小、隐藏超时。与排序和分组选择一起自动保存 |
| **3 配置（Profiles）** | `Enter` | 激活选中配置（覆写合并 → `concord -t` 校验 → 原子落盘 → 热重载） |
| | `a` | 弹窗导入新订阅（URL 或本地路径） |
| | `u` | 更新当前选中订阅 |
| | `U` | 更新全部远端订阅 |
| | `v` | 仅执行 `concord -t` 校验并查看告警明细 |
| | `d` | 删除选中配置。涉及关联时先列出影响，用方向键或滚轮查看，默认取消 |
| | `n` | 打开选中本地配置的节点同步 |
| **本地配置 → 节点同步** | `↑` / `↓` / `j` / `k` / 滚轮 | 选行。Home、End 跳到首尾，PageUp、PageDown 翻页 |
| | `/` / Ctrl+U | 搜索、清空。Enter 保留过滤，Esc 清除或返回 |
| | `a` / 空格 / `K` / `J` | 管理来源、勾选、上移、下移。Enter 预览，后选来源优先 |
| | Enter / `d` | 选上游别名，取消建议或解除关联 |
| | `p` / 空格 | 切换总开关或节点开关。在预览中只改草稿 |
| | `u` / `U` | 单个强制同步一次、同步全部。两者均使用缓存，后者跳过单独暂停项 |
| | `s` / `y` | 核对草稿、确认提交。Tab 或左右键在确认和取消间切换 |
| | `r` / Esc | 刷新、返回。刷新未保存的草稿需确认 |
| **4 请求（Requests）** | `←` / `→` 或 `h` / `l` | 在左栏的「连接」「HTTP」「DNS」之间切换（DNS 页签自动开启 `dns.watch` 全流量实时流，并加载最近历史） |
| | `b` | 固定查看已关闭连接或恢复实时列表。没有活跃连接时自动展示历史 |
| | `n` | 弹窗发起一次主动 DNS 查询（`dns.query`） |
| | `x` | 断开当前选中活跃连接 |
| | `X` | 断开全部活跃连接（需二次确认弹窗） |
| | `s` | 切换连接排序字段（开始时间 / 下载量 / 上传量 / 速率） |
| | `Space` | 暂停/恢复连接列表刷新 |
| **5 流量统计（Traffic）** | `v` | 循环切换统计周期（日 / 周 / 月）；顶部展示 `24h 持久化` 徽章（读取 `cordd` 持久化账本） |
| | `[` / `]` | 翻页查看上一周期 / 下一周期统计报表 |
| | `←` / `→` / `Backspace` | 选择上一柱、下一柱、取消下钻。鼠标再次点击同一柱也可取消 |
| | `a` / `d` / `n` | 打开应用、域名、节点全榜。直接输入搜索，方向键选择，`Enter` 或点击行查看交叉明细 |
| **6 工具 → 主菜单 / 网络** | `Enter` / `Space` | 进入二级子页；在「网络」子页开关布尔项（TUN / 系统代理 / Allow LAN / IPv6 / TCP 并发）或弹窗编辑 `mixed-port` |
| | `f` | 清理全部 DNS & Fake-IP 缓存 |
| | `g` | 更新 GeoIP / GeoSite 数据库 |
| **6 工具 → 资源（Resources）** | `←` / `→` 或 `h` / `l` | 切换规则、外部集合和 Geo 页签 |
| | `U` | 更新全部集合与 Geo 数据库 |
| | `a` / `i` / `p` | 在 Providers 新建、导入 YAML、预览所选规则集文件（含 .mrs） |
| | `a` / `i` / `e` / `Enter` | 在 Geo 切换自动更新、选择小时数、编辑 URL（留空重置）、更新所选数据库 |
| | `u` / `t` | 在 Providers 页签更新选中集合 / 执行代理集健康检查 |
| | `g` | 更新 GeoIP / GeoSite 数据库 |
| **6 工具 → 核心 → DNS** | `n` | 弹窗执行主动 DNS 查询 |
| | `f` | 清理 DNS & Fake-IP 缓存 |
| **6 工具 → 核心 → 日志（Logs）** | `Space` | 暂停/恢复日志滚动 |
| | `f` | 循环精确级别（全部 / Debug / Info / Warning / Error），第一行胶囊调整最低订阅级别 |
| | `L` / `Enter` / `e` | 切换内核日志级别、查看单条详情、导出当前筛选结果到新文件 |
| | `c` | 清空当前屏幕日志缓存 |
| **6 工具 → 核心 → Tailscale** | `Enter` / `Space` | 将当前高亮的可用对端节点设为 / 取消 Exit Node |
| | `c` | 清除当前 Tailscale Exit Node |
| **6 工具 → MITM** | `Space` | 切换 MITM HTTPS 抓包开关 |
| | `g` | 生成 / 刷新 MITM CA 证书 |
| **6 工具 → 设置 → 备份与恢复** | `h` / `l` / `Enter` | 切换或自定义 `cordd` 内置订阅自动更新间隔（`关闭 / 6h / 12h / 24h / 自定义(0..720h)`，持久化至 `cordd-settings.json`） |

---

## 四、命令面板内置指令（`Ctrl+P` / `:`）

每次打开默认搜索全部分类。Tab 与 Shift+Tab 或点击标签切换命令、节点、订阅、设置。上/下方向键、Ctrl+P / Ctrl+N、滚轮移动焦点，Home / End 跳到首尾。Ctrl+U 清空，Enter 或点击打开，Esc 关闭。最近五项只在本次会话中保留。节点和订阅搜索只定位，再按 Enter 才会切换。

内置命令支持英文、中文与拼音子串模糊匹配（完整定义见 `crates/tui/src/action.rs` `COMMAND_SPECS`）：
- **页面跳转**：`requests`、`traffic`、`logs`、`dns`、`dns query`
- **代理模式**：`mode rule` / `mode global` / `mode direct`
- **TUN 与系统代理**：`tun on` / `tun off` / `tun toggle`、`sysproxy on` / `sysproxy off` / `sysproxy toggle`
- **节点测速与探针**：`delay group`、`probe refresh`
- **配置与订阅**：`profile reload` / `profile update-all` / `profile node-sync`
- **缓存与资源**：`cache flush-dns` / `cache flush-fakeip`、`geo update`
- **连接管理**：`connections close-all`
- **界面语言**：`lang zh` / `lang en` / `lang toggle`
- **退出**：`quit`

---

## 五、鼠标交互规范

所有可交互组件在每帧渲染时注册到 `HitMap`（见 `crates/tui/src/hit_map.rs`），支持以下鼠标动作：

| 区域 / 页面 | 鼠标动作 | 对应 `MouseTarget` / 行为说明 |
| :--- | :--- | :--- |
| **全局导航与底栏** | 单击侧栏或窄屏顶栏导航项 | `Tab(Tab)`：切换 6 个主页面 |
| | 左键单击页面顶栏/底栏胶囊按钮 | `RefreshButton`、`ToggleLanguageButton`、`CommandPaletteButton`、`HelpButton`、`QuitButton` |
| **1 仪表盘（Dashboard）** | **左键单击状态卡右侧 `ON`/`OFF` 纯色块徽章** | `OverviewToggleEngine`：调用 `start_engine` / `stop_engine` 热启停核心引擎 |
| | 左键单击刷新出口 IP / 刷新探针 / 更新激活配置 | `OverviewRefreshExitIp`、`OverviewRefreshProbes`、`OverviewUpdateActiveProfile` |
| | 左键单击出站模式胶囊 / 系统代理 / Allow LAN / TUN | `ModeOption(TunnelMode)`、`SystemProxyToggle`、`OverviewAllowLanToggle`、`OverviewTunToggle` |
| | 左键单击左下 3 胶囊（连接/请求/DNS）与策略组快捷卡 | `DashboardActivityTab`、`OverviewConnectionsCard`、`OverviewDnsCard`、`OverviewProxyGroupCard` |
| **2 代理（Proxies）** | 左键单击策略组胶囊 / 操作按钮 | `ProxyGroupRow`、`ProxiesTestAllButton`、`ProxiesLocateButton`、`ProxiesSortButton`、`ProxiesSearchButton`、`ProxiesUnfixButton` |
| | **左键单击节点卡片主体**（点延迟数字只测速） | `ProxyNodeRow`：选中并**立即切换**节点（无需双击） |
| **3 配置（Profiles）** | 单击选中一行，点「启用」或双击行（300ms 内同坐标）激活 | `ProfileRow` 和 `ProfileActivate`。行内提供更新/校验/删除按钮（`ProfileCardUpdate` / `ProfileCardValidate` / `ProfileCardDelete`） |
| **4 请求（Requests）** | 左键单击「连接 / HTTP / DNS」页签、发起查询、排序/暂停/搜索/断开 | `RequestsLeftTab`、`RequestsNewDnsQueryButton`、`RequestsHotHostSort`、`ConnectionsSortButton`、`ConnectionHistoryButton`、`ConnectionsPauseButton`、`ConnectionsSearchButton`、`ConnectionCloseSelectedButton`、`ConnectionsCloseAllButton`、`ConnectionRow`、`DnsRecordRow` |
| **5 流量统计（Traffic）** | 左键单击「日 / 周 / 月」胶囊、前后周期翻页、三榜明细入口 | `TrafficRangeOption`、`TrafficPeriodPrev`、`TrafficPeriodNext`、`TrafficRankDetailButton` |
| **6 工具（Tools）** | 左键单击返回菜单 / 菜单项 / 语言 / 自动更新间隔 / 资源页签 / 网络开关 / 日志级别 | `ToolsBackButton`、`ToolsMenuRow`、`ToolsLanguageOption`、`ToolsResourcesTab`、`ToolsModeOption`、`ToolsNetworkRow`、`ToolsProviderUpdate`、`ToolsProviderHealthcheck`、`LogLevelFilter` 等 |
| | **工具 → 核心 → Tailscale** | 左键单击对端 Peer 行（`ToolsTailnetPeerRow`）设为/切换 Exit Node；单击清除按钮（`ToolsTailnetClearExitButton`）清除 Exit Node |
| | **工具 → MITM** | 左键单击抓包开关（`ToolsMitmToggleCaptureButton`）、生成 CA 按钮（`ToolsMitmGenerateCaButton`）及 HTTP 交换记录行（`ToolsMitmExchangeRow`） |
| **弹窗与滚动** | 左键单击弹窗按钮 / 遮罩区 | `ModalConfirm` / `ModalCancel` 执行确认或取消；单击弹窗外 `ModalBackdrop` 关闭弹窗（等价于 `Esc`） |
| | 滚轮上/下（`ScrollUp` / `ScrollDown`） | 按鼠标所在 `ScrollRegion` 独立滚动对应栏（步长 3 行）；弹窗打开时阻断底层列表滚动 |

悬停提示只在鼠标跨越可操作区域时更新。仪表盘的国旗与订阅导入分别对应 `ToggleExitFlag`、`ProfilesImportButton`。

### 命中优先级规则
`HitMap` 在每帧渲染前清空并按绘制顺序追加 `(Rect, MouseTarget)`，命中与滚轮检测均**倒序遍历**：
1. 弹窗/命令面板层（最顶层，包含全屏 `ModalBackdrop`，防止点穿或滚穿底层列表）；
2. 页面标题区右侧胶囊按钮与二级子页返回按钮；
3. 主工作区卡片、列表项与滚动容器；
4. 宽屏侧栏或窄屏顶部导航与底部快捷栏（`[ Ctrl+P 命令面板 ]`、`[ ? 帮助 ]`、`[ q 退出 ]`）。

## 配置扩展与个性化

| 页面 | 按键 | 行为 |
| --- | --- | --- |
| 配置 | `E` / `S` | 编辑扩展 YAML / 查看自定义节点分享链接 |
| YAML 编辑器 | 方向键、Home / End、Ctrl+Home / End、PageUp / PageDown | 移动光标、行首尾、文档首尾、翻页。支持点击定位和滚轮 |
| | Ctrl+S、Ctrl+U、Esc | 校验保存、清空、返回。放弃草稿前按 `y` 确认，Esc 继续编辑 |
| 工具 → 设置 → 常规 | Enter / `s` / `r` / `y` | 编辑 / 保存并尝试重载 / 重置一项 / 编辑覆写 YAML |
| 通用覆写表单 | `R` / 单击放弃修改 | 确认后从磁盘读取最新值，取消保留草稿。小写 `r` 只重置单项 |
| 主题 | `j` / `k`、滚轮、Enter、`c`、`f`、`d` | 移动色板焦点，Enter 应用或轮换，`c` 切换界面密度，`f` 轮换刷新策略，`d` 切换今日流量。也可点击选项 |
| 快捷键管理 | Enter → F1–F12 或 Alt+a–z | 设置绑定，录制时 Delete 清除，Esc 取消 |
| 关于 | `u` / `e` | 查询正式版 / 显示代理环境变量 |

停机、恢复备份、清除 Tailnet 授权密钥或保存删除 Age 私钥时，确认框默认选中取消。按 y 或点击确认才执行。按 Esc 返回，恢复和元数据编辑保留表单。
