# Concord 原生 IPC 与 cordd 控制协议

[架构](architecture.md) · [实现与测试](implementation.md) · [持久化矩阵](persistence.md)

| 连接 | 协议 | 实现 |
| --- | --- | --- |
| `cordtui` → `cordd` | `ctl.sock`、`CtlEnvelope`，版本 1 | [领域消息](../crates/domain/src/daemon_proto.rs) · [客户端](../crates/backend-daemon/src) · [服务端](../crates/cordd/src/server.rs) |
| `cordd` ↔ Concord | `concord-ipc/1`、JSON-RPC 2.0 | [原生客户端](../crates/concord-ipc/src) · [上游方法契约](../crates/concord-ipc/tests/contract.rs) |

原生接口依据 [Concord `7305c410`](https://github.com/concord-net/concord/tree/7305c410cbba7d09e75aef7f9e74c8cf85f375c3) 和[本地 schema 夹具](../crates/concord-ipc/tests/fixtures/concord_api_schema.json)核对。下文的 `v0.1.1+3` 指 Concord 的兼容版本。更新上游基线时应同步夹具、来源声明和契约测试，并检查旧版回包是否仍可解析。

定期核对的正式标签、平台和转发范围见[兼容性矩阵](compatibility.md)。契约测试可用 `CORDTUI_CONTRACT_SCHEMA` 指定临时上游定义，不设置时固定使用仓库夹具。

## Concord 原生 IPC

### 1. 进程启动与反向连接
1. `cordd` 在 `0700` 私有目录监听 Unix Domain Socket（权限 `0600`），生成 32 字节小写十六进制 ASCII `token`（`[0-9a-f]{32}`）。
2. `cordd` 启动 `concord <socket_path>`（唯一位置参数），向子进程 `stdin` 写入 `<token>\n`（上游行上限 34 字节）后立即关闭 `stdin`。
3. `concord` 反向 `dial` 该 Socket，并作为发起方（Initiator）启动握手。
4. **生命周期绑定**：该 IPC 连接断开或收到 SIGTERM、SIGINT 时，`concord` 自动清理 TUN 路由并退出（清理超时 3s）。
5. **配置预校验**：`concord -t -c <config.yaml>` 可在不影响运行态的前提下校验 YAML，成功返回 `{"warnings": [...]}`（退出码 `0`），失败返回 `{"error": "..."}`（退出码 `1`）。

### 2. `concord-ipc/1` 双向 HMAC-SHA256 握手
- 常量：`LABEL = b"concord-ipc/1"`、`NONCE_LEN = 16`、`PROOF_LEN = 32`、`INITIATOR_ROLE = 1u8`（Core）、`RESPONDER_ROLE = 2u8`（Host）、`HANDSHAKE_TIMEOUT = 5s`。
- **HMAC Key**：直接使用 `token` 的 **32 字节 UTF-8 ASCII 字节**（`token.as_bytes()`，而非 hex 解码后的 16 字节）。
- `proof(role, init_nonce, resp_nonce) = HMAC-SHA256(key = token.as_bytes(), data = LABEL || role || init_nonce || resp_nonce)`。
- 交互流程（**每条握手消息均带 4 字节小端 `u32` 长度前缀**）：
  1. Core → Host：`len=16 (u32 LE)` + 16 字节随机 `init_nonce`。
  2. Host → Core：`len=48 (u32 LE)` + `resp_nonce[16] || proof(2, init_nonce, resp_nonce)[32]`。
  3. Core → Host：校验 Host proof 后，回复 `len=32 (u32 LE)` + `proof(1, init_nonce, resp_nonce)[32]`。
  4. Host 使用常量时间比较（`verify_slice`）校验 Core proof，通过后进入 JSON-RPC 2.0 会话。

### 3. 帧格式、协议限制与标准启动序列
- **帧格式**：4 字节小端无符号整数 `u32`（payload 长度）+ UTF-8 JSON 字节流。
- **协议版本与常量**：`PROTOCOL_VERSION = 1`、`MAX_MESSAGE = 64 MiB`（Host→Core）、`MAX_REPLY = 1 GiB`（Core→Host）、`MAX_BATCH_BYTES = 51_200`、`DEFAULT_CREDIT = 4`、`DEFAULT_BATCH_MS = 16`、`MAX_INFLIGHT = 200`、`WRITE_TIMEOUT = 10s`。
- **标准启动序列**：
  1. `core.hello`（协商协议版本、能力集 `methods`/`features` 与 `limits.maxMessage`）
  2. `core.init`（传入工作目录 `home`；`config.apply(whole)` 路径应保持位于 `home` 目录内以兼容特权模式校验）
  3. `config.apply`（`source` 支持 `whole`、`fallback` 或重启秒级恢复的 `replay`；仅当 `hello.features.checksProfileSha256 == true` 时附带 `whole.sha256`，以同时兼容 `v0.1.1+3` 与所记录的上游快照）
  4. `engine.start`（传入空对象 `{}` 双向兼容 `v0.1.1+3` 与所记录的上游快照，打开监听端口与 TUN，并通过 `engine.state` 持续跟踪运行状态与 `faults`）

### 4. JSON-RPC 2.0 取消、背压（`$/credit`）、关键方法约定与 `seq` 同步
- **请求与流取消**：统一使用通知方法 **`$/cancel`**（而非 `$/cancelRequest`），参数为 `{"id": <req_id>}`；取消流订阅同样发送 `$/cancel` 并携带开启该流时的请求 `id`。
- **背压流（`$/credit`）**：订阅流开启后，消费端发送 `{"method":"$/credit","params":{"sub":<u64>,"n":<u64>}}` 授予额度（`n=0` 立即冲刷当前批处理窗口而不增额）；无额度时内核不产生事件。
- **关键方法**：
  - **内存与运行统计**：无 `memory.watch` 流；统一通过 unary 方法 **`core.stats`**（`{ view?: "summary" | "detail" }`）轮询获取 `rss`、`process` 等指标。
  - **缓存清理**：无 `cache.*` 命名空间；对应方法为 **`dns.clearCache`** 与 **`dns.flushFakeIp`**。
  - **规则管理**：原生 IPC `rule.*` 仅提供 **`rule.list`**，不提供单条规则启禁用接口（如需调整规则应通过订阅覆写 + `config.apply` 处理）。
  - **Geo 更新**：`geo.update` 接收数据库名 `MMDB`、`ASN`、`GEOSITE`。
  - **MITM 抓包控制**：通过 `mitm.certificate` / `mitm.generateCertificate` / `mitm.query` 查询与管理证书及会话，通过 `config.patch` 的 `options.mitmCapture` 开关捕获。
- **各流背压策略**：
  - **`Latest`**（仅保留最新值）：`traffic.watch`、`proxy.watch`、`route.watch`、`engine.state`、`mesh.watch`
  - **`DropOldest`**（队列满丢弃最老条并上报丢弃计数）：`log.watch`、`dns.watch`
  - **`Resync`**（溢出要求消费端重新拉取完整快照）：`connection.watch`、`events.watch`、`delay.run`
- **多端状态一致（`seq` 四步法）**：
  1. 打开 `events.watch (state: true)`；
  2. 调用 `config.general` 获取当前配置、节点选择及基准 `seq`；
  3. 丢弃所有 `<= 基准 seq` 的 `stateChanged` 事件，按序应用更新；
  4. 收到 `Resync` 时重复步骤 1~3。

## 客户端控制协议

- **传输层**：Unix Domain Socket（系统默认路径 `/run/cordtui/ctl.sock`，父目录权限 `0750`，Socket 文件权限 `0660`，属组 `cordtui`）。
- **帧格式**：**4 字节小端 `u32` 长度前缀 + UTF-8 JSON 编码的 `CtlEnvelope`**（单帧上限 `64 MiB`，禁止 0 字节帧，写超时 `10s`，单连接发送队列有界容量 `256`）。
- **协议版本**：`CTL_PROTOCOL_VERSION = 1`（定义于 `crates/domain/src/daemon_proto.rs`）。
- **消息模型**：
  - 请求 / 响应：`CtlRequest`（覆盖 `CoreBackend` 全部 unary 方法、`ProfileStore` 全部方法、能力协商与设置读写）与 `CtlResponse` / `CtlError`。
  - 流式订阅：每条按需订阅独占一条 Unix Socket 长连接，推送 `CtlStreamFrame`（含 `Data` / `Reconnecting` / `ResyncRequired` / `Closed` 语义）；客户端退订或 `Drop` 时尽力发送 `Unsubscribe` 并立即关闭连接，按需上游流在最后一个订阅者离开时通过 `$/cancel` 退订。连接账本与近期记录由守护进程持续维护。
- **并发与串行保护**：多终端可同时连接 `ctl.sock`；所有订阅元数据与配置落盘由 `cordd` 进程串行代理，避免多客户端并发直写配置目录造成漂移。

### 运行版本与文件身份

`runtime_info` 兼容追加 `daemon_version`、`daemon_restart_required`、`core_restart_required`、`core_sha256`、`core_release` 和 `using_fallback`。旧端缺少的版本和摘要保持未知。旧客户端忽略新增键，控制协议仍为版本 1。

守护进程在内核启动时记录文件身份，在后台计算实际程序的 SHA-256。只接纳架构、摘要均匹配的安装记录。受管 Alpine 入口按实际内核文件比对。运行期间入口或程序被替换时，当前进程的摘要与标签不会跟着磁盘一起变。摘要只经本机控制套接字返回，查询发布源时不会发送。配置回退标志独立于激活索引，可用于核对重启结果。

### 超时与重连

[客户端适配器](../crates/backend-daemon/src/lib.rs)默认给常规请求 10 秒，给慢操作 120 秒。客户端等待超时不代表服务端没有提交。重新读取状态后再决定是否重试。

客户端重新订阅流量、日志和 DNS 成功后，本地适配器发送一次 `ResyncRequired`。流量触发当前页刷新，日志无需等待新记录即可撤下重连通知，DNS 重读近期记录。控制面帧格式不变。

### 出口探测与连接历史

- `probe_exit_ip` 可命中缓存，`refresh_exit_ip` 主动清除缓存后重测。启用混合端口时，出口和服务探针使用本机代理。关闭端口时，原生探针使用 `DIRECT`、`GLOBAL` 或规则模式的首条启用的 `MATCH` / `FINAL` 目标。没有可用目标时返回不支持。
- `connections_snapshot` 和连接订阅首帧的 `connections` 只含活跃连接。可选 `recent_closed` 从新到旧最多 64 条，后续流帧只带该批新增的关闭记录。字段缺失按空列表解码。客户端按连接 ID 与开始时间去重。历史不参与速率计算、账本累计或断开操作。
- `capture_overview.http_requests` 保留原协议字段名，统计含主机名或 MITM 标记的连接。HTTP 页签单独使用 MITM 交换记录。使用新功能需配套升级客户端和守护进程。

### 资源与流量查询（FC-10）

- `ctl.sock` 的 `geo_status` 返回三类文件大小、修改时间、覆写 URL 和更新策略。`update_geo_item` 调用 `geo.update`。`set_geo_url_override` 写入 `geox-url`，保存或清除后重新构建并应用激活配置。无激活配置时，下次激活生效。
- `import_provider_yaml` 在守护进程端合并新增集合，返回 `ConfigOverrideSaved` 和重载结果。`preview_rule_provider` 通过 `provider.list` 按名称查找规则集。二进制文件通过 `ruleSet.dump` 内联返回，文本文件限制在状态目录内。预览最多 64 KiB。
- `traffic_report` 的可选 `bucket_index` 从 0 开始。总览与排名只统计选中桶，柱图保留整个周期。`traffic_item_detail` 接受相同的范围、偏移和桶序号，另需 `dimension`（apps、domains、nodes）和 `name`。每小时最多保留 1024 条交叉记录。旧账本或超出容量时，无法归类的字节单列为 `unclassified_bytes`。

### 配置扩展与分享链接

控制面提供 `profile_extension`（参数 `id` 和可选 `content`，省略或 null 表示读取，空字符串表示清除）与 `profile_links`（参数 `id`），均返回 `profile_text`。两者使用慢请求超时。守护进程通过 Concord 原生 `convert.decodeLinks` 和 `convert.encodeLinks` 处理分享链接。扩展保存在私有配置索引中，常规配置列表不返回扩展正文。客户端与守护进程需配套升级。

新版客户端通过 `profile_save_extension` 传递 `id`、打开编辑器时的 `expected` 原文与 `content` 新正文。守护进程在控制写锁内检查原文，已变化时返回 `409 stale_extension`，校验成功才修改索引。单独的方法避免旧守护进程忽略校验参数。旧客户端的 `profile_extension` 仍可读写，但旧写法无法检测并发冲突。

### 持久化和并发语义

- 控制面 `profile_activate` 使用 `id`，成功返回 `active_config`，已经校验、落盘并重载。`profile_update` 若提交时条目处于激活状态，也完成同样的应用步骤。旧 `profile_build_active_config` 保留纯构建行为。客户端与服务端须配套升级。
- `patch_general` 以原生 `config.patch` 热改并核对 `config.general` 和 `engine.state`。写回快照和覆写的只有明确传入的键。应用配置时 `whole.selection` 仅含当前订阅的手选与固定映射。`proxy.select` 后回读 Selector 的 `now` 或自动组的 `fixed`，空固定表示解除。只有快照摘要与前次成功应用相符且无需重放显式选择时才尝试 replay。
- `changes` 流在订阅或重连后立即发送一次空数据事件。后续通知只表示缓存可能过期，客户端合并通知并重读状态。`system_proxy_changed` 请求通知其他客户端重读本机代理文件，不经守护进程传递本机环境或用户名。
- `save_config_overrides` 的 `raw_yaml` 和 `save_raw_overrides_yaml` 可选的 `expected` 是编辑前文本。冲突返回 `stale_overrides`，旧客户端省略 `expected` 时沿用原始保存语义。`change_daemon_setting` 一次更新一个调度参数并返回合并结果，完整替换接口仍可用。
- 在 `profile_update_meta.patch` 中，缺失的调度键和旧客户端发送的 null 保持原值，字符串 `inherit` 清除单条覆写，布尔和整数设置显式值。使用场景见[审计与重启实测](persistence.md)。

## 本地配置节点同步

控制面能力 `supports_node_sync` 默认关闭。新客户端遇到旧服务仍可逐条更新订阅，节点同步提示升级；旧客户端的单条更新也能触发新版守护进程中的自动同步。下表为控制面消息名，不扩展上游 Concord IPC。

| 请求 | 参数 | 返回及约束 |
| --- | --- | --- |
| `profile_node_sync_get` | `id` | `profile_node_sync_view`，本地节点名称、来源、绑定、检查结果与编辑版本 |
| `profile_node_sync_sources` | `source` 可空，`offset`、`limit` | 远程来源 ID 与名称，指定来源时另含按页节点名、偏移和总数。每页至多 512 个 |
| `profile_node_sync_preview` | `id`、有序 `sources` | 只读视图，含建议和待解绑名称。返回关联视图与名称页分别限制在 32 MiB 以内 |
| `profile_node_sync_save` | `id`、`edit` | 版本、拟保存的关联以及 `confirm_unlink`。移除已使用来源必须确认。返回最新视图与统计 |
| `profile_node_sync_run` | `id`、可空 `local` | 指定一个本地名或全部，使用缓存，返回视图与更新、未变、缺失、跳过、失败统计 |
| `profile_update_batch` | `ids` | 去重后下载，按来源与目标分别报告结果。目标失败不回滚成功来源 |
| `profile_delete_preview`、`profile_delete_confirmed` | `id`，确认另传 `version` | 查询影响及版本，确认时复查。有关联的来源不能用普通删除绕过确认 |

编辑版本覆盖目标及相关来源的配置、元数据和关联。选组偏好独立变更。过期提交返回 `stale_node_sync`，客户端保留草稿直至确认刷新。接口不返回 YAML、URL 或上游参数。代理目录新增可选的 `missing_nodes`，仅包含激活配置的缺失本地名。流增量保留该集合，重新加载激活配置时重建。原始 `alive` 与 `delay_ms` 不变。
