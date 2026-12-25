# 实现方案（Implementation）

## 1. 技术栈与核心依赖

- **Rust**：Stable，Workspace `edition = "2024"`、`rust-version = "1.85"`（不依赖 Concord 内部 `vendor/` 补丁）。
- **TUI 与终端**：`ratatui`、`crossterm`（开启 `event-stream`）。
- **异步运行时**：`tokio`、`tokio-util`（`CancellationToken`）、`futures-util`。
- **网络与序列化**：`reqwest`（`rustls-tls`、`json`，避免系统 OpenSSL 版本兼容问题）、`tokio-tungstenite`（`rustls-tls-native-roots`）、`serde`、`serde_json`、`serde_yaml_ng`。
- **CLI 与日志**：`clap`（derive）、`thiserror`、`anyhow`、`tracing`、`tracing-subscriber`（日志仅写入 `$XDG_STATE_HOME/cordtui/cordtui.log` 或指定文件，严禁写 stdout/stderr 破坏 TUI 画面）。

## 2. `crates/domain`：领域模型与端口契约

所有内部 crate 通过 `crates/domain` 共享类型定义，核心划分见 `crates/domain/src/`：
- `model.rs`：纯数据结构（含向前兼容的 `ProxyGroupType::Other(String)` 与 `ConfigReloadSource::{Path, Payload}`）。
- `error.rs`：结构化 `BackendError`（含 `status`/`code`/`timeout_ms` 元数据与 `is_retryable()` 判断）。
- `backend.rs`：`BackendCapabilities`、`StreamEvent<T>`（`Data`/`Reconnecting`/`ResyncRequired`/`Closed`）、`StreamSubscription<T>`（Drop 自动取消后台流）与 `CoreBackend` 异步 Trait。
- `profile.rs`：`ProfileStore` 异步 Trait（Port）、`ProfileEntry` 与 `ProfileValidationReport`，由 `crates/profile-store` 实现并经 `crates/app` 注入 `crates/tui`。

## 3. `crates/backend-rest`：Concord REST/WS 适配实现

接口映射严格遵循 [docs/concord-protocol.md](concord-protocol.md) 第一节，实现要点：
1. **统一客户端配置**：复用单个 `reqwest::Client`（配置连接池、默认请求超时 10s；延迟测试单独使用用户指定超时 + 1s 缓冲）。
2. **字段宽容反序列化**：所有 REST 响应 DTO 独立定义在 `backend-rest/src/dto.rs`（禁止导出到 `domain`），字段尽量使用 `#[serde(default)]`，未知分组类型映射为 `ProxyGroupType::Other(String)`。
3. **WebSocket 流管理器**：
   - 每个 `subscribe_*` 返回 `StreamSubscription<T>`（内部持有 `mpsc::Receiver<StreamEvent<T>>` 与 `CancellationToken`，Drop 即取消后台任务）；
   - 断线时采用指数退避重连（`500ms → 1s → 2s → 5s` 上限），并通过 `StreamEvent::Reconnecting` / `StreamEvent::Closed` 显式通知 UI，避免静默失联。

## 4. `crates/profile-store`：本地配置与多订阅管理

### 配置加载优先级
`crates/app` 统一按 **`CLI 参数 > 环境变量（CORDTUI_*） > app.toml > 默认值`** 合并配置。

### 双模式目录布局
1. **用户级部署（默认，XDG 规范，权限 `0700`）**：
   ```text
   $XDG_CONFIG_HOME/cordtui/          # 默认 $HOME/.config/cordtui/
   ├── app.toml                       # 客户端配置（0600，含 controller secret）
   ├── profiles.json                  # 多订阅元数据
   ├── overrides.yaml                 # 全局覆写补丁
   ├── sources/                       # 原始订阅文件（<profile_id>.yaml）
   └── runtime/
       └── active.yaml                # 合并覆写后供 concord 加载的最终配置
   ```
2. **系统级 `systemd` 部署（`packaging/systemd/concord.service`）**：
   - `config_dir` = `/etc/cordtui`（安装时初始化 `chown -R cordtui:cordtui` + `chmod 2770`，`concord.service` 对齐 `0770`；存放 `app.toml`、`profiles.json`、`overrides.yaml`、`active.yaml`）；
   - `state_dir` = `/var/lib/cordtui`（同上 `2770`，存放 Concord geodata、provider 缓存与 `sources/`）；
   - 加入 `cordtui` 组的运维用户可直接持久化更新 `active.yaml`；若仅持有控制器 `secret` 而无目录写权限，可以 `ConfigReloadSource::Payload` 临时热重载（需在 UI 明确提示：**非持久化，遇 `SIGHUP` 或服务重启会回退为磁盘上的 `active.yaml`**）。

### `app.toml` 脱敏示例
```toml
[backend]
mode = "rest"                          # "rest" | "daemon" (路线 2)
controller = "http://127.0.0.1:9090"
secret = "<generated-random-secret>"
concord_bin = "concord"

[ui]
# 可选测速探测地址；留空时仅允许显式指定或离线测试，可替换为自建 204 端点
delay_test_url = "https://example.com/generate_204"
delay_test_timeout_ms = 5000
delay_test_concurrency = 16
log_buffer_capacity = 2000
mouse_enabled = true
```

### 配置激活与校验流水线
1. 从对应存储目录的 `sources/<id>.yaml` 读取原始配置；
2. 合并 `overrides.yaml`，并强制注入/保留本地 `external-controller` 与 `secret`（防止远端订阅覆盖导致 TUI 失联）；
3. 在 `StorePaths.active_config_path` 的**同级目录**创建临时文件（如 `<parent>/.active.yaml.tmp`，确保后续 `rename` 同文件系统原子生效，并拒绝跟随符号链接）；
4. 异步调用 `concord -t -c <tmp>`，解析标准输出 JSON（`warnings` / `error`）：
   - 退出码非 0 → 中止切换，删除临时文件，向 TUI 返回结构化错误；
   - 退出码为 0 → 原子 `rename` 到 `StorePaths.active_config_path`，返回 `ConfigReloadSource::Path(active_config_path)` 由调用方通过 `backend.reload_config()` 生效（若存在 `warnings` 在 UI 中提示查看详情）。

## 5. `crates/tui`：TEA 状态机、渲染与鼠标交互

### 核心模块划分（规划）
```text
crates/tui/src/
├── lib.rs              # run(backend, profiles, config) 公共入口与终端 RAII 保护
├── action.rs           # Action（用户意图）与 BackendEvent（异步回流）
├── state.rs            # AppState 及各页面子状态（Overview/Proxies/Profiles/Connections/Logs/Settings）
├── hit_map.rs          # HitMap(Vec<(Rect, MouseTarget)>) 与双击检测
├── input.rs            # crossterm KeyEvent / MouseEvent -> Action 映射
├── effects.rs          # 异步 Effect 执行器（REST 调用、Semaphore 并发测速、按需 StreamManager）
├── theme.rs            # 统一语义配色表（适配深色/浅色终端，延迟绿/黄/红分级）
└── views/
    ├── mod.rs          # 顶栏、Tab 栏、底栏与主布局分发
    ├── overview.rs
    ├── proxies.rs
    ├── profiles.rs
    ├── connections.rs
    ├── logs.rs
    ├── settings.rs
    └── modals.rs       # 命令面板、帮助浮层、文本输入框、二次确认弹窗
```

### 单向数据流（TEA / ELM）
```text
Terminal Event (Key/Mouse/Resize) ─┐
                                   ├─► mpsc ─► AppState::reduce() ─► [dirty = true] ─► 50ms 节流渲染
Backend Event (RPC Result / WS)  ──┘                  │
                                                      └─► Vec<Effect> ─► tokio::spawn 异步执行
```

### 终端安全 RAII 守护（`TerminalGuard`）
- 进入 TUI 时构造 `TerminalGuard`：开启 `RawMode`、`EnterAlternateScreen`、`EnableMouseCapture`。
- `Drop` 实现与自定义 `panic::set_hook` 均调用同一份幂等清理函数（关闭 `MouseCapture`、`LeaveAlternateScreen`、`DisableRawMode`），保证任何退出路径不损坏用户 SSH 终端。

## 6. 测试策略（无需真实内核即可跑全套 CI）

1. **`domain` 单元测试**：状态转换、排序/过滤算法、错误映射。
2. **`backend-rest` 协议集成测试**：在测试内启动本地临时 TCP/HTTP/WS Mock Server，验证鉴权头、`PATCH /configs`、`PUT /proxies/:name`、WebSocket 推送解析与断线重连。
3. **`profile-store` 文件系统测试**：使用 `tempfile::TempDir` 验证多订阅 CRUD、覆写合并与 `external-controller` 防覆盖保护。
4. **`tui` 视图与交互测试**：注入 `MockBackend` + `ratatui::backend::TestBackend`：
   - 模拟键盘按键验证页面切换、搜索过滤、节点选中状态；
   - 渲染一帧后从 `HitMap` 取出按钮坐标，模拟鼠标点击验证触发与键盘一致的 `Action`；
   - 验证切离连接页/日志页时按需流 `CancellationToken` 被取消。

## 7. 路线 1 迁移至路线 2 增量清单

1. 新增 `crates/concord-ipc`：按 [docs/concord-protocol.md](concord-protocol.md) 第二节实现握手、帧与 JSON-RPC 2.0 客户端，并针对 `schema/api.json` 编写契约测试。
2. 新增 `crates/cordd`：复用 `crates/profile-store`，托管 `concord` 子进程，维护 `seq` 状态同步、引用计数流扇出与后台定时订阅更新，对外监听 `/run/cordtui/ctl.sock`。
3. 新增 `crates/backend-daemon`：实现 `CoreBackend` Trait 对接 `cordd`，通过 `BackendCapabilities` 解锁 DNS 流、探针、MITM 与 Tailnet。
4. 在 `crates/app` 装配逻辑中增加 `backend.mode = "daemon"` 分支，`crates/tui` 核心视图零重写。
