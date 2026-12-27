# cordtui 工程规范

维护人员从[贡献指南](CONTRIBUTING.md)和[文档索引](docs/README.md)开始。自动化开发工具应先核对本文件、当前分支、工作树和[路线图](docs/roadmap.md)，保留其他任务的未提交变更。

## 1. 项目定位与当前进度

`cordtui` 是独立开发的 Linux 终端代理客户端，采用 GPL-3.0-or-later，与 Concord 及 FlClash 官方无隶属关系。systemd 托管 `cordd`，客户端经本地 Unix 套接字连接守护进程，守护进程通过原生 IPC 管理 Concord 子进程。

**当前阶段**为 Phase 5，v0.1.3 已[正式发布](https://github.com/Hero2633/cordtui/releases/tag/v0.1.3)。六页界面默认采用 Obsidian，保留旧主题与配置兼容性。Phase 4 的 [FC-1～FC-12](docs/flclash-parity-gaps.md) 和本地节点同步 [NS-1～NS-10](docs/roadmap.md#node-sync) 已交付。

- v0.1.4 [全局交互与表单计划](docs/design/interaction-plan.md)已建立，[UX-1～UX-7](docs/roadmap.md#interaction) 已完成至 UX-3。开发分支为 `feat/v0.1.4-interaction`。保留六个主页面和工具子页的布局，按已确认的原型调整表单留白与键鼠反馈。每项验收后同步进度，签名提交并核对开发分支对应提交的 CI。
- v0.1.3 [版本管理方案](docs/version-management.md)的[路线图 UP-1～UP-5](docs/roadmap.md#version-management)均已在 `feat/v0.1.3-upgrade` 完成。验收记录涵盖[关于页交互](docs/design/updates.md)、[双架构兼容性](docs/compatibility.md)和[升级与回退](docs/design/vm-checks.md#upgrade-013)。按[发布维护](CONTRIBUTING.md#发布维护)复核开发分支、主线同一提交的 CI 和正式产物，保留旧版及原配置。
- UI-5.23、UI-5.24、UI-5.25 和 UI-5.49 已完成[表单、重连和终端适配验收](docs/design/interaction.md)。v0.1.1 到 v0.1.2 的[原位升级](docs/design/vm-checks.md)已验证。
- UI-5.39 已完成[六项短时负载测试](docs/design/performance.md)。8～24 小时长稳未执行，该项保留未勾选状态。

## 2. 任务入口

| 工作内容 | 先读 |
| --- | --- |
| 任务状态、功能范围 | [路线图](docs/roadmap.md) · [功能矩阵](docs/flclash-parity-gaps.md) |
| 模块依赖、状态机、异步任务与测试 | [架构](docs/architecture.md) · [实现索引](docs/implementation.md) |
| 内核 IPC、客户端协议 | [Concord 与控制面契约](docs/concord-protocol.md) |
| 配置存储、并发和节点同步 | [持久化](docs/persistence.md) · [节点同步](docs/node-sync.md) |
| Phase 5 界面、交互、性能与验收 | 使用 [`$cordtui-design`](.agents/skills/cordtui-design/SKILL.md)，无法自动发现时直接读取。参阅[设计索引](docs/design/README.md)与[按键表](docs/keybindings.md) |
| 安装、升级及命令行 | [用户指南](docs/user-guide.md) · [CLI 参考](docs/cli.md) |

## 3. 工作区依赖边界

| Crate | 允许依赖的内部 Crate | 严禁依赖 |
| :--- | :--- | :--- |
| `domain` | 无 | 任何网络库（`reqwest`/`tungstenite`）、`ratatui`、`crossterm`、文件系统 I/O |
| `concord-ipc` | 无 | 任何其他内部 Crate、Concord Rust crate、`ratatui`、`reqwest` |
| `cordd` | `domain`、`concord-ipc`、`profile-store` | `tui`、`backend-daemon`、Concord Rust crate |
| `backend-daemon` | `domain` | `tui`、`profile-store`、`concord-ipc`、`cordd`、Concord Rust crate |
| `profile-store` | `domain` | `tui`、`backend-daemon`、`concord-ipc`、`cordd` |
| `tui` | `domain` | `backend-daemon`、`concord-ipc`、`cordd`、`reqwest`、`tokio-tungstenite`、原始外部 JSON 结构体 |
| `app` | `domain`、`backend-daemon`、`tui` | `concord-ipc`、`cordd`、`profile-store` |

## 4. 工程约束

### 4.1 上游 Concord

- 禁止修改上游 `concord` 源码，禁止将 `cordtui` 加入 `concord` 的 Cargo Workspace 或直接依赖 `concord-engine`（规避其 `vendor/` `[patch.crates-io]` 与构建链耦合）。
- 仅通过进程边界（独立子进程 Unix Socket IPC）交互；所有协议约定集中在 [docs/concord-protocol.md](docs/concord-protocol.md)。

### 4.2 TUI 性能与交互

- **事件驱动重绘**。禁止固定高帧率空转。输入即时响应，后台状态变化按类别合并，普通事件合并间隔为 50～100 ms。客户端空闲 CPU 必须低于单核 1%。
- **主线程零阻塞**：所有守护进程 RPC、批量测速（Semaphore 限流，默认 16）、订阅下载与 `concord -t` 子进程调用必须在后台 `tokio` 任务执行，通过有界 `mpsc` 通道回流结果。
- **按需订阅与有界缓存**：连接流、`dns.watch`、日志流与 `mesh.watch` 仅在对应页面或子页激活时按需订阅，切离页面立即取消（经 `$/cancel` 退订内核流）；日志缓冲使用固定容量 `VecDeque`（默认 2000 条）。
- **键盘与鼠标操作**：所有可交互组件渲染时必须注册 `HitMap`（`Rect -> MouseTarget`），弹窗层反向优先命中并拦截底层点击；所有交互统一派发至 `Action` 枚举。
- **终端退出安全**：必须安装 `panic::set_hook` 与信号处理，任何异常退出前必须恢复终端 RawMode / AlternateScreen / MouseCapture。
- **Phase 5 设计与性能**：默认舒适、分层配色、窄屏可达。UI 改动保留键鼠与双语，提供脱敏前后图、操作路径和同负载 CPU、RSS、终端输出比较。参照[验收标准](docs/design/acceptance.md)区分硬约束、性能目标和待验证项。

### 4.3 开源合规与脱敏

- **严禁泄露隐私与本机信息**：代码、注释、文档、测试夹具、提交信息中绝不允许出现本机绝对路径、用户名、主机名、个人邮箱、真实订阅 URL、节点凭据或真实 `secret`。统一使用 `$HOME`、`$XDG_CONFIG_HOME`、仓库相对路径或 `example.com` / `<placeholder>`。
- **品牌与协议合规**：禁止使用 FlClash / Concord 官方图标或冒名标识；所有依赖及上游归属记录在 [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md)。

## 5. 代码与提交规范

- **语言约定**：代码标识符与英文 README 使用英文；中文文档、复杂意图注释使用简体中文。注释只写“为什么”，不复述代码字面含义。
- **错误处理**：库 crate（`domain`/`concord-ipc`/`backend-daemon`/`profile-store`/`tui`）使用 `thiserror` 明确错误类型；二进制入口（`app`/`cordd`）使用 `anyhow`；生产代码禁止未说明原因的 `unwrap()` / `expect()`。
- **分支与提交**：`main` 保持始终可编译通过；分支按 `feat/<name>`、`fix/<name>`、`docs/<name>` 命名；提交信息遵循 Conventional Commits（`<type>(<scope>): <summary>`）。
- **任务进度勾选同步**：每完成一个 Roadmap 任务（如 `T1`、`T2`…）并通过验收后，必须在同一任务的收尾提交中立即将 [docs/roadmap.md](docs/roadmap.md) 对应条目勾选为 `- [x]`，并同步更新本文件第 1 节的「当前阶段」进度（以及必要时的 [README.md](README.md) 状态说明），确保文档与实际进度严格一致。

<a id="attribution"></a>

### 提交署名

每个提交使用 `git commit -s` 追加作者的 DCO 签署。AI Agent 参与编写、重构或审查时，在同一个尾注区添加 `Co-authored-by`。多个 Agent 分别列出。纯人工提交只保留作者签署。

```text
<type>(<scope>): <summary>

Signed-off-by: <Author Name> <<Author Email>>
Co-authored-by: <Agent Login> <<Verified GitHub Email>>
```

使用 AI 工具官方 GitHub 账号或 Bot 的真实绑定邮箱。通过官方文档或 `https://api.github.com/users/<login>` 核实账号与 ID，优先使用 `<id>+<login>@users.noreply.github.com`。禁止猜测账号、ID 或邮箱。

### 提交前验证

按[贡献指南](CONTRIBUTING.md#checks)执行与 CI 一致的完整检查，包括以下必需项。

1. `cargo fmt --all -- --check`
2. `cargo clippy --workspace --all-targets -- -D warnings`
3. `cargo test --workspace`
4. 审核暂存差异与待推送提交中的敏感信息，包括截图、配置、日志和测试夹具。

缺少 Rust 工具链时明确说明未运行的命令和原因，不得标为通过。
