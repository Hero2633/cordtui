# Obsidian · v0.1.0 终端实测

采用[第二轮原型](round2.md)的六页连续导航和 Obsidian 层次，代理页引入 Aurora 的延迟条。100 列起显示侧栏，缩小时导航移至顶部。三套原型各自的布局仍可在样例中比较。正式客户端切换色板时保留位置和操作习惯。

## 双尺寸实拍

以下为 Ghostty 中使用脱敏数据运行正式渲染器的截图。旧版对照见[仪表盘](baseline/Dashboard.png)、[代理](baseline/Proxies.png)和[常规](baseline/Tools-General.png)。

| 页面 | 120×36 | 80×24 | 操作与判断 |
| --- | --- | --- | --- |
| 仪表盘 | [宽屏](obsidian/120x36/Dashboard.png) | [窄屏](obsidian/80x24/Dashboard.png) | 按 1，点导入订阅或按 a。成功后检查配置页选中项，再决定是否启用。出口探测失败时清除旧旗帜，按 i 重试，字体缺字按 f |
| 代理 | [宽屏](obsidian/120x36/Proxies.png) | [窄屏](obsidian/80x24/Proxies.png) | 按 2，移动焦点后核对生效标记。点击延迟测速，点击节点切换 |
| 配置 | [宽屏](obsidian/120x36/Profiles.png) | [窄屏](obsidian/80x24/Profiles.png) | 按 3，校验后启用。E 编辑当前配置扩展，失败时检查报错 |
| 请求 | [宽屏](obsidian/120x36/Requests.png) | [窄屏](obsidian/80x24/Requests.png) | 按 4，筛选连接、查看详情、切换 DNS，Esc 返回 |
| 流量 | [宽屏](obsidian/120x36/Traffic.png) | [窄屏](obsidian/80x24/Traffic.png) | 按 5，切换周期，点击柱形或排行查看明细 |
| 工具 | [宽屏](obsidian/120x36/Tools.png) | [窄屏](obsidian/80x24/Tools.png) | 按 6，滚轮或方向键定位，点击或 Enter 进入子项 |
| 常规 | [宽屏](obsidian/120x36/General.png) | [窄屏](obsidian/80x24/General.png) | 从工具首项进入，核对暂存值，保存后检查热重载反馈 |

离线查看可运行以下命令。样例不连接守护进程。实际业务操作见[用户指南](../user-guide.md)和[键鼠表](../keybindings.md)。

```bash
cargo run --locked -p cordtui-tui --example design_preview -- baseline
cargo test --release -p cordtui-tui --test click_paths -- --include-ignored --nocapture
scripts/design/capture.sh target/design/obsidian
(cd target/design/obsidian && sha256sum --check ../../../scripts/design/obsidian.sha256)
```

## 交互与配置

- 正式渲染器采集中英双语各 7 种尺寸，每种 28 屏，共 392 份。CI 对两种语言的 80×24、120×36 各检查 7 屏的字符和样式摘要。变更时先看图再更新摘要。
- 在 Linux 虚拟机运行 release 版测试。60×20、80×24、100×30、120×36、160×45 双语合计 17,523 次模拟点击，覆盖 174 类可点击目标。用当前帧可见坐标检查命中、动作派发、状态机和弹层拦截。另有四类背景、正文和滚动区域。此计数衡量交互覆盖，外部副作用单独核对。
- 实机使用临时 HOME、Unix Socket、挂载和网络命名空间、独立 cordd 和 Concord 0.1.1。通过 tmux 发送键盘、SGR 鼠标和滚轮事件，135×36 缩至 80×24、60×20 后再放大。未改宿主机代理或用户配置。

| 路径 | 隔离环境中的观察结果 |
| --- | --- |
| 首页、服务与代理 | 三种模式、TUN、系统代理文件生成与清理、内核热启停、内存刷新和释放、策略组切换、单测与组测、筛选排序均有反馈。混合端口改动和重置后核对运行状态，HTTP 和 SOCKS5 经代理访问本地健康检查成功 |
| 配置与扩展 | 本地 HTTP 订阅和文件导入、启用、编辑、排序、校验、单项及全部更新、预览、导出、扩展保存、无凭据节点分享、确认删除。导出文件权限 0600 |
| 请求与流量 | 对保持中的两条连接分别执行单条及全部断开，核对 TCP EOF。自建 DNS 查询返回预设记录，清理 DNS 和 FakeIP 缓存。检查日周月、单柱和三类排行下钻 |
| 工具与二级功能 | 本地规则集导入、更新和预览，Geo 开关、间隔及 URL 重置，日志导出，备份校验、恢复并重载。日志和备份权限 0600。检查订阅定时关闭、6/12/24 小时及自定 8 小时，切换八色板、语言，重启核对快捷键 |
| 覆写 | 逐组填写、保存、清空，对照 overrides.yaml 与运行目录 active.yaml。常规 24、网络 6、TUN 19、Sniffer 11、NTP 6、DNS 核心 12、FakeIP 5、Nameserver 9、回退过滤 5，共 97 项一致 |
| 回退演练 | 新版保存 Obsidian，基线 8d956c5 能读取偏好、执行 status、打开同一测试配置。再启动新版仍选中 Obsidian，保留 F7。若旧版重存偏好，新版沿用旧版选择 |

## 性能与边界

按[验收方法](acceptance.md)用同一台 Linux x86_64 虚拟机、musl release、120×36 PTY、相同隔离服务对照。下表取每页 3 轮各 30 秒复测的中位数，括号内为 CPU 范围。RSS 为每轮采样峰值的中位数。输出统计 PTY 原始字节，实际 SSH 流量取决于传输环境。

| 页面 | 客户端 | 单核 CPU % | RSS MiB | 输出 B/s |
| --- | --- | ---: | ---: | ---: |
| 仪表盘 | 8d956c5 | 0.266（0.233–0.266） | 5.92 | 142.91 |
| 仪表盘 | Obsidian | 0.233（0.200–0.300） | 5.71 | 110.50 |
| 工具 | 8d956c5 | 0.233（0.200–0.233） | 6.12 | 92.33 |
| 工具 | Obsidian | 0.200（0.200–0.233） | 5.89 | 49.96 |

仪表盘和工具输出分别下降约 23% 和 46%。此前每页 3 轮各 60 秒，候选 CPU 中位数分别为 0.217% 和 0.200%。1,000 节点与 1,000 连接样例中，切页 1,000 次、开关命令面板 1,000 次、切换色板 500 次。3,500 帧状态更新与 TestBackend 绘制 P50 1.054 ms、P95 3.366 ms，未计网络和终端显示延迟。

未使用真实订阅、第三方身份或线上流量。Tailscale 验证停用状态的设备名保存，MITM 验证主机规则校验与 HTTP/2 设置，未对外入网、签发受信证书或截取流量。公网出口、Geo 下载和在线版本检查的成功路径依赖外部环境。覆写逐值核对到加载文件，未触发系统校时等外部行为。10 分钟分项长测、持续日志压力、8～24 小时稳定性及不同终端字体与色彩能力仍按[路线图](../roadmap.md)跟踪。
