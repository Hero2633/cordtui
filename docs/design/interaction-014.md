# v0.1.4 交互验收记录

[计划和对照图](interaction-plan.md) · [采集和测量步骤](acceptance.md)

## UX-1 基线

以 c9ed098 的离线页面和模拟配置为样本。中英文七尺寸共 392 屏，34 项固定校验通过。扩展样例按 80×24、120×36、160×45 各记录 77 个场景的字符格和命中区域。性能采用独立套接字、回环监听和临时偏好，结果见下文。

![改造前的单条配置编辑](interaction-plan/before.png)

| 操作 | 原行为 | 目标 |
| --- | --- | --- |
| 编辑本地配置，焦点留在名称 | 空地址与弹窗同色，80×24 时从第 7 列起占 68 格 | 空框保留边界与底色 |
| 输入名称 | 保存一直高亮 | 只有当前字段高亮 |
| 连按五次 Tab | 从私钥回到名称 | 先到取消、保存，再回名称 |
| 指针移入多行节点卡 | 仅首行添加下划线 | 整个目标有反馈，延迟有独立命中 |

清单以计划中的六页、工具菜单下 18 个子页和 33 种弹窗为准。可用基线提交的客户端复查行为。保留原配置，测试数据不得来自真实订阅。

## UX-2 悬停

移动指针经过节点主体、延迟和弹层。命中以本帧倒序为准，颜色只改命中区域。相同区域内移动不请求重绘。禁用升级仍可点击了解原因，但无悬停强调。覆盖多行缓冲区、嵌套按钮、滚动容器、遮罩和原有点击路径。保留 YAML 光标下划线。

## UX-3 表单焦点

端口弹窗验证正反向遍历、左右切换、按钮聚焦时禁止文字输入、取消无写入。点击输入框恢复编辑。确认弹窗沿用取消优先，重复提交和关闭后晚到回执由原表单保护逻辑处理。边界使用固定一列的 ASCII 竖线，避免部分终端将制表符号绘制为双宽。

## UX-4 配置编辑

从配置页按 e，直接异步读取全局设置，未加载、读取失败和关闭分别提示。校验覆盖空名称、错误地址、0、1、43200、43201 分钟，错误定位且保留草稿。核对全局秒数、分钟换算、单独间隔和显式禁用。80×24 到 160×45 的样例使用 21 行，60×20 减少留白。长错误按 PgUp/PgDn 分页。已有私钥清除经确认才提交。

## UX-5 弹窗清单

| 弹窗状态 | 操作和适用范围 |
| --- | --- |
| EditPort、EditUpdateInterval、MitmExportCa、MitmEditHostname、MitmRunScript、ExportProfile、TailnetEditField、GeoUrlEdit、LogExport、EditConfigOverride | 单字段输入、取消、确认。保留单位、掩码与原校验 |
| ImportProfile、DnsQuery、EditProfile | 上下或 Tab 切字段，Shift+Tab 反向。点击输入框，Enter 快速提交 |
| BackupExport、BackupRestore | 路径、校验、范围、策略及取消与提交。修改路径后重新检查，恢复前二次确认 |
| EditOverridesYaml、Confirm | 点击定位，Enter 换行，Ctrl+S 保存。放弃修改、覆盖前默认取消，Esc 回草稿 |
| NodeSync、CommandPalette、ProxyGroupPicker、TrafficRankDetail | 保留步骤、过滤、分类、列表选择、别名与上游选择、返回操作。命令分类沿用 Tab |
| Help、ProfilePreview、TailnetPeerDetail、TailnetLoginUrl、TrafficItemDetail、RuleSetPreview、LogDetail、ValidationWarnings、MemoryDetail、ProfileDetail、ServiceStatusDetail、LoadingProfile | 详情、告警及等待状态沿用原有关闭、滚动和专用操作，无表单提交循环 |

用工作区的表单回执、配置覆写、节点同步与集成用例复核。断连或超时应先核对结果。关闭窗口不会撤回已发请求。

## UX-6 六页和工具子页

对照 c9ed098，表单迁移后 392 屏页面样例逐格相同。将候选包版本设为 0.1.4 后仅关于页版本相关内容变化。34 项固定校验未改动。点击审计覆盖六页及 18 个工具子页，保留仪表盘探测、配置选行和激活、请求三页签、流量下钻与工具返回路径。新增中英文三尺寸延迟悬停测试，核对目标外的字符、样式、当前焦点及单击测速动作。开发分支构建候选包和运行原生验证，只有标签可发布。
