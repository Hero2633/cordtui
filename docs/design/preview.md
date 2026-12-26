# UI-5.07～09 · 第一轮终端原型

> 本页记录提交 `ad13c21`。新版运行命令、六页导航、快捷键、截图和测量结果见[第二轮](round2.md)。

**UI-5.10 待用户选型。** 推荐 A 的导航和仪表盘，代理页吸收 B 的延迟比较，设置沿用 A 的分类。若只选一套，建议 A。80 列仍可同时读出口、系统代理、TUN、四项服务与上下行，适合日常 SSH。选定后再实施正式设计系统。

[在浏览器打开本地对照页](preview/index.html)可在 24 张原图之间切换。代码托管页面可直接点下表。截图来自本地 Linux VTE 0.84 运行 musl release 的终端窗口，使用 DejaVu Sans Mono 13 和系统中文回退。每格两张图依次为 120×36、80×24。

| 方向 | 仪表盘 | 代理节点 | 常规设置 |
| --- | --- | --- | --- |
| A · Obsidian | [120x36](preview/120x36/Obsidian-Dashboard.png) / [80x24](preview/80x24/Obsidian-Dashboard.png) | [120x36](preview/120x36/Obsidian-Proxies.png) / [80x24](preview/80x24/Obsidian-Proxies.png) | [120x36](preview/120x36/Obsidian-General.png) / [80x24](preview/80x24/Obsidian-General.png) |
| B · Aurora | [120x36](preview/120x36/Aurora-Dashboard.png) / [80x24](preview/80x24/Aurora-Dashboard.png) | [120x36](preview/120x36/Aurora-Proxies.png) / [80x24](preview/80x24/Aurora-Proxies.png) | [120x36](preview/120x36/Aurora-General.png) / [80x24](preview/80x24/Aurora-General.png) |
| C · Ember | [120x36](preview/120x36/Ember-Dashboard.png) / [80x24](preview/80x24/Ember-Dashboard.png) | [120x36](preview/120x36/Ember-Proxies.png) / [80x24](preview/80x24/Ember-Proxies.png) | [120x36](preview/120x36/Ember-General.png) / [80x24](preview/80x24/Ember-General.png) |
| 正式渲染器 | [120x36](preview/120x36/Baseline-Dashboard.png) / [80x24](preview/80x24/Baseline-Dashboard.png) | [120x36](preview/120x36/Baseline-Proxies.png) / [80x24](preview/80x24/Baseline-Proxies.png) | [120x36](preview/120x36/Baseline-General.png) / [80x24](preview/80x24/Baseline-General.png) |

## 怎样比较

```bash
cargo run --locked -p cordtui-tui --example design_preview
# 可指定起始方案
cargo run --locked -p cordtui-tui --example design_preview -- B
```

只使用内存样例，无配置读写、无真实测速、无守护进程请求。按 A/B/C 或点击顶栏立即切换，保留当前页面、节点和草稿。按 1、2、6 或 Tab / Shift+Tab 访问三个样板页。按 e 切换语言，? 查看帮助，Esc 返回，q 退出。最小窗口 60×20。无参数按字母顺序从 A 开始。

| 任务 | 键鼠路径 | 判断与恢复 |
| --- | --- | --- |
| 查看出口和状态 | 1 → m 循环模式，T 切 TUN，方向键选系统代理后 Enter。也可单击对应行 | 模式、开关就地变化，再次操作可恢复。点出口进入代理 |
| 比较与切换 | 2 → 方向键或节点区滚轮 → t → Enter → L。点击延迟模拟重测，单击节点立即切换 | 初始 HK-01 生效，焦点在 JP-01。✓ 与 ▸ 分开，超时与排队有文字。L 回到生效项。Ember 可点组名或按空格折叠，再按展开 |
| 验证端口 | 6 → Home → ↓ → Enter → 7890 → Enter | HTTP 与混合端口冲突，保留输入。退格改末位为 1，Enter 暂存，s 应用到样例。r 恢复继承，s 再应用。Esc 或点遮罩取消编辑，滚轮不会穿透 |
| 查字段 | 6 → [ 或 ] 切组，End 到最后一项。点击布尔行等效于 Enter | 核对键名、订阅值、已生效值和待应用状态。切页保留草稿，退出重置 |

三案共用基线 MockBackend 的出口、当前速率和首批节点。补充相同的 48 秒静态曲线、12 个节点及 9 个常规字段，涵盖排队、超时、未测、继承和覆写。切换节点只改变样例路由，出口探测快照保持固定。正式渲染器对照使用相同流量、节点和初始焦点输入，沿用正式页面的字段范围和布局。预览仅演示上述流程。未实现完整的六页、用户热键、配置持久化、真实网络与异步任务。

## 设计取舍与复核

| 方案 | 信息组织 | 代价 |
| --- | --- | --- |
| A · Obsidian | 石墨底、淡紫蓝焦点。宽屏侧栏，出口与控制分列，设置按分类浏览。80 列折起导航，保留双栏主次关系 | 窄屏节点单列，查看最后几个节点需要滚动。跨类比较设置要切组 |
| B · Aurora | 深蓝底，蓝青双曲线。延迟共用 0～200 ms 标尺，宽屏可看到与当前节点的差值。设置列表与解释并排 | 80 列收起节点比较栏，字段行更密。切入代理页的输出量是三案中最高的 |
| C · Ember | 暖碳黑、琥珀强调和字符落日。地域分组、宽松卡片、纵向折叠设置 | 每次只看一个区域，跨区域查找多一步。大窗口的卡片间留白偏多 |

1. 第一轮用单元格彩色导出对照[原始问题](baseline.md)。80 列保留完整模式、系统代理、四个服务名。将设置键名和解释移到单独区域，修正两行字段的焦点偏移。
2. 第二轮在 VTE 检查中英文布局。降低图表填充面积，把样式限定在文字实际占用的列，避免延迟条轨道、字段名和右侧值互相染色。Ember 设置改成按场景纵向展开。
3. 第三轮在 80 列恢复 A 的非对称主区。对照 100×30、120×36，修正导航与方案切换区的边界，检查延迟刻度和卡片对齐。最终两轮 126 份单元格逐字节相同。七种标准窗口的初始画面中，排除图形字符后，RGB 文字对比度最低约 5.57:1。字体、256 色量化和不同终端对 Braille 的支持仍需单独评估。

主观评审依次为美观、层级、舒适度、色彩、交互、一致性、适配、边界反馈、辨识度。三案共用的交互与边界扣分来自模拟测速、无真实异步失败状态。其余扣分对应上表的窄屏取舍和布局差异。

| 方案 | 分项 | 总分 |
| --- | --- | ---: |
| A | 14 / 15 / 14 / 10 / 13 / 10 / 9 / 4 / 4 | 93 |
| B | 14 / 14 / 13 / 10 / 13 / 10 / 9 / 4 / 5 | 92 |
| C | 14 / 14 / 14 / 10 / 12 / 9 / 8 / 4 / 5 | 90 |

## 虚拟机实测

Linux x86_64，musl release，同一二进制，独立 PTY，120×36 中文，TrueColor。以同一个静态输入流程比较，每次启动后按 1 → 2 → 6，每页等待 0.5 秒，再采 6 秒。运行顺序为基线/A/B/C、B/C/基线/A、C/基线/A/B。各轮取三个页面中最大的 RSS 采样值，表内列中位数和范围。首屏和两次切页的输出字节三轮相同，包含初次进入终端的控制序列。仅统计 PTY 字节，不含 SSH 封包。

| 渲染器 | 单核空闲 CPU | RSS 峰值 MiB | 静置 B/s | 启动 / 切代理 / 切常规 B |
| --- | ---: | ---: | ---: | ---: |
| 正式离线基线 | 0.000% | 2.38（2.33～2.39） | 0 | 20310 / 9541 / 11601 |
| A | 0.000% | 2.15（2.11～2.15） | 0 | 13316 / 5890 / 4532 |
| B | 0.000% | 2.11（2.07～2.16） | 0 | 11695 / 8162 / 5340 |
| C | 0.000% | 2.15（2.10～2.16） | 0 | 9923 / 5134 / 5257 |

36 段静置采样均未增加 CPU tick，100 Hz 下每段一刻度约为单核 0.17%。事件流等待输入或信号，静置无周期绘制。离线基线额外持有一份 AppState，且正式页面功能更多。以上数据只能比较静态样例开销，不能据此推算真实客户端的资源降幅。[稳定版联网参考](baseline.md)另表列出。

补测从启动或输入到虚拟机本地 PTY 收到本轮最后一段输出的毫秒数。连续 25 ms 无新输出视为本轮结束，计时截止到最后一次读取。每种渲染器启动 5 次，循环按 2、6、1 共 60 次切页，候选额外按 50 次 m。按中位数 / P95 列出，启动样本很少。未计客户端显示、SSH 往返或单独的绘制函数耗时。

| 渲染器 | 首屏 ms | 切页 ms | 模式切换 ms |
| --- | ---: | ---: | ---: |
| 正式离线基线 | 6.845 / 7.503 | 1.812 / 2.491 | 未测 |
| A | 2.925 / 3.083 | 1.182 / 1.607 | 0.788 / 1.281 |
| B | 3.008 / 3.306 | 1.362 / 1.894 | 0.772 / 1.153 |
| C | 2.526 / 2.632 | 1.210 / 1.717 | 0.760 / 1.188 |

## 复测与边界

```bash
cargo test -p cordtui-tui --example design_preview
scripts/design/capture.sh target/design/preview-new --preview
python3 scripts/design/render.py target/design/preview-new/zh-120x36/*.cells
cargo build --locked --release -p cordtui-tui --example design_preview
for mode in baseline A B C B C baseline A C baseline A B; do
  python3 scripts/design/measure.py --binary target/release/examples/design_preview --preview "$mode" --seconds 6
done
```

- 复用 [采集与测量流程](acceptance.md)。PNG 离线导出为字体近似，仓库对照图取自真实 VTE 显示。原型专项 4 项通过，覆盖中英文及七个标准尺寸，另加 96×33 和 120×20。正式渲染器 392 份采集与准备提交完全一致。工作区格式、检查、Clippy、201 项测试通过。
- 在授权 VM 私有临时目录运行。独立 tmux 会话验证三套切换、语言、节点与编辑，缩到 80×24 和 60×20 验证 SGR 点击、滚轮、遮罩、Tab 和焦点。PTY 检查 q、Ctrl+C、SIGINT、SIGTERM、SIGHUP 均恢复 termios，退出备用屏并关闭鼠标捕获。服务主进程未变。
- 尚未进行长稳、大列表、生产流量、配置迁移、全套浅色与 256 色、断连重试、完整业务交互回归。原型未进入正式客户端，退出即结束体验。代码回退可在集成分支上 revert 本次原型提交。UI-5.10 等待明确选择，第二次确认仍保留。
