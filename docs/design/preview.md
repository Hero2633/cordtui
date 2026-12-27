# 首轮原型对照 · UI-5.07～09

提交 `ad13c21` 的离线原型比较仪表盘、代理和常规设置。完整导航见[第二轮](round2.md)，正式布局见[首版验收](obsidian.md)。

[在浏览器打开本地对照页](preview/index.html)可在 24 张原图之间切换。代码托管页面可直接点下表。截图来自本地 Linux VTE 0.84 运行 musl release 的终端窗口，使用 DejaVu Sans Mono 13 和系统中文回退。每格两张图依次为 120×36、80×24。

| 方向 | 仪表盘 | 代理节点 | 常规设置 |
| --- | --- | --- | --- |
| A · Obsidian | [120x36](preview/120x36/Obsidian-Dashboard.png) / [80x24](preview/80x24/Obsidian-Dashboard.png) | [120x36](preview/120x36/Obsidian-Proxies.png) / [80x24](preview/80x24/Obsidian-Proxies.png) | [120x36](preview/120x36/Obsidian-General.png) / [80x24](preview/80x24/Obsidian-General.png) |
| B · Aurora | [120x36](preview/120x36/Aurora-Dashboard.png) / [80x24](preview/80x24/Aurora-Dashboard.png) | [120x36](preview/120x36/Aurora-Proxies.png) / [80x24](preview/80x24/Aurora-Proxies.png) | [120x36](preview/120x36/Aurora-General.png) / [80x24](preview/80x24/Aurora-General.png) |
| C · Ember | [120x36](preview/120x36/Ember-Dashboard.png) / [80x24](preview/80x24/Ember-Dashboard.png) | [120x36](preview/120x36/Ember-Proxies.png) / [80x24](preview/80x24/Ember-Proxies.png) | [120x36](preview/120x36/Ember-General.png) / [80x24](preview/80x24/Ember-General.png) |
| 正式渲染器 | [120x36](preview/120x36/Baseline-Dashboard.png) / [80x24](preview/80x24/Baseline-Dashboard.png) | [120x36](preview/120x36/Baseline-Proxies.png) / [80x24](preview/80x24/Baseline-Proxies.png) | [120x36](preview/120x36/Baseline-General.png) / [80x24](preview/80x24/Baseline-General.png) |

## 设计取舍与复核

| 方案 | 信息组织 | 代价 |
| --- | --- | --- |
| A · Obsidian | 石墨底、淡紫蓝焦点。宽屏侧栏，出口与控制分列，设置按分类浏览。80 列折起导航，保留双栏主次关系 | 窄屏节点单列，查看最后几个节点需要滚动。跨类比较设置要切组 |
| B · Aurora | 深蓝底，蓝青双曲线。延迟共用 0～200 ms 标尺，宽屏可看到与当前节点的差值。设置列表与解释并排 | 80 列收起节点比较栏，字段行更密。切入代理页的输出量是三案中最高的 |
| C · Ember | 暖碳黑、琥珀强调和字符落日。地域分组、宽松卡片、纵向折叠设置 | 每次只看一个区域，跨区域查找多一步。大窗口的卡片间留白偏多 |

## 虚拟机实测

Linux x86_64，musl release，同一二进制，独立 PTY，120×36 中文，TrueColor。以同一个静态输入流程比较，每次启动后按 1 → 2 → 6，每页等待 0.5 秒，再采 6 秒。运行顺序为基线/A/B/C、B/C/基线/A、C/基线/A/B。各轮取三个页面中最大的 RSS 采样值，表内列中位数和范围。首屏和两次切页的输出字节三轮相同，包含初次进入终端的控制序列。仅统计 PTY 字节，不含 SSH 封包。

| 渲染器 | 单核空闲 CPU | RSS 峰值 MiB | 静置 B/s | 启动 / 切代理 / 切常规 B |
| --- | ---: | ---: | ---: | ---: |
| 正式离线基线 | 0.000% | 2.38（2.33～2.39） | 0 | 20310 / 9541 / 11601 |
| A | 0.000% | 2.15（2.11～2.15） | 0 | 13316 / 5890 / 4532 |
| B | 0.000% | 2.11（2.07～2.16） | 0 | 11695 / 8162 / 5340 |
| C | 0.000% | 2.15（2.10～2.16） | 0 | 9923 / 5134 / 5257 |

36 段静置采样均未增加 CPU tick，100 Hz 下每段一刻度约为单核 0.17%。事件流等待输入或信号，静置无周期绘制。离线基线额外持有一份 AppState，且正式页面功能更多。以上数据只能比较静态样例开销，不能据此推算真实客户端的资源降幅。[稳定版联网参考](baseline.md)另表列出。

响应时间从启动或输入开始，截止到 PTY 最后一次读取，单位为毫秒。连续 25 ms 无输出时结束采样。每种渲染器启动 5 次，循环按 2、6、1 共 60 次切页，候选额外按 50 次 m。按中位数 / P95 列出，启动样本很少。未计客户端显示、SSH 往返或单独的绘制函数耗时。

| 渲染器 | 首屏 ms | 切页 ms | 模式切换 ms |
| --- | ---: | ---: | ---: |
| 正式离线基线 | 6.845 / 7.503 | 1.812 / 2.491 | 未测 |
| A | 2.925 / 3.083 | 1.182 / 1.607 | 0.788 / 1.281 |
| B | 3.008 / 3.306 | 1.362 / 1.894 | 0.772 / 1.153 |
| C | 2.526 / 2.632 | 1.210 / 1.717 | 0.760 / 1.188 |

## 适用范围

以上数据取自同一份内存样例。测试覆盖双语、七种标准窗口、窄屏点击、滚轮和终端恢复，未连接守护进程或执行真实测速。操作步骤见[第二轮原型](round2.md)，采样方法见[验收说明](acceptance.md)。
