# 命令行参考

[文档索引](README.md) · [用户指南](user-guide.md) · [升级与恢复](user-guide.md#upgrade)

`cordtui` 不带子命令时启动全屏界面，需要交互终端。`cordtui --help` 和 `cordtui <子命令> --help` 显示当前版本支持的选项。下文的尖括号表示必填参数，方括号表示可选参数。

## 状态与路由

| 命令 | 作用 |
| --- | --- |
| `cordtui --version`、`cordd --version` | 查询已安装的客户端、守护进程版本 |
| `cordtui status [--json]` | 通过控制套接字读取内核版本、模式、TUN 状态、连接和策略组 |
| `cordtui mode <mode>` | 切换代理模式，可选 `rule`、`global`、`direct` |
| `cordtui switch <group> <proxy>` | 选择组内节点。含空格的名称要加引号 |
| `cordtui tun <state>` | 使用 `on` 或 `off` 开关 TUN。远程操作前先核对管理路由 |

`status --json` 的 `version` 为内核上报的版本。`daemon_version` 为运行中的守护进程版本，旧守护进程可能返回空值。`core_release` 仅在本机安装记录与运行文件相符时可用。`restart_required` 表示已检测到程序变更，`using_fallback` 表示保底配置，需结合 `has_active_profile` 核对。

`status` 的输出可能包含真实节点名称。脚本读取 `--json` 时应检查退出码，避免将完整响应写入共享日志。

## 当前会话与系统代理

在需要使用代理的 shell 中执行以下命令。可先单独运行 `cordtui proxy-env` 检查将要设置的环境变量。

```sh
eval "$(cordtui proxy-env)"
```

运行 `eval "$(cordtui proxy-env --unset)"` 可清除这些变量。需要指定端口时使用 `cordtui proxy-env --port <port>`。

| 命令 | 作用范围 |
| --- | --- |
| `cordtui sysproxy status [--json]` | 查看系统代理和 shell 钩子状态 |
| `sudo cordtui sysproxy on [--port <port>]` | 为登录 shell 和 APT 写入代理设置。省略端口时读取当前混合端口 |
| `sudo cordtui sysproxy off` | 移除生成的代理设置 |
| `cordtui sysproxy install-hook`、`cordtui sysproxy uninstall-hook` | 添加或移除当前用户 `.bashrc` 中的 Bash 提示符同步钩子 |

系统代理记录启用时的端口。更改混合端口后，重新执行 `sudo cordtui sysproxy on`。使用独立端口时请继续显式传入 `--port`。环境变量仅对读取它们的应用生效。

## 配置与订阅

以下子命令均以 `cordtui profile` 开头。ID 由 `list` 返回。订阅链接出现在命令行时可能进入 shell 历史和进程列表，含凭据的订阅建议在 TUI 内导入。

| 子命令 | 操作 |
| --- | --- |
| `list` | 列出配置及激活状态 |
| `import-file <name> <path>` | 导入守护进程可读的本地 YAML，建议使用绝对路径 |
| `import-url <name> <url>` | 导入远程订阅，建议使用 HTTPS |
| `validate <id>` | 合并覆写，调用 `concord -t` 检查并显示告警 |
| `activate <id>` | 校验、保存并应用所选配置 |
| `update [id] [--reload]` | 更新指定或全部远程订阅。激活配置更新时自动重载，可用 `--reload` 强制重载 |
| `reload [id]` | 重建并加载指定配置，省略 ID 时使用当前配置 |
| `delete <id> [--unlink]` | 删除配置和托管副本。删除被引用的来源时，核对影响后加 `--unlink` 解除依赖，已有本地节点保留 |

## 程序管理

| 命令 | 行为 |
| --- | --- |
| `sudo cordtui upgrade` | 更新客户端、守护进程和 Concord，默认查询最新正式版 |
| `sudo cordtui upgrade --cordtui-only` | 仅升级 `cordtui` 和 `cordd` 到最新正式版。可通过 `--version <tag>` 指定版本 |
| `sudo cordtui upgrade --concord-only` | 仅升级内核。可通过 `--concord-version <tag>` 指定内核版本 |
| `sudo cordtui uninstall --dry-run` | 查看卸载范围 |
| `sudo cordtui uninstall` | 卸载服务、程序及代理设置，保留配置和订阅数据。`--keep-concord` 可保留内核 |

升级可加 `--dry-run` 预览计划，或加 `--skip-restart` 延后重启。同版配套程序齐全时跳过，版本不一致可指定标签修复。为内核指定带构建号的标签时直接写 `v0.1.1+3`，程序处理 URL 编码。

- 自动选版跳过本地较新的程序、无法确认构建号的内核和未通过[兼容验证](compatibility.md)的官方组合。手动指定标签可用于受控回退。
- `[PENDING]` 表示仍有运行或转发状态需要核对。停止的服务不会自动启动。跳过重启后，重新执行同版升级也不会重启服务。检查 `cordtui status --json` 中的 `restart_required`。
- 锁冲突、校验失败、切换或健康复验失败均返回非零退出码。发现未完成的事务时先恢复，恢复完成后也返回非零退出码，本次不继续安装。保留恢复文件并按[故障恢复说明](user-guide.md#故障恢复与卸载)处理。

卸载的 `--purge` 选项会删除配置、订阅数据和执行用户的日志目录，并尝试移除服务账号及组，`--yes` 跳过确认。操作前请阅读[备份与恢复步骤](user-guide.md#upgrade)。

## 客户端配置

同一选项优先使用命令行参数，其次是环境变量、`app.toml` 和内置默认值。未显式指定配置时，先查找 `$XDG_CONFIG_HOME/cordtui/app.toml`（默认 `$HOME/.config/cordtui/app.toml`），再查找 `/etc/cordtui/app.toml`。两者都不存在时使用默认值。显式指定的路径必须存在。

| 选项 | 环境变量 | 作用 |
| --- | --- | --- |
| `-c`、`--config` | `CORDTUI_CONFIG` | 指定 `app.toml` |
| `--socket` | `CORDTUI_SOCKET` | 连接 `cordd`，默认 `/run/cordtui/ctl.sock` |
| `--concord-bin` | `CORDTUI_CONCORD_BIN` | 指定升级时的内核程序 |
| `--no-mouse` | `CORDTUI_MOUSE_ENABLED` | 参数禁用鼠标捕获，便于终端选取文本 |
| `--log-file`、`--log-level` | `CORDTUI_LOG_FILE`、`CORDTUI_LOG_LEVEL` | 交互客户端日志位置与级别 |

语言可用 `CORDTUI_LANGUAGE` 选择。用户偏好文件 `$XDG_CONFIG_HOME/cordtui/preferences.toml` 优先于 `app.toml` 的 `[ui.preferences]`。偏好包含策略组名称，分享前请脱敏。

## 守护进程

[系统服务单元](../packaging/systemd/cordd.service)以 `cordtui` 用户运行。服务已启动时，避免另起进程共用配置目录或套接字。下表列出默认路径，实际部署以服务单元和参数为准。

| 参数 | 环境变量 | 默认值 / 说明 |
| :--- | :--- | :--- |
| `--config-dir <PATH>` | `CORDD_CONFIG_DIR` | `/etc/cordtui`（含 `profiles.json`、`overrides.yaml`、`active.yaml`） |
| `--state-dir <PATH>` | `CORDD_STATE_DIR` | `/var/lib/cordtui`（含 `sources/`、`traffic_ledger.json`、`cordd-settings.json`、`last_apply.json`、`ipc/`） |
| `--socket <PATH>` | `CORDD_SOCKET` | `/run/cordtui/ctl.sock` |
| `--core-socket <PATH>` | `CORDD_CORE_SOCKET` | `<state_dir>/ipc/core.sock` |
| `--concord-bin <PATH>` | `CORDD_CONCORD_BIN` | `concord` |
| `--update-interval-secs <N>` | `CORDD_UPDATE_INTERVAL_SECS` | `0`（仅首次无 `cordd-settings.json` 时作为初始默认值） |
| `--log-level <LEVEL>` | `CORDD_LOG_LEVEL` | `info` |

`cordtui` 组成员可访问控制套接字和敏感配置。不要向无关用户授权或将套接字开放给所有人。存储格式、写入时机和恢复策略见[持久化矩阵](persistence.md)。
