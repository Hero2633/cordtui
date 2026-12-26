# 贡献指南（Contributing）

感谢参与 `cordtui` 的开发与维护。提交变更前请先阅读 [AGENTS.md](AGENTS.md) 中的架构边界与脱敏规范。

## 开发流程

1. 一般变更从 `main` 切分支。后续设计任务从最新 `main` 切出，按[阶段入口](docs/design/README.md)检查实测记录和待办。可用分支名包括
   - `feat/<short-name>`
   - `fix/<short-name>`
   - `docs/<short-name>`
   - `refactor/<short-name>`
2. 按模块边界完成实现并补充单元测试（参见 [docs/implementation.md](docs/implementation.md)）。
3. 提交前执行本地检查（与 `.github/workflows/ci.yml` 保持一致）：
   ```bash
   cargo fmt --all -- --check
   cargo check --workspace --all-targets
   cargo clippy --workspace --all-targets -- -D warnings
   cargo test --workspace
   cargo test --locked -p cordtui-tui --example design_preview
   scripts/design/capture.sh target/design/check
   (cd target/design/check && sha256sum --check ../../../scripts/design/obsidian.sha256)
   ```
4. 确认变更中不含任何本机绝对路径、用户名、邮箱、真实订阅 URL 或密钥。

## TUI 设计变更

先读[项目 Skill](.agents/skills/cordtui-design/SKILL.md)，按[功能矩阵](docs/design/baseline.md)复现相关任务，保存修改前的脱敏基线。对照[设计规范](docs/design/system.md)实施，按[评审表](docs/design/acceptance.md)交付前后图、按键和鼠标路径、资源成本及未验证项。选型和样板页两个决策点按[路线图](docs/roadmap.md)记录。验收后在同一提交更新任务状态和 AGENTS.md。

## Commit 规范

遵循 Conventional Commits：

```text
<type>(<scope>): <concise summary>
```

- `type`：`feat`、`fix`、`docs`、`refactor`、`perf`、`test`、`chore`、`ci`、`build`
- `scope`：`domain`、`concord-ipc`、`cordd`、`backend-daemon`、`profile-store`、`tui`、`app`、`packaging`、`docs`
- 示例：`feat(tui): add mouse hit-testing for proxy group list`
- **作者签名（DCO `Signed-off-by`）**：所有提交须使用 `git commit -s` 附加作者个人签名 `Signed-off-by: <Name> <<email>>`。
- **AI 协作署名**：若本次提交由 AI Agent 协助完成，须在提交正文后空一行的 trailer 区块中附加 `Co-authored-by: <Agent 账号名> <<GitHub 绑定邮箱>>`（优先填写该 Agent 官方 GitHub 账号/Bot 的 `<id>+<login>@users.noreply.github.com` 邮箱以便 GitHub 正常显示对应 AI 头像；多 Agent 协同时按行逐一列出，具体规则见 [AGENTS.md](AGENTS.md)）。

## 协议声明

向本仓库提交的代码贡献将统一以 `GPL-3.0-or-later` 协议发布。
