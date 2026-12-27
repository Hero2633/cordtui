# 开发与测试索引

[贡献流程](../CONTRIBUTING.md) · [架构与依赖](architecture.md) · [当前进度](roadmap.md) · [设计与验收](design/README.md)

工作区使用 Rust 2024。所有路径相对仓库根目录。优先按变更涉及的行为定位代码，提交前再运行[完整检查](../CONTRIBUTING.md#checks)。

## 从一次操作追踪到实现

| 操作 | 从这里开始 | 继续查看 |
| --- | --- | --- |
| 版本检查与确认 | [发布查询](../crates/app/src/release.rs)、[关于页](../crates/tui/src/views/tools/about.rs)、[版本状态](../crates/tui/src/state/releases.rs) | 只将用户确认的目标传回应用层，终端恢复后由[授权入口](../crates/app/src/authorize.rs)构造固定命令。详见[交互验收](design/updates.md) |
| 启动客户端或执行命令 | [`app/src/main.rs`](../crates/app/src/main.rs)、[`cli.rs`](../crates/app/src/cli.rs) | `config.rs` 合并设置，`commands.rs` 分派命令，`sysproxy.rs` 管理代理环境，`manage.rs` 负责管理命令，[升级准备](../crates/app/src/manage/upgrade.rs)、[原子交换与恢复](../crates/app/src/manage/transaction.rs)和[本机健康复验](../crates/app/src/manage/service.rs)分开测试 |
| 新增按键或按钮 | [`tui/src/input.rs`](../crates/tui/src/input.rs)、[`hit_map.rs`](../crates/tui/src/hit_map.rs) | `action.rs` 定义动作，`state.rs` 处理状态，`effects.rs` 执行异步任务，`views/` 绘制可见区域 |
| 修改保存和重试逻辑 | [`tui/src/state/forms.rs`](../crates/tui/src/state/forms.rs)、[`recovery.rs`](../crates/tui/src/state/recovery.rs) | 复查重复提交、关闭后回执、超时、重连及重新打开同一表单的行为 |
| 新增守护进程操作 | [`domain/src/daemon_proto.rs`](../crates/domain/src/daemon_proto.rs) | 在领域接口、[客户端适配器](../crates/backend-daemon/src)、[服务端](../crates/cordd/src/server.rs)与[请求处理](../crates/cordd/src/hub.rs)之间核对消息与错误 |
| 调整内核调用 | [`concord-ipc/src/api.rs`](../crates/concord-ipc/src/api.rs)、[`types.rs`](../crates/concord-ipc/src/types.rs) | 对照[契约](concord-protocol.md)，检查 `client.rs` 的流控制、`process.rs` 的子进程管理和 `cordd/src/core_manager.rs` 的恢复路径 |
| 修改配置与恢复 | [`cordd/src/hub/config.rs`](../crates/cordd/src/hub/config.rs) | `profile-store/src/` 中的 `merge.rs`、`extension.rs`、`validator.rs`、`transaction.rs` 和 `backup.rs` |
| 调整流量统计 | [`domain/src/stats.rs`](../crates/domain/src/stats.rs)、[`cordd/src/ledger.rs`](../crates/cordd/src/ledger.rs) | 按小时聚合、去重与容量限制在领域层，刷盘和加载在服务端，`tui/src/views/traffic.rs` 负责展示 |

## 示例：给配置页增加一项操作

1. **定义行为。** 确定操作对象、触发方式、权限和失败后的状态。共享写入通过 `cordd` 执行，界面不直接修改配置文件。
2. **检查协议。** 已有能力优先复用。新增方法时检查旧客户端和旧服务的处理方式，补充领域模型、能力标志、模拟后端、协议文档和集成测试。
3. **连接界面。** 键盘和鼠标派发同一动作。绘制时注册命中区域，窄屏保留完整操作名。文案覆盖中英文。命令面板入口维护在 `COMMAND_SPECS`。
4. **隔离异步回执。** 用操作标识关联请求和表单。提交期间避免重复发送。旧回执不得关闭新表单。保存失败保留草稿，超时提示核对状态，待重载的结果单独显示。
5. **验证端到端行为。** 先用 `TestBackend` 检查键鼠和焦点，再用独立服务核对索引、快照、运行状态及重启后的值。涉及转发时检查实际请求。同步[按键表](keybindings.md)、[用户指南](user-guide.md)和对应验收记录。

## 维护要点

- **事件调度。** [主循环](../crates/tui/src/lib.rs) 等待输入、后台事件和待绘制期限。后台通道容量 256，单批最多 32 条或 2 ms，避免连续事件阻塞输入。普通后台变化按 50 ms 合并，样本使用[刷新策略](user-guide.md#常规主题与快捷键)。批量测速默认并发 16，日志默认缓存 2000 条。
- **流与重连。** `effects.rs` 的 `sync_on_demand_streams` 管理页面订阅。切页、断开、重新订阅和过期事件均需验证。恢复提示按数据来源分别清除。重连不应等待下一条日志才能恢复界面。
- **并发写入。** `controlled_request` 和 `change_config` 处理写入与补偿。覆写和扩展检查编辑前原文。多文件事务中断后由实例锁持有者恢复。检查读回值、回滚和重复启动，详见[持久化矩阵](persistence.md)。
- **节点同步。** [来源与匹配](../crates/profile-store/src/store/node_sync.rs)生成只读建议和编辑版本。`candidate.rs` 按最新绑定和暂停范围筛选，`splice.rs` 定位待替换的 YAML 节点。[服务端](../crates/cordd/src/hub/node_sync.rs)逐个目标提交。校验成功但节点被隔离时仍要拒绝受影响的变更。详见[同步语义](node-sync.md)。

## 选择回归测试

在仓库根目录运行与改动相关的命令。常规测试使用模拟后端、临时目录和本地套接字，不需要真实订阅。

| 改动 | 测试命令 |
| --- | --- |
| 领域模型、账本 | `cargo test --locked -p cordtui-domain` |
| 原生协议与握手、取消、背压 | `cargo test --locked -p cordtui-concord-ipc` |
| 控制协议、超时与断连 | `cargo test --locked -p cordtui-backend-daemon --test daemon_backend` |
| 守护进程与内核状态恢复 | `cargo test --locked -p cordtui-cordd --test daemon_integration` |
| 配置存储、校验与事务 | `cargo test --locked -p cordtui-profile-store --test profile_store` |
| CLI、安装管理、系统代理 | `cargo test --locked -p cordtui-app` |
| 页面切换与鼠标路径 | `cargo test --locked -p cordtui-tui --test tui_integration --test click_paths` |
| 表单与覆写 | `cargo test --locked -p cordtui-tui --test config_overrides_parity` |
| 节点同步、资源、日志和流量 | `cargo test --locked -p cordtui-tui --test node_sync --test resources_logs_traffic` |

模拟测试只覆盖被模拟的条件。真实服务的配置生效、系统权限、内核兼容和转发结果应分别记录。参考[实机验证](design/vm-checks.md)和[终端验收方法](design/acceptance.md)。
