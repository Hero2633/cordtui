# AGENTS.md

本文件为 `cordtui` 仓库的工程规范与 AI Agent 交接入口。新 Agent 接手时先读本文件，再按任务范围按需查阅对应文档。

## 1. 项目定位与当前进度

- **项目名称**：`cordtui`（独立开源项目，`GPL-3.0-or-later`，与 Concord 及 FlClash 官方无隶属关系）。
- **目标场景**：无头 Linux Server 终端代理客户端（Rust + `ratatui` + `crossterm` + `tokio`），驱动上游 Concord 内核，提供键盘快捷键 + 鼠标点击/滚轮 + 命令面板体验。
- **双路线演进策略**：
  - **路线 1（独立模式）**：`systemd` 托管 `concord run` + `cordtui` 直连本机 REST/WebSocket（无需中间层，轻量部署，默认向后兼容）。
  - **路线 2（守护进程模式）**：`systemd` 托管 `cordd` + Concord 原生 IPC / JSON-RPC 2.0（解锁实时 DNS 流、24h 持久化流量账本、精确内核运行时长、原生探针、MITM、Tailnet、增量连接流与纯 Unix Socket 隔离）。
- **当前阶段**：**Phase 3（路线 2 `T12`~`T14`：`concord-ipc` + `cordd` + `backend-daemon` + TUI 能力解锁与打包部署）已全部完成，并通过全 8-crate Workspace 门禁、代码审查修复及远端 Linux 真机全链路实测**（Phase 1 `T1`~`T7`、Phase 2 `T8`~`T11`、Phase 2.5 `UI-1`~`UI-4`、Phase 2.6 `FL-1`~`FL-4` 及 CLI `upgrade`/`uninstall`、`sysproxy` 均已完成验收）。后续维护请核对 [docs/roadmap.md](docs/roadmap.md)、[docs/concord-protocol.md](docs/concord-protocol.md) 与 [docs/route1-gaps.md](docs/route1-gaps.md)。

## 2. 新 Agent 按需阅读路径

| 任务类型 | 必读文档 |
| :--- | :--- |
| 首次接手 / 确认任务队列 | [docs/roadmap.md](docs/roadmap.md) |
| 查看路线 1 能力差距与路线 2 补齐项 | [docs/route1-gaps.md](docs/route1-gaps.md) |
| 调整模块边界 / 依赖 / 路线 2 演进 | [docs/architecture.md](docs/architecture.md) |
| 编写具体 Crate / 状态机 / 测试 | [docs/implementation.md](docs/implementation.md) |
| 对接 Concord REST/WS 或原生 IPC | [docs/concord-protocol.md](docs/concord-protocol.md) |
| 实现 TUI 页面 / 快捷键 / 鼠标交互 | [docs/keybindings.md](docs/keybindings.md) |
| 安装部署 / CLI 子命令 / FAQ | [docs/user-guide.md](docs/user-guide.md) |

## 3. Workspace 目录与依赖禁区矩阵

```text
crates/
├── domain/          # 领域模型 + CoreBackend/ProfileStore Trait + BackendCapabilities + daemon_proto + BackendError
├── concord-ipc/     # 路线 2：concord-ipc/1 双向 HMAC 握手、JSON-RPC 2.0、$/credit 背压流与子进程托管
├── cordd/           # 路线 2：常驻守护进程（二进制名：cordd），托管 concord、24h TrafficLedger 与 ctl.sock 服务
├── backend-rest/    # 路线 1：HTTP/WS 对接 concord external-controller
├── backend-daemon/  # 路线 2：Unix Socket 客户端对接 cordd ctl.sock（CoreBackend + DaemonProfileStore）
├── profile-store/   # 多订阅存储、覆写合并、宿主模式控制器剥离、concord -t 校验、原子落盘
├── tui/             # ratatui 渲染、TEA 状态机、HitMap 鼠标命中、快捷键与命令面板
└── app/             # CLI 参数解析与双后端依赖装配入口（二进制名：cordtui）
```

**强制依赖边界（违规禁止合入）**：

| Crate | 允许依赖的内部 Crate | 严禁依赖 |
| :--- | :--- | :--- |
| `domain` | 无 | 任何网络库（`reqwest`/`tungstenite`）、`ratatui`、`crossterm`、文件系统 I/O |
| `concord-ipc` | 无 | 任何其他内部 Crate、Concord Rust crate、`ratatui`、`reqwest` |
| `cordd` | `domain`、`concord-ipc`、`profile-store` | `tui`、`backend-rest`、`backend-daemon`、Concord Rust crate |
| `backend-rest` | `domain` | `tui`、`profile-store`、`concord-ipc`、`cordd`、`backend-daemon`、Concord Rust crate |
| `backend-daemon` | `domain` | `tui`、`profile-store`、`backend-rest`、`concord-ipc`、`cordd`、Concord Rust crate |
| `profile-store` | `domain` | `tui`、`backend-rest`、`backend-daemon`、`concord-ipc`、`cordd` |
| `tui` | `domain` | `backend-rest`、`backend-daemon`、`concord-ipc`、`cordd`、`reqwest`、`tokio-tungstenite`、原始外部 JSON 结构体 |
| `app` | `domain`、`backend-rest`、`backend-daemon`、`profile-store`、`tui` | `concord-ipc`、`cordd`、业务逻辑堆砌（仅做 CLI 解析、配置加载与依赖注入） |

## 4. 最高优先级工程红线

### 4.1 上游 Concord 零侵入
- 禁止修改上游 `concord` 源码，禁止将 `cordtui` 加入 `concord` 的 Cargo Workspace 或直接依赖 `concord-engine`（规避其 `vendor/` `[patch.crates-io]` 与构建链耦合）。
- 仅通过进程边界（REST/WS 或独立子进程 Unix Socket IPC）交互；所有协议约定集中在 [docs/concord-protocol.md](docs/concord-protocol.md)。

### 4.2 TUI 性能与交互红线
- **事件驱动重绘**：禁止固定高帧率空转循环；仅在键盘/鼠标输入或后台状态变更（合并节流 50~100ms）时重绘，空闲 CPU < 1%。
- **主线程零阻塞**：所有 HTTP 请求、批量测速（Semaphore 限流，默认 16）、订阅下载与 `concord -t` 子进程调用必须在后台 `tokio` 任务执行，通过有界 `mpsc` 通道回流结果。
- **按需订阅与有界缓存**：连接流、`dns.watch`、日志流与 `mesh.watch` 仅在对应页面或子页激活时按需订阅，切离页面立即取消（路线 2 经 `$/cancel` 退订内核流）；日志缓冲使用固定容量 `VecDeque`（默认 2000 条）。
- **键盘与鼠标一等公民**：所有可交互组件渲染时必须注册 `HitMap`（`Rect -> MouseTarget`），弹窗层反向优先命中并拦截底层点击；所有交互统一派发至 `Action` 枚举。
- **终端退出安全**：必须安装 `panic::set_hook` 与信号处理，任何异常退出前必须恢复终端 RawMode / AlternateScreen / MouseCapture。

### 4.3 开源合规与信息脱敏红线
- **严禁泄露隐私与本机信息**：代码、注释、文档、测试夹具、提交信息中绝不允许出现本机绝对路径、用户名、主机名、个人邮箱、真实订阅 URL、节点凭据或真实 `secret`。统一使用 `$HOME`、`$XDG_CONFIG_HOME`、仓库相对路径或 `example.com` / `<placeholder>`。
- **品牌与协议合规**：禁止使用 FlClash / Concord 官方图标或冒名标识；所有依赖及上游归属记录在 [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md)。

## 5. 代码与提交规范

- **语言约定**：代码标识符与英文 README 使用英文；中文文档、复杂意图注释使用简体中文。注释只写“为什么”，不复述代码字面含义。
- **错误处理**：库 crate（`domain`/`concord-ipc`/`backend-rest`/`backend-daemon`/`profile-store`/`tui`）使用 `thiserror` 明确错误类型；二进制入口（`app`/`cordd`）使用 `anyhow`；生产代码禁止未说明原因的 `unwrap()` / `expect()`。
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
