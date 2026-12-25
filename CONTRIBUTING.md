# 贡献指南（Contributing）

感谢参与 `cordtui` 的开发与维护。提交变更前请先阅读 [AGENTS.md](AGENTS.md) 中的架构边界与脱敏规范。

## 开发流程

1. 从 `main` 切出特性或修复分支：
   - `feat/<short-name>`
   - `fix/<short-name>`
   - `docs/<short-name>`
   - `refactor/<short-name>`
2. 按模块边界完成实现并补充单元测试（参见 [docs/implementation.md](docs/implementation.md) 第 6 节）。
3. 提交前执行本地检查（与 `.github/workflows/ci.yml` 保持一致）：
   ```bash
   cargo fmt --all -- --check
   cargo check --workspace --all-targets
   cargo clippy --workspace --all-targets -- -D warnings
   cargo test --workspace
   ```
4. 确认变更中不含任何本机绝对路径、用户名、邮箱、真实订阅 URL 或密钥。

## Commit 规范

遵循 Conventional Commits：

```text
<type>(<scope>): <concise summary>
```

- `type`：`feat`、`fix`、`docs`、`refactor`、`perf`、`test`、`chore`、`ci`、`build`
- `scope`：`domain`、`concord-ipc`、`cordd`、`backend-rest`、`backend-daemon`、`profile-store`、`tui`、`app`、`packaging`、`docs`
- 示例：`feat(tui): add mouse hit-testing for proxy group list`
- **作者签名（DCO `Signed-off-by`）**：所有提交须使用 `git commit -s` 附加作者个人签名 `Signed-off-by: <Name> <<email>>`。
- **AI 协作署名**：若本次提交由 AI Agent 协助完成，须在提交正文后空一行的 trailer 区块中附加 `Co-authored-by: <Agent 账号名> <<GitHub 绑定邮箱>>`（优先填写该 Agent 官方 GitHub 账号/Bot 的 `<id>+<login>@users.noreply.github.com` 邮箱以便 GitHub 正常显示对应 AI 头像；多 Agent 协同时按行逐一列出，具体规则见 [AGENTS.md](AGENTS.md)）。

## 协议声明

向本仓库提交的代码贡献将统一以 `GPL-3.0-or-later` 协议发布。
