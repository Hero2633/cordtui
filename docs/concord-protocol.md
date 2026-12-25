# Concord 协议速查手册（给开发者的接口契约）

本文档汇总上游 Concord 内核在**路线 1（REST/WS）**与**路线 2（原生 IPC / JSON-RPC 2.0）**下的协议契约，方便开发与维护时直接查阅，无需反复翻阅内核源码。

> **上游核实基线**：
> - 上游仓库：`https://github.com/concord-net/concord`
> - 包版本与快照：`0.1.1` 开发快照（位于 `v0.1.1` tag 之后）
> - 核实 Commit：`7305c410cbba7d09e75aef7f9e74c8cf85f375c3`
> - 后续推进上游内核版本时，须对照更新本基线并重跑契约测试。

---

## 一、路线 1：独立模式（`concord run`）与 REST/WebSocket 接口

### 1. 启动与信号行为
- 启动命令：`concord run -c <config.yaml> -d <home_dir>`（`-f` 等价于 `-c`）。
- 热重载：向进程发送 `SIGHUP` 重新读取启动时指定的 `-c` 文件；校验失败时保持当前运行配置不变。
- 预校验命令：`concord -t -c <config.yaml>`
  - 成功输出 JSON：`{"warnings": [{"level": "warning"|"info", "code": "...", "path": "...", "message": "..."}]}`，退出码 `0`。
  - 失败输出 JSON：`{"error": "..."}`，退出码 `1`。

### 2. 鉴权与连接限制
- HTTP 鉴权头：`Authorization: Bearer <secret>`（`secret` 为空时无鉴权，但 `cordtui` 要求默认生成非空随机 `secret` 并仅监听 `127.0.0.1`）。
- WebSocket 鉴权：支持 `Authorization: Bearer <secret>` 请求头或查询参数 `?token=<secret>`。
- 最大并发会话数：`256`（含 WebSocket）；HTTP 请求头/空闲超时 `30s`。

### 3. 核心 HTTP REST 端点

| 方法与路径 | 用途 | 关键参数 / 请求体 / 行为说明 |
| :--- | :--- | :--- |
| `GET /` | 存活探测 | 返回 `{"hello": "<implementation>"}` |
| `GET /version` | 内核版本 | 返回 `{"meta": true, "version": "vX.Y.Z"}` |
| `GET /configs` | 获取当前通用配置 | 返回 `mode`、`log-level`、`mixed-port`、`allow-lan`、`ipv6`、`tcp-concurrent`、`find-process-mode`、`tun` 等 |
| `PATCH /configs` | 热修改通用配置 | 见下方“允许与拒绝字段” |
| `PUT /configs?force=true` | 热重载配置文件 | 请求体 `{"path": "<abs_path>"}` 或 `{"payload": "<yaml_text>"}`；独立模式下保持外部控制器监听地址不变 |
| `POST /configs/geo` | 更新 Geo 数据库 | 触发 MMDB / ASN / GeoSite 更新 |
| `GET /proxies` | 获取全部策略组与节点 | 返回 `{"proxies": { "<name>": {...} }}` |
| `GET /proxies/:name` | 获取单个代理/分组 | 返回单个节点或分组详情 |
| `PUT /proxies/:name` | 切换分组选中节点 | 请求体 `{"name": "<member_name>"}` |
| `DELETE /proxies/:name` | 清除固定节点（如 Smart/Fallback） | 恢复自动选择 |
| `GET /proxies/:name/delay` | 测试单节点延迟 | Query：`?url=<test_url>&timeout=<ms>`，返回 `{"delay": <ms>}` |
| `GET /group` / `GET /group/:name` | 获取策略组列表/单个组 | — |
| `GET /group/:name/delay` | 批量测分组延迟 | Query：`?url=<test_url>&timeout=<ms>`，返回 `{"<node>": <ms>, ...}` |
| `GET /connections` | 获取当前连接快照 | 返回 `{downloadTotal, uploadTotal, connections: [...]}` |
| `DELETE /connections` | 关闭全部活跃连接 | — |
| `DELETE /connections/:id` | 关闭指定 ID 连接 | — |
| `GET /rules` | 获取规则列表 | 返回 `{"rules": [...]}` |
| `PATCH /rules/disable` | 启用/禁用指定索引规则 | 请求体 `{"<index>": true|false}` |
| `GET /providers/proxies` | 获取代理集合列表 | — |
| `PUT /providers/proxies/:name` | 更新指定代理集合 | — |
| `GET /providers/proxies/:name/healthcheck` | 对代理集合执行健康检查 | — |
| `GET /providers/rules` | 获取规则集合列表 | — |
| `PUT /providers/rules/:name` | 更新指定规则集合 | — |
| `POST /cache/dns/flush` | 清空 DNS 缓存 | 返回 `204 No Content` |
| `POST /cache/fakeip/flush` | 清空 Fake-IP 映射 | 返回 `204 No Content` |
| `GET /dns/query` | 执行单次 DNS 查询 | Query：`?name=<domain>&type=<A|AAAA|...>` |

#### `PATCH /configs` 字段约束（独立模式 `host_owned = false`）
- **允许热修改**：`mode`、`find-process-mode`、`log-level`、`allow-lan`、`bind-address`、`lan-allowed-ips`、`lan-disallowed-ips`、`ipv6`、`tcp-concurrent`、`mixed-port`、`tun`（仅 `enable`、`device`、`auto-route`；`stack` 被静默忽略）。
- **明确拒绝（返回错误）**：`port`、`socks-port`、`redir-port`、`tproxy-port`、`tuic-server`、`ss-config`、`vmess-config`、`tcptun-config`、`udptun-config`、`skip-auth-prefixes`、`interface-name`、`sniffing` 以及 `tun` 下的其余子键。修改这些项必须通过 `profile-store` 生成新配置后走 `PUT /configs` 热重载。

### 4. WebSocket / 分块流式端点

| 路径 | 推送周期与内容 | TUI 订阅策略 |
| :--- | :--- | :--- |
| `GET /traffic` (WS) | 默认 `1s`，返回 `{"up": <B/s>, "down": <B/s>}` | 全局常驻（轻量） |
| `GET /memory` (WS) | 默认 `1s`，返回 `{"inuse": <bytes>, "oslimit": <bytes>}` | 全局或概览页订阅 |
| `GET /connections` (WS) | 默认 `1s`（可选 `?interval=<ms>`，下限 `100ms`），**每帧全量连接表** | **仅请求页（及路线 1 流量统计页）激活时订阅** |
| `GET /logs` (WS) | 实时逐条推送；Query：`?level=<debug|info|warning|error>`（可选 `&format=structured`） | **仅工具 → 核心 → 日志页激活时订阅** |

---

## 二、路线 2：宿主托管模式与原生 IPC / JSON-RPC 2.0 契约

> 本节为 `crates/concord-ipc` 与 `crates/cordd` 的已核实协议契约（对照上游 `schema/api.json` 及 `crates/ipc`、`crates/message`、`crates/proto` 源码）。

### 1. 进程启动与反向连接
1. `cordd` 在 `0700` 私有目录监听 Unix Domain Socket（权限 `0600`），生成 32 字节小写十六进制 ASCII `token`（`[0-9a-f]{32}`）。
2. `cordd` 启动 `concord <socket_path>`（唯一位置参数），向子进程 `stdin` 写入 `<token>\n`（上游行上限 34 字节）后立即关闭 `stdin`。
3. `concord` 反向 `dial` 该 Socket，并作为发起方（Initiator）启动握手。
4. **生命周期绑定**：当且仅当该条 IPC 连接断开（或收到 SIGTERM/SIGINT）时，`concord` 自动清理 TUN 路由并退出（清理超时 3s）。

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
  3. `config.apply`（`source` 支持 `whole`、`fallback` 或重启秒级恢复的 `replay`；仅当 `hello.features.checksProfileSha256 == true` 时附带 `whole.sha256`，以同时兼容 `v0.1.1+3` 与最新 `main`）
  4. `engine.start`（传入空对象 `{}` 双向兼容 `v0.1.1+3` 与 `main`，打开监听端口与 TUN，并通过 `engine.state` 持续跟踪运行状态与 `faults`）

### 4. JSON-RPC 2.0 取消、背压（`$/credit`）、接口差异与 `seq` 同步
- **请求与流取消**：统一使用通知方法 **`$/cancel`**（而非 `$/cancelRequest`），参数为 `{"id": <req_id>}`；取消流订阅同样发送 `$/cancel` 并携带开启该流时的请求 `id`。
- **背压流（`$/credit`）**：订阅流开启后，消费端发送 `{"method":"$/credit","params":{"sub":<u64>,"n":<u64>}}` 授予额度（`n=0` 立即冲刷当前批处理窗口而不增额）；无额度时内核不产生事件。
- **与 REST 端点的精确接口差异（实核纠偏）**：
  - **内存与运行统计**：无 `memory.watch` 流；统一通过 unary 方法 **`core.stats`**（`{ view?: "summary" | "detail" }`）轮询获取 `rss`、`process` 等指标。
  - **缓存清理**：无 `cache.*` 命名空间；对应方法为 **`dns.clearCache`** 与 **`dns.flushFakeIp`**。
  - **规则管理**：原生 IPC `rule.*` 仅提供 **`rule.list`**，不提供 `rule.disable`（规则启禁用需通过 profile 覆写 + `config.apply` 或路线 1 REST 处理）。
  - **Geo 更新**：`geo.update` 接收数据库名 `MMDB`、`ASN`、`GEOSITE`。
  - **MITM 抓包控制**：通过 `mitm.certificate` / `mitm.generateCertificate` / `mitm.query` 查询与管理证书及会话，通过 `config.patch` 的 `options.mitmCapture` 开关捕获。
- **各流策略**：
  - **`Latest`**（仅保留最新值）：`traffic.watch`、`proxy.watch`、`route.watch`、`engine.state`、`mesh.watch`
  - **`DropOldest`**（队列满丢弃最老条并上报丢弃计数）：`log.watch`、`dns.watch`
  - **`Resync`**（溢出要求消费端重新拉取完整快照）：`connection.watch`、`events.watch`、`delay.run`
- **多端状态一致（`seq` 四步法）**：
  1. 打开 `events.watch (state: true)`；
  2. 调用 `config.general` 获取当前配置、节点选择及基准 `seq`；
  3. 丢弃所有 `<= 基准 seq` 的 `stateChanged` 事件，按序应用更新；
  4. 收到 `Resync` 时重复步骤 1~3。
