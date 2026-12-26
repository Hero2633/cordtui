# Phase 5 · 现代终端设计与交接

稳定基线为 `8d956c5`。集成分支为 `feat/modern-tui`。仓库自带 [cordtui-design](../../.agents/skills/cordtui-design/SKILL.md)，支持自动发现的客户端可用 `$cordtui-design`，其他客户端直接阅读该文件。无需安装外部 Skill、付费服务或桌面应用。

[配置恢复与编辑冲突操作](../persistence.md)记录了 v0.1.1 的实机键鼠路径和基准对比。

## 从这里开始

1. 运行 `git status -sb`、`git worktree list`、`git log -1 --oneline`。核对集成分支已包含交接文件，保留旧功能分支和其他工作树。后续开发从已发布基线创建独立分支，禁止重置覆盖。
2. 读[审计和功能清单](baseline.md)、[设计规范](system.md)、[验收方法](acceptance.md)。在仓库根运行 `scripts/design/capture.sh target/design/before`，用新目录保存本轮证据。
3. 先查[正式客户端截图和验证记录](obsidian.md)与[出口和近期连接修复](activity.md)。[第二轮对照](round2.md)及[首轮记录](preview.md)供回顾设计历程。使用 `cargo run --locked -p cordtui-tui --example design_preview -- baseline` 离线查看当前正式渲染器。
4. 原型与演示不接入真实订阅、不加载用户偏好、不向守护进程发送修改请求。允许使用已授权的 Linux VM 在临时目录独立运行样例。不要替换已有服务、停止现有客户端或写入系统目录。保留终端退出恢复机制。
5. 后续按阶段小步提交。每次附受影响页面、语言与尺寸、操作路径、验证结果、风险和回退方法。用 `git revert` 回退独立功能提交，保留用户改动。完成后按贡献指南检查并同步进度。

## 两次设计决策

| 节点 | 提交给用户的证据 | 通过后 |
| --- | --- | --- |
| A · UI-5.10 | 三套方向 × 仪表盘、代理、常规的九张 120×36 彩色图，80×24 对照，可运行样例及切换方法，说明各自取舍和推荐方案 | 根据用户选定的布局、主题和密度实现公共系统。未选型前保持正式页面不变 |
| B · UI-5.17、18 | 仪表盘与代理在真实终端的前后对照、切换和测速演示、CPU/RSS/输出量差异及兼容性 | 确认体验后推广到其余页面，完成稳定性验收再集成 |

用户确认按当前原型直接重构全部页面并要求验收后发布。选用第二轮 Obsidian 导航与信息层次，吸收 Aurora 延迟条，保留多列节点和出口旗帜。原 A、B 两个确认点由此次明确指示合并。其他原型的独立布局保留在 examples 中。

[全局命令搜索](search.md)记录 UI-5.16 的双语键鼠验收、终端图和同负载比较。

## 可复制的接手任务

> 使用 $cordtui-design，检查分支与工作树，阅读 AGENTS.md、docs/design/obsidian.md 和 docs/roadmap.md。优先复核未勾选的稳定性与终端兼容性工作。保留已安装服务和其他工作树。
