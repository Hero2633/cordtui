# Phase 5 · 现代终端设计与交接

稳定基线为 `8d956c5`。集成分支为 `feat/modern-tui`。仓库自带 [cordtui-design](../../.agents/skills/cordtui-design/SKILL.md)，支持自动发现的客户端可用 `$cordtui-design`，其他客户端直接阅读该文件。无需安装外部 Skill、付费服务或桌面应用。

## 从这里开始

1. 运行 `git status -sb`、`git worktree list`、`git log -1 --oneline`。核对集成分支已包含交接文件，保留旧功能分支和其他工作树。需要新分支时从最新集成分支创建 `feat/ui-visual-prototypes`，已有分支先核对进度，禁止重置覆盖。
2. 读[审计和功能清单](baseline.md)、[设计规范](system.md)、[验收方法](acceptance.md)。在仓库根运行 `scripts/design/capture.sh target/design/before`，用新目录保存本轮证据。
3. 按[路线图](../roadmap.md)的阶段和依赖推进。当前从 UI-5.07～09 开始。先复用 `crates/tui/examples/design_baseline.rs` 的脱敏数据和导出方法，在 examples 下建立原型。运行入口约定为 `cargo run --locked -p cordtui-tui --example design_preview`，该例程由原型任务实现。
4. 原型与演示不接入真实订阅、不加载用户偏好、不向守护进程发送修改请求。允许使用已授权的 Linux VM 在临时目录独立运行样例。不要替换已有服务、停止现有客户端或写入系统目录。保留终端退出恢复机制。
5. 后续按阶段小步提交。每次附受影响页面、语言与尺寸、操作路径、验证结果、风险和回退方法。用 `git revert` 回退独立功能提交，保留用户改动。完成后按贡献指南检查并同步进度。

## 两次设计决策

| 节点 | 提交给用户的证据 | 通过后 |
| --- | --- | --- |
| A · UI-5.10 | 三套方向 × 仪表盘、代理、常规的九张 120×36 彩色图，80×24 对照，可运行样例及切换方法，说明各自取舍和推荐方案 | 根据用户选定的布局、主题和密度实现公共系统。未选型前保持正式页面不变 |
| B · UI-5.17、18 | 仪表盘与代理在真实终端的前后对照、切换和测速演示、CPU/RSS/输出量差异及兼容性 | 确认体验后推广到其余页面，完成稳定性验收再集成 |

选型记录写在本节下方，注明依据、决定、保留意见及关联提交。用户后续明确改变阶段顺序时同步更新。当前 A、B 均待确认，没有指定默认新主题。

## 可复制的启动任务

> 使用 $cordtui-design，先读 AGENTS.md、docs/design/README.md 和 docs/roadmap.md。核对分支后落实 UI-5.07～09，基于同一批脱敏数据实现 Obsidian、Aurora、Ember 三套可切换的 Ratatui 原型，覆盖仪表盘、代理和常规。按设计规范验证中英文、不同窗口、键鼠和资源占用，交付可运行原型、彩色对照图、测试结果及设计取舍。停在 UI-5.10 等我选型，保留正式页面、稳定服务和其他分支。
