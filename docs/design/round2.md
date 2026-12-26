# UI-5.07～09 · 第二轮终端原型

**UI-5.10 等待选型。** 推荐先试 A 的侧栏与常规设置，再切到 C 看同一组节点。对经常根据延迟切换出口的人，B 的统一标尺更便于比较。正式客户端、配置格式与守护进程保持原样。

[打开三案对照页](round2/index.html)可切换 72 张彩色截图。每套包含六个主页面、导入弹窗及常规设置，均由 Linux 终端实际运行 musl release 截取。仪表盘使用 Ghostty 和 Noto Color Emoji，其余使用 VTE。主字体为 DejaVu Sans Mono 13。按 1～6 切页，I、G 看弹窗和常规，A/B/C 单独查看，0 并排查看。点图查看原尺寸。下表每格依次为 80×24、120×36、135×31。

| 方案 | 仪表盘 | 代理节点 | 配置管理 | 导入订阅 | 常规设置 |
| --- | --- | --- | --- | --- | --- |
| A · Obsidian | [80](round2/80x24/Obsidian-Dashboard.png) / [120](round2/120x36/Obsidian-Dashboard.png) / [135](round2/135x31/Obsidian-Dashboard.png) | [80](round2/80x24/Obsidian-Proxies.png) / [120](round2/120x36/Obsidian-Proxies.png) / [135](round2/135x31/Obsidian-Proxies.png) | [80](round2/80x24/Obsidian-Profiles.png) / [120](round2/120x36/Obsidian-Profiles.png) / [135](round2/135x31/Obsidian-Profiles.png) | [80](round2/80x24/Obsidian-Import.png) / [120](round2/120x36/Obsidian-Import.png) / [135](round2/135x31/Obsidian-Import.png) | [80](round2/80x24/Obsidian-General.png) / [120](round2/120x36/Obsidian-General.png) / [135](round2/135x31/Obsidian-General.png) |
| B · Aurora | [80](round2/80x24/Aurora-Dashboard.png) / [120](round2/120x36/Aurora-Dashboard.png) / [135](round2/135x31/Aurora-Dashboard.png) | [80](round2/80x24/Aurora-Proxies.png) / [120](round2/120x36/Aurora-Proxies.png) / [135](round2/135x31/Aurora-Proxies.png) | [80](round2/80x24/Aurora-Profiles.png) / [120](round2/120x36/Aurora-Profiles.png) / [135](round2/135x31/Aurora-Profiles.png) | [80](round2/80x24/Aurora-Import.png) / [120](round2/120x36/Aurora-Import.png) / [135](round2/135x31/Aurora-Import.png) | [80](round2/80x24/Aurora-General.png) / [120](round2/120x36/Aurora-General.png) / [135](round2/135x31/Aurora-General.png) |
| C · Ember | [80](round2/80x24/Ember-Dashboard.png) / [120](round2/120x36/Ember-Dashboard.png) / [135](round2/135x31/Ember-Dashboard.png) | [80](round2/80x24/Ember-Proxies.png) / [120](round2/120x36/Ember-Proxies.png) / [135](round2/135x31/Ember-Proxies.png) | [80](round2/80x24/Ember-Profiles.png) / [120](round2/120x36/Ember-Profiles.png) / [135](round2/135x31/Ember-Profiles.png) | [80](round2/80x24/Ember-Import.png) / [120](round2/120x36/Ember-Import.png) / [135](round2/135x31/Ember-Import.png) | [80](round2/80x24/Ember-General.png) / [120](round2/120x36/Ember-General.png) / [135](round2/135x31/Ember-General.png) |

## 出口国旗

[原先固定显示 Seoul](round2/Obsidian-before-flag.png) · [启用 DE-01 后](round2/Obsidian-DE.png)。在代理页选中节点并按 Enter，再按 1，国旗和文档示例 IP 会随生效节点更新。只移动焦点或测速不改变出口。每个离线样例指定出口地区，复用 `ExitIpInfo::flag_emoji()`。正式客户端仍以出口探测结果为准。

国旗需要本地终端支持组合地区符号。Ghostty 实测可显示彩旗，测试环境的 VTE 只显示两个字母。按 f 或点击旗帜可在彩旗和纯文本地区码间切换，缺少有效代码时显示「—」。支持中英文、三种布局和窄屏。

对比 `6c91cff` 与国旗版仪表盘，120×36 中文、虚拟机 musl release，三轮并行独立 PTY，每轮静置 5 秒。18 段样本均未新增 CPU tick 或终端输出。A/B/C 的 RSS 峰值中位数由 2.16/2.06/2.09 MiB 变为 2.07/2.09/2.16 MiB，两版总体范围 2.05～2.18 MiB。首屏输出中位数由 13395/11608/10202 B 变为 13408/11621/10214 B，各自波动不超过 1 B。294 份采集中仅 42 份仪表盘变化，正式页面 392 份不变。8 项原型专项与 201 项工作区测试通过。

## 两轮之间的变化

- [第一轮](preview.md)只截取正式导航的 1、2、6，直接把常规放在 6 上。跳号让人难以判断订阅在哪里。现在连续显示仪表盘、代理节点、配置管理、请求分析、流量统计、工具。首页右上和配置页都放了导入入口，空配置时首屏直接引导导入。
- [A 设置旧图](preview/120x36/Obsidian-General.png)每次只能看一组 3 项。[新图](round2/120x36/Obsidian-General.png)在同一个视口列出端口、网络、连接全部 9 项。选中项说明随焦点更新。B 宽屏把说明移到右侧，C 支持点击分类折叠。
- [C 代理旧图](preview/120x36/Ember-Proxies.png)只看得到同一地区的 4 个节点。[新图](round2/120x36/Ember-Proxies.png)按地区分三排，每排 4 个。80 列时改用两列，仍可看到全部 12 个。两轮视觉审查又修正窄屏英文导航、编辑与更新按钮间隔，并在 135×31 为流量曲线腾出更多纵向空间。

三案共用同一份内存状态，包含 4 个配置、12 个节点、48 秒静态速率样本、8 条连接与对应域名用量、9 项常规设置。初始 HK-01 生效，焦点位于 JP-01。切方案保留当前页、焦点、生效项和草稿。

| 方向 | 优点 | 取舍 |
| --- | --- | --- |
| A · Obsidian | 石墨底与淡紫蓝侧栏固定配置和导航。出口与控制分列，135 列节点按三列排列，宽屏常规可直接查配置键 | 侧栏占 19 列，100 列附近主区和节点列数减少。80 列改用顶栏 |
| B · Aurora | 深蓝底、天空蓝下载与薄荷青上传并列。节点按统一 0～200 ms 标尺对照，宽屏显示相对生效项的差值 | 窄屏收起比较详情。短窗口的单行节点更密，延迟条增加切页字节 |
| C · Ember | 暖碳黑、琥珀与字符落日。地区分组便于定位，常规直接展示用途，可折叠分组 | 折叠状态需要额外展开。窄屏每张节点卡只剩两行，地域标题会占用高度 |

## 运行与操作

```bash
cargo run --locked -p cordtui-tui --example design_preview
cargo run --locked -p cordtui-tui --example design_preview -- C --empty
```

授权虚拟机可在独立临时目录运行 `./design_preview` 或 `./design_preview --empty`。不需要安装或连接服务。大写 A/B/C 或点击顶栏切换方案，Tab / Shift+Tab 循环六页，e 切语言，? 看帮助，Esc 返回，q 退出。输入框内按 Esc 取消。I、G 只用于网页对照。

| 任务 | 体验路径和预期 |
| --- | --- |
| 初次导入 | 用 `--empty` 启动，按 a 或点「导入订阅」。Tab 或点击切换示例链接和本地 YAML，输入名称或留空，Enter 后首条自动启用。固定示例来源，请勿输入真实订阅 |
| 日常管理 | 1 或 3 → 小写 a → Enter，新增后按 Enter 或点击行启用。E 改名，u 模拟更新或重载，右侧按钮等效。重名时保留输入，最多 32 条。回到首页查看当前配置与用量 |
| 切换节点 | 2 → 方向键或滚轮 → t 测速 → Enter 切换 → L 定位。点击节点立即切换，点击延迟只模拟重测。C 中空格或点组名折叠与展开 |
| 请求与统计 | 4 → 空格暂停或继续，5 → v 切换今日、本周、本月。两页均可点击行或按 Enter 查看详情 |
| 编辑常规 | 6 → Home → Enter 进入常规。↓ → Enter → 7890 → Enter 触发端口冲突，退格改末位后 Enter 暂存。s 应用，r 恢复继承。遮罩点击或 Esc 取消，滚轮不穿透。Esc 返回工具 |
| 工具范围 | 19 项分为六组。常规、语言、主题和快捷键预览可操作，另 15 项只展示入口与说明。快捷键管理只显示帮助 |

配置、测速、开关、流量和请求均为演示。导入仅改变内存中的配置名、用量和启用状态，所有配置复用同一批节点。编辑仅支持改名。退出即重置。没有下载订阅、读取本地 YAML、发送请求、保存设置或修改系统代理。

## 第二轮六页导航验证与成本（国旗调整前）

Linux x86_64 虚拟机，120×36 中文 TrueColor，musl release。三轮轮换启动顺序为基线/A/B/C、B/C/基线/A、C/基线/A/B，每轮四个独立 PTY 并行。各进程按 1 → 2 → 3 → 4 → 5 → 6 → Enter，每页等待 0.5 秒后静置采样 5 秒。下表取三轮中位数和范围，RSS 取每轮跨页最高采样值。字节统计包括进入备用屏和切页，不含 SSH 封包。

| 渲染器 | 空闲单核 CPU | RSS 峰值 MiB | 静置 B/s | 七屏合计 B | 启动、代理、配置、请求、流量、工具、常规各 B |
| --- | ---: | ---: | ---: | ---: | --- |
| 正式离线基线 | 0.000% | 2.43（2.38～2.43） | 0 | 69735 | 20310 / 9541 / 3764 / 10253 / 6277 / 9004 / 10586 |
| A | 0.000% | 2.17（2.07～2.18） | 0 | 41126 | 13395 / 6865 / 5450 / 4145 / 2115 / 4141 / 5015 |
| B | 0.000% | 2.07（2.06～2.08） | 0 | 39015 | 11609 / 8348 / 5019 / 3222 / 2078 / 4055 / 4684 |
| C | 0.000% | 2.07（2.06～2.07） | 0 | 39155（39154～39155） | 10202 / 7115 / 5613 / 4206 / 2076 / 4046 / 5897 |

84 段样本均无新增 CPU tick。100 Hz 下每段分辨率约为单核 0.2%。静置时等待事件或信号，无定时绘制。除 C 首屏波动 1 B 外，各页输出一致。与[第一轮](preview.md)相同的首页 → 代理路径相比，A 多 975 B，C 多 1981 B，换来同时展示全部 12 个节点及完整导航。切入配置页比正式离线基线多 1255～1849 B，包含 4 条配置、用量条和行操作。基线额外持有 AppState，页面数据范围与预览不同。只能比较相同操作序列的静态成本，不能推断联网性能。

本地 PTY 从启动或输入至最后一段输出，连续 25 ms 无输出作为结束判据。单位为毫秒，列中位数 / P95。每种方案 5 次启动、60 次切页（循环 2、6、1）、50 次首页 m 切模式。未计绘制函数单独耗时、网络往返与客户端显示时间。

| 方案 | 首屏 | 切页 | 模式切换 |
| --- | ---: | ---: | ---: |
| 正式离线基线 | 6.812 / 7.011 | 1.656 / 2.226 | 未测 |
| A | 2.989 / 3.119 | 1.268 / 1.686 | 0.912 / 1.466 |
| B | 2.876 / 2.981 | 1.427 / 1.871 | 0.852 / 1.358 |
| C | 2.897 / 3.145 | 1.215 / 1.842 | 0.793 / 1.113 |

```bash
cargo test -p cordtui-tui --example design_preview
scripts/design/capture.sh target/design/preview-round2 --preview
cargo build --locked --release -p cordtui-tui --example design_preview --target x86_64-unknown-linux-musl
bin=target/x86_64-unknown-linux-musl/release/examples/design_preview
for order in 'baseline A B C' 'B C baseline A' 'C baseline A B'; do
  for mode in $order; do
    python3 scripts/design/measure.py --binary "$bin" --preview "$mode" --seconds 5 &
  done
  wait
done
```

- 两轮 294 份单元格一致，正式页面 392 份与准备基线一致。中英文覆盖七种标准窗口，专项测试增加 96×33、120×20 和 135×31。初始画面非图形文字最低 RGB 对比度约 5.57:1。浏览器验证 72 张原图可加载。格式、检查、Clippy、201 项工作区测试和 7 项专项测试通过。
- 独立 tmux 会话从空配置开始验证三案、首条启用、改名、更新、节点切换、工具与端口编辑，缩小至 80×24 和 60×20 测 SGR 点击、滚轮、弹窗与焦点。q、Ctrl+C、SIGINT、SIGTERM、SIGHUP 均恢复终端属性、备用屏和鼠标捕获。服务主进程未变。
- 评审按[验收表](acceptance.md)九项顺序记录主观分。A 为 14/15/14/10/14/10/9/4/4，B 为 14/14/13/10/14/10/9/4/5，C 为 14/14/14/10/13/9/9/4/5。舒适与适配扣分见三案取舍，交互与边界扣分来自模拟状态和工具入口限制。分数不代替选型。
- 尚未验证真实流量、断连恢复、长稳、压力负载、浅色及 256 色全矩阵。退出即可结束体验，代码可单独 revert 本轮提交。UI-5.10 保持未选型，第二次确认仍保留。
