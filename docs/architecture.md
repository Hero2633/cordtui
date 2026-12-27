# 系统架构

[文档索引](README.md) · [实现与测试](implementation.md) · [控制协议](concord-protocol.md) · [存储与恢复](persistence.md)

`cordtui` 是终端和命令行客户端。`cordd` 是 systemd 管理的守护进程，负责共享状态、配置事务和 Concord 子进程的生命周期。代理流量由 Concord 转发。关闭终端不停止代理，定时订阅更新与流量记账可继续运行。

## 进程与通信

```mermaid
flowchart LR
    subgraph Clients["终端会话"]
        App["cordtui · CLI / TUI"] --> Adapter["backend-daemon"]
    end
    subgraph Service["cordd.service"]
        Server["控制套接字"] --> Hub["DaemonHub"]
        Hub --> Store["profile-store"]
        Hub --> Ledger["PersistentLedger"]
        Hub --> IPC["concord-ipc"]
    end
    Adapter <-->|"ctl.sock · CtlEnvelope"| Server
    IPC <-->|"私有 Unix 套接字 · JSON-RPC 2.0"| Core["Concord 子进程"]
    Store -->|"校验候选配置"| Validator["concord -t"]
```

两条连接有独立的协议和权限。终端只连接本机 `ctl.sock`，不持有内核握手凭据。守护进程创建私有套接字并启动 Concord，后者回连并完成双向认证。工作区不链接上游 Rust crate。具体帧格式、事件同步、取消和背压见[协议说明](concord-protocol.md)。

## 工作区依赖

下表列出允许直接依赖的内部 crate。新增依赖时同时检查 [AGENTS.md](../AGENTS.md) 的限制及对应 `Cargo.toml`。

| Crate | 职责 | 内部依赖 |
| --- | --- | --- |
| [domain](../crates/domain/src) | 领域模型、`CoreBackend`、`ProfileStore`、能力协商和控制消息 | 无 |
| [concord-ipc](../crates/concord-ipc/src) | 子进程管理、握手、原生协议编解码和流控制 | 无 |
| [profile-store](../crates/profile-store/src) | 订阅获取、覆写、校验、事务与备份 | `domain` |
| [cordd](../crates/cordd/src) | 控制服务、内核状态、调度、探测和账本 | `domain`、`concord-ipc`、`profile-store` |
| [backend-daemon](../crates/backend-daemon/src) | 实现领域接口，封装控制请求、订阅和重连 | `domain` |
| [tui](../crates/tui/src) | 状态机、事件调度、渲染、命中检测和本地偏好模型 | `domain` |
| [app](../crates/app/src) | 装配依赖，处理命令行、本机环境、偏好持久化和程序升级 | `domain`、`backend-daemon`、`tui` |

`domain` 不执行网络、磁盘或终端 I/O。`tui` 只消费领域数据，后端适配器负责协议转换。CLI 和 TUI 使用相同的服务端写入流程。

## 配置写入与恢复

1. **准备候选配置。** `cordd` 管理订阅索引和来源副本。网络下载在写锁外进行，提交前重新核对来源和激活状态。`profile-store` 处理单条扩展、全局覆写和外部控制器字段，调用 `concord -t` 校验。
2. **提交与应用。** 控制写入串行执行。配置读锁隔离中间状态。跨文件更新使用私有写前日志，文件经同目录临时文件同步并原子替换。`config.apply(whole)` 使用内核工作目录下的 `runtime/active.yaml`，与配置目录的激活快照分开。
3. **核对与通知。** 守护进程检查内核实际状态，完成事务后通知客户端重新读取。客户端断开时，已接收的写入仍可能完成。超时后先回读状态，避免重复提交。
4. **恢复。** 应用失败时恢复相关文件和运行状态。服务重启时，持有实例锁的进程先处理未完成事务。配置恢复与显式节点选择的重放按[持久化矩阵](persistence.md)执行。

批量同步对每个来源和本地目标独立提交。一个目标失败时，已成功的来源和其他目标保留。同步只写入托管副本，详见[节点同步](node-sync.md)。

客户端偏好和 Linux 系统代理文件由应用层管理。偏好按用户及字段合并，系统代理按作用域写入。客户端之间通过变更通知重新读取，不传递其他用户的环境变量。

## 版本检查与程序升级

客户端在后台分别查询 cordtui 和 Concord 的最新正式发布。守护进程通过控制协议报告运行版本、内核文件摘要、保底状态和程序变更。客户端在本地比较发布清单、运行证据与[兼容性矩阵](compatibility.md)。关闭界面会结束定时检查。守护进程不接收安装命令或管理员密码。

确认升级后，界面将选定版本交给应用层。应用层恢复终端，再调用固定的本机管理命令，普通用户通过系统 sudo 授权。管理命令锁定安装目录，先下载校验全部目标并在各目标所在文件系统暂存。交换前持久化单独的程序升级日志，原来运行的服务在全部交换后重启。健康复验涵盖 IPC、运行版本、引擎和原激活快照，有混合端口时另验本机转发。切换或复验失败时按相反顺序恢复，未完成的事务在下次执行升级命令时优先处理。详见[升级与恢复](user-guide.md#upgrade)。

## 终端状态与数据订阅

键盘、点击和滚轮生成 `Action`。`AppState::reduce` 更新状态并返回 `Effect`，后台任务通过有界通道返回 `BackendEvent`。输入立即请求绘制，后台变化按类别合并。只为可见行生成内容和鼠标区域。排序与过滤复用索引，源快照变化时重新计算。

| 数据 | 客户端订阅范围 |
| --- | --- |
| 流量、配置变更 | 整个会话 |
| 内存 | 仪表盘 |
| 代理组 | 仪表盘、代理页 |
| 连接 | 仪表盘和请求页共享一个订阅 |
| DNS | 请求页 |
| 日志、Tailnet | 对应工具子页 |

客户端离开页面时释放不再需要的流。守护进程另行维护流量账本和最近 64 条关闭记录。关闭记录只在内存中保存，账本按 UTC 小时聚合并持久化，约保留 31 天。

## 系统权限

- [服务单元](../packaging/systemd/cordd.service) 使用专用 `cordtui` 用户与组，设置 `NoNewPrivileges`，能力范围为 `CAP_NET_ADMIN` 和 `CAP_NET_BIND_SERVICE`。
- 控制套接字默认位于 `/run/cordtui/ctl.sock`，父目录权限 `0750`，套接字权限 `0660`。组成员可控制路由并访问订阅，须按管理权限授权。
- 内核套接字位于状态目录的私有子目录中，目录权限 `0700`，套接字权限 `0600`。握手材料通过子进程标准输入传递。
- 配置与状态目录默认为 `/etc/cordtui`、`/var/lib/cordtui`。运行配置、订阅副本和备份可能包含凭据，禁止随缺陷报告公开。
