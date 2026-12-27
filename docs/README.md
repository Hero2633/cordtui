# cordtui 文档

[中文首页](../README.md) · [English](../README.en.md) · [版本记录](../CHANGELOG.md) · [开发进度](roadmap.md)

本目录描述 v0.1.3 的行为。使用其他版本时，请在对应 Git 标签下查阅文档。客户端与守护进程随同一个版本发布，Concord 有独立的版本号。

## 使用与运维

| 任务 | 入口 |
| --- | --- |
| 安装、导入第一份配置、确认流量路径 | [自动安装](user-guide.md#自动安装) · [手动下载 Release 包](user-guide.md#manual-install) · [第一次使用](user-guide.md#第一次使用) |
| 查找页面操作、弹窗、命令面板与鼠标行为 | [快捷键参考](keybindings.md) |
| 在脚本中管理配置、查询状态、设置代理 | [命令行、环境变量与路径](cli.md) |
| 从多个订阅更新本地 YAML 的节点 | [同步步骤](user-guide.md#node-sync) · [图示与示例](design/node-sync.md) |
| 备份、升级、核对恢复结果 | [升级与恢复](user-guide.md#upgrade) · [持久化矩阵](persistence.md) · [v0.1.3 升级与回退实测](design/vm-checks.md#upgrade-013) |
| 核实最新正式内核以及已验证的组合 | [兼容性矩阵](compatibility.md) |
| 处理连接失败、保存超时和外部集合加载问题 | [故障排查](user-guide.md#troubleshooting) |

## 开发与维护

首次贡献可从[本地构建与离线预览](../CONTRIBUTING.md)开始。按[实现索引](implementation.md)定位入口、状态和测试，改动前核对[模块边界](architecture.md)。

| 主题 | 参考 |
| --- | --- |
| 进程关系、权限、数据流、配置事务 | [架构](architecture.md) · [配置与存储](persistence.md) |
| 客户端控制协议与 Concord 原生 IPC | [接口契约和兼容策略](concord-protocol.md) |
| 本地节点同步、并发和回滚 | [同步模型](node-sync.md) |
| 正式版检查、升级事务、发布验证 | [版本管理](version-management.md) · [关于页验收](design/updates.md) · [发布维护](../CONTRIBUTING.md#发布维护) |
| 交互设计、终端适配与性能测量 | [设计索引](design/README.md) · [验收方法](design/acceptance.md) |
| 已交付功能、外部依赖与待验证项目 | [功能范围](flclash-parity-gaps.md) · [路线图](roadmap.md) · [实机验证](design/vm-checks.md) |

公开反馈请提供程序版本、最小复现步骤和脱敏样例。订阅、配置正文、备份、节点名称、地址和完整日志可能包含凭据或访问记录。
