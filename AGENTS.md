# AGENTS.md

本文件为 `cordtui` 仓库的工程规范与 AI Agent 交接入口。新 Agent 接手时先读本文件，再按任务范围按需查阅对应文档。

## 1. 项目定位与当前进度

- **项目名称**：`cordtui`（独立开源项目，`GPL-3.0-or-later`，与 Concord 及 FlClash 官方无隶属关系）。
- **目标场景**：无头 Linux Server 终端代理客户端（Rust + `ratatui` + `crossterm` + `tokio`），驱动上游 Concord 内核，提供键盘快捷键 + 鼠标点击/滚轮 + 命令面板体验。
- **单一架构**：`systemd` 托管 `cordd` 守护进程，经 Concord 原生 IPC / JSON-RPC 2.0 驱动受托管 `concord` 子进程，并通过 `/run/cordtui/ctl.sock` Unix Socket 向 `cordtui` 终端客户端提供控制面（零配置开箱即用、内置订阅定时更新、24h 持久化流量账本、实时 DNS 流、精确内核运行时长、引擎热启停、原生探针、MITM 与 Tailnet）。
- **当前阶段**：Phase 5 已按用户确认的原型重构六页，默认 Obsidian，兼容旧主题和配置。首版 `v0.1.0` 的[终端实拍、VM 验证与边界](docs/design/obsidian.md)已记录。仪表盘与请求页共享连接流，出口和近期记录需配套升级客户端与守护进程，见[验证记录](docs/design/activity.md)。v0.1.1 的持久化、控制面同步和虚拟机重启恢复已验证，见[配置矩阵](docs/persistence.md)。[全局命令搜索和会话内最近操作](docs/design/search.md)已通过 UI-5.16 双语七尺寸和 VM 验证。[三档自适应密度](docs/design/density.md)已通过 UI-5.12 键鼠与重启验证。[节点同步](docs/node-sync.md)的 NS-1～NS-10 已完成，见[双语键鼠、千节点、回滚与整机重启实测](docs/design/node-sync.md)和[使用指南](docs/user-guide.md)。[终端性能实测](docs/design/performance.md)包含 UI-5.32 响应基线、UI-5.33 事件合并、UI-5.34 弹窗色板、UI-5.35 千节点列表及 UI-5.38 三档刷新。v0.1.2 包含以下交互修复。UI-5.23 已通过双端编辑、重复提交、超时和危险操作验收。UI-5.24 已验证空态、外部集合、断连和按页恢复。UI-5.25 和 UI-5.49 已验证双语七尺寸、八套主题、终端颜色降级和键鼠操作，见[交互实测](docs/design/interaction.md)。UI-5.39 六项隔离短压已实测，取消本轮长稳，整项保持未勾选。另见[隔离 VM 选项与版本回退记录](docs/design/vm-checks.md)。后续任务按[路线图](docs/roadmap.md)未勾选项推进。
- **稳定基线**：Phase 4 的 FC-1 至 FC-12 已实现。常规设置位于「工具 → 设置 → 常规」，配置扩展使用单条配置的 YAML 编辑器。已交付范围以[路线图](docs/roadmap.md)与[差距矩阵第九节](docs/flclash-parity-gaps.md)为准，操作说明见[用户指南](docs/user-guide.md)。

## 2. 新 Agent 按需阅读路径

| 任务类型 | 必读文档 |
| :--- | :--- |
| 首次接手 / 确认任务队列 | [docs/roadmap.md](docs/roadmap.md) |
| 本地配置节点同步（NS-1～NS-10） | [实施与验收交接](docs/node-sync.md)，进度以[路线图](docs/roadmap.md#node-sync)为准。 |
| 调整模块边界 / 依赖 / 守护进程架构 | [docs/architecture.md](docs/architecture.md) |
| 编写具体 Crate / 状态机 / 测试 | [docs/implementation.md](docs/implementation.md) |
| 对接 Concord 原生 IPC 与 `cordd` `ctl.sock` | [docs/concord-protocol.md](docs/concord-protocol.md) |
| Phase 5 视觉、交互、渲染性能与验收 | 使用 [$cordtui-design](.agents/skills/cordtui-design/SKILL.md)，无法自动发现时直接读取。打开[设计入口](docs/design/README.md)并按任务读取规范与验收方法。 |
| 实现 TUI 页面 / 快捷键 / 鼠标交互 | [docs/keybindings.md](docs/keybindings.md) |
| 安装部署 / CLI 子命令 / FAQ | [docs/user-guide.md](docs/user-guide.md) |
| 补齐 FlClash 对标功能 / 确认 UI 缺失项 | [docs/flclash-parity-gaps.md](docs/flclash-parity-gaps.md) |

## 3. Workspace 目录与依赖禁区矩阵

```text
crates/
├── domain/          # 领域模型 + CoreBackend/ProfileStore Trait + BackendCapabilities + daemon_proto + BackendError
├── concord-ipc/     # concord-ipc/1 双向 HMAC 握手、JSON-RPC 2.0、$/credit 背压流与子进程托管
├── cordd/           # 常驻守护进程（二进制名：cordd），托管 concord、24h TrafficLedger、内置订阅更新与 ctl.sock 服务
├── backend-daemon/  # Unix Socket 客户端对接 cordd ctl.sock（CoreBackend + DaemonProfileStore）
├── profile-store/   # 多订阅存储、覆写合并、外部控制器剥离、concord -t 校验、原子落盘
├── tui/             # ratatui 渲染、TEA 状态机、HitMap 鼠标命中、快捷键与命令面板
└── app/             # CLI 参数解析与后端依赖装配入口（二进制名：cordtui）
```

**强制依赖边界（违规禁止合入）**：

| Crate | 允许依赖的内部 Crate | 严禁依赖 |
| :--- | :--- | :--- |
| `domain` | 无 | 任何网络库（`reqwest`/`tungstenite`）、`ratatui`、`crossterm`、文件系统 I/O |
| `concord-ipc` | 无 | 任何其他内部 Crate、Concord Rust crate、`ratatui`、`reqwest` |
| `cordd` | `domain`、`concord-ipc`、`profile-store` | `tui`、`backend-daemon`、Concord Rust crate |
| `backend-daemon` | `domain` | `tui`、`profile-store`、`concord-ipc`、`cordd`、Concord Rust crate |
| `profile-store` | `domain` | `tui`、`backend-daemon`、`concord-ipc`、`cordd` |
| `tui` | `domain` | `backend-daemon`、`concord-ipc`、`cordd`、`reqwest`、`tokio-tungstenite`、原始外部 JSON 结构体 |
| `app` | `domain`、`backend-daemon`、`tui` | `concord-ipc`、`cordd`、`profile-store` |

## 4. 最高优先级工程红线

### 4.1 上游 Concord 零侵入
- 禁止修改上游 `concord` 源码，禁止将 `cordtui` 加入 `concord` 的 Cargo Workspace 或直接依赖 `concord-engine`（规避其 `vendor/` `[patch.crates-io]` 与构建链耦合）。
- 仅通过进程边界（独立子进程 Unix Socket IPC）交互；所有协议约定集中在 [docs/concord-protocol.md](docs/concord-protocol.md)。

### 4.2 TUI 性能与交互红线
- **事件驱动重绘**：禁止固定高帧率空转循环；仅在键盘/鼠标输入或后台状态变更（合并节流 50~100ms）时重绘，空闲 CPU < 1%。
- **主线程零阻塞**：所有守护进程 RPC、批量测速（Semaphore 限流，默认 16）、订阅下载与 `concord -t` 子进程调用必须在后台 `tokio` 任务执行，通过有界 `mpsc` 通道回流结果。
- **按需订阅与有界缓存**：连接流、`dns.watch`、日志流与 `mesh.watch` 仅在对应页面或子页激活时按需订阅，切离页面立即取消（经 `$/cancel` 退订内核流）；日志缓冲使用固定容量 `VecDeque`（默认 2000 条）。
- **键盘与鼠标一等公民**：所有可交互组件渲染时必须注册 `HitMap`（`Rect -> MouseTarget`），弹窗层反向优先命中并拦截底层点击；所有交互统一派发至 `Action` 枚举。
- **终端退出安全**：必须安装 `panic::set_hook` 与信号处理，任何异常退出前必须恢复终端 RawMode / AlternateScreen / MouseCapture。
- **Phase 5 设计与性能**：默认舒适、分层配色、窄屏可达。UI 改动保留键鼠与双语，提供脱敏前后图、操作路径和同负载 CPU、RSS、终端输出比较。参照[验收标准](docs/design/acceptance.md)区分硬约束、性能目标和待验证项。

### 4.3 开源合规与信息脱敏红线
- **严禁泄露隐私与本机信息**：代码、注释、文档、测试夹具、提交信息中绝不允许出现本机绝对路径、用户名、主机名、个人邮箱、真实订阅 URL、节点凭据或真实 `secret`。统一使用 `$HOME`、`$XDG_CONFIG_HOME`、仓库相对路径或 `example.com` / `<placeholder>`。
- **品牌与协议合规**：禁止使用 FlClash / Concord 官方图标或冒名标识；所有依赖及上游归属记录在 [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md)。

## 5. 代码与提交规范

- **语言约定**：代码标识符与英文 README 使用英文；中文文档、复杂意图注释使用简体中文。注释只写“为什么”，不复述代码字面含义。
- **错误处理**：库 crate（`domain`/`concord-ipc`/`backend-daemon`/`profile-store`/`tui`）使用 `thiserror` 明确错误类型；二进制入口（`app`/`cordd`）使用 `anyhow`；生产代码禁止未说明原因的 `unwrap()` / `expect()`。
- **分支与提交**：`main` 保持始终可编译通过；分支按 `feat/<name>`、`fix/<name>`、`docs/<name>` 命名；提交信息遵循 Conventional Commits（`<type>(<scope>): <summary>`）。
- **任务进度勾选同步**：每完成一个 Roadmap 任务（如 `T1`、`T2`…）并通过验收后，必须在同一任务的收尾提交中立即将 [docs/roadmap.md](docs/roadmap.md) 对应条目勾选为 `- [x]`，并同步更新本文件第 1 节的「当前阶段」进度（以及必要时的 [README.md](README.md) 状态说明），确保文档与实际进度严格一致。
- **作者提交签名（DCO `Signed-off-by`）**：所有提交必须附加作者个人 DCO 签名（统一使用 `git commit -s` 自动生成 `Signed-off-by: <Author Name> <<Author Email>>`）。
- **AI 协作署名（`Co-authored-by`）**：
  - 凡由 AI Agent 协助编写、重构或审查的提交，必须在 Commit Message 末尾空一行后的 trailer 区块中附加标准 GitHub `Co-authored-by` 尾注（与作者 `Signed-off-by` 同处于末尾 trailer 区块）；若有多个 Agent 协同参与，逐行分别标注：
    ```text
    <type>(<scope>): <summary>

    Signed-off-by: <Author Name> <<Author Email>>
    Co-authored-by: <Agent 账号名> <<GitHub 绑定邮箱>>
    ```
  - **GitHub 头像关联要求**：须填写对应 AI 工具官方 GitHub 账号/Bot 真实绑定的邮箱（优先使用 `<github_user_id>+<github_login>@users.noreply.github.com` 格式，以确保 GitHub 提交记录能正确解析并展示对应 AI 官方头像）。使用前应依据该工具官方文档或 `https://api.github.com/users/<login>` 核实真实账号与邮箱，**严禁凭记忆编造 ID 或邮箱**。
  - 纯人工独立完成的提交仅保留作者 `Signed-off-by`，不附加 AI 协作署名。
- **提交前必须通过的验证命令**：
  1. `cargo fmt --all -- --check`
  2. `cargo clippy --workspace --all-targets -- -D warnings`
  3. `cargo test --workspace`
  4. 敏感信息检查（确认无本机路径、真实 URL、密钥泄露）。
- 若当前运行环境缺少 Rust 工具链导致无法执行上述命令，必须在交付说明中显式注明“未运行及原因”，禁止声称已通过。
