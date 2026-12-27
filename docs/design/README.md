# 终端设计与验收

[文档索引](../README.md) · [路线图](../roadmap.md) · [实现索引](../implementation.md) · [按键表](../keybindings.md)

当前客户端使用 Obsidian 布局。八套色板共用一套导航、组件和操作模型。正式版的中英文截图见[中文首页](../../README.md)和[英文首页](../../README.en.md)。

本轮开发见 [v0.1.4 全局交互与表单计划](interaction-plan.md)和[任务进度](../roadmap.md#interaction)。计划附带已确认的离线原型，正式渲染与终端验证见[验收记录](interaction-014.md)。

## 开发流程

1. 从 `main` 建立独立分支，核对[界面规范](system.md)和[功能回归清单](baseline.md)。仓库提供 [cordtui-design](../../.agents/skills/cordtui-design/SKILL.md)，也可直接使用这些文档。
2. 在修改前后用相同的离线数据采集页面，检查[双语七尺寸、色彩、键鼠与性能](acceptance.md)。真实会话不得用作公开截图来源。
3. 修改影响配置或代理行为时，在隔离服务上确认实际生效与失败恢复。按[贡献指南](../../CONTRIBUTING.md)运行检查，更新对应记录与任务进度。

在交互终端运行以下命令，以样例数据查看正式渲染器。预览不下载订阅、不修改用户偏好、不连接守护进程。

```sh
cargo run --locked -p cordtui-tui --example design_preview -- baseline
```

## 验证记录

| 范围 | 记录 |
| --- | --- |
| 升级、服务重启、六页与工具子页 | [实机验证与版本兼容性](vm-checks.md) · [持久化矩阵](../persistence.md) |
| 关于页与升级确认 | [双语、授权和性能对照](updates.md) |
| 编辑和错误反馈 | [YAML、提交回执、危险操作、重连和对比度](interaction.md) |
| 配置和转发 | [节点同步、来源缺失与回滚](node-sync.md) · [出口与近期连接](activity.md) |
| 页面导航和偏好 | [命令搜索](search.md) · [自适应密度](density.md) |
| 性能 | [输入延迟、资源开销、刷新策略和六项短时负载](performance.md) |

各记录说明测试版本、样本、窗口和适用范围。短时负载测试与离线渲染结果不能替代长时间稳定性验证。

## 设计沿革

[早期基线](baseline.md)记录改造前的布局问题。[首轮原型](preview.md)比较三种视觉方案，[第二轮原型](round2.md)验证六页导航和操作路径。[v0.1.0 首版验收](obsidian.md)记录正式客户端采用的布局与验证范围。原型保留在 `examples` 中，仅用于设计比较。
