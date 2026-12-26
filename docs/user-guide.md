# cordtui 用户使用手册

本手册面向在无头 Linux Server 上安装、使用、排查与卸载 `cordtui` 的用户。所有命令均可直接复制执行（请按实际环境替换 `<placeholder>` 占位符）。

---

## 终端显示与资源状态

设置 `NO_COLOR=1` 或 `TERM=dumb` 时使用终端默认色。256 色终端未声明 TrueColor 时使用索引色。外部集合导入后会补查一次，下载较慢可按 `r` 刷新。当前 Concord 原生接口只读规则列表，不支持逐条开关。Age 私钥可保存，尚未接入加密订阅解密。

## 目录

1. [简介与运行前提](#1-简介与运行前提)
2. [安装与快速开始](#2-安装与快速开始)
3. [交互式 TUI 使用指南](#3-交互式-tui-使用指南)
4. [非交互 CLI 子命令参考](#4-非交互-cli-子命令参考)
5. [环境变量与路径说明](#5-环境变量与路径说明)
6. [常见问题排查（FAQ）](#6-常见问题排查faq)
7. [升级与卸载指南](#7-升级与卸载指南)

---

## 1. 简介与运行前提

`cordtui` 是一款基于 Rust（`ratatui` + `crossterm` + `tokio`）编写的终端代理控制客户端，专为无桌面环境的 Linux Server 设计。它采用**控制面与数据面分离**的单一守护进程架构：

- **数据面（上游 [Concord](https://github.com/concord-net/concord) 内核）**：由 `cordd` 以子进程方式托管，负责实际的代理转发、规则分流、TUN 虚拟网卡与 DNS 处理。
- **守护进程（`cordd.service`）**：通过私有 Unix Socket + 原生 IPC / JSON-RPC 2.0 驱动 `concord`（自动剥离外部 HTTP 控制器），提供精确内核运行时长、仪表盘 `ON`/`OFF` 核心启停、`dns.watch` 全流量实时 DNS 流、24h 持久化流量账本、Tailscale、MITM 与内置订阅定时更新。
- **终端客户端（`cordtui`）**：经 `/run/cordtui/ctl.sock`（权限 `0660`，属组 `cordtui`）连接 `cordd`；按 `q` / `Ctrl+C` 退出 `cordtui` 或断开 SSH 会话，**不会**影响后台 `cordd` 与代理转发。

### 运行前提

- Linux 系统（`x86_64` / `aarch64`），使用 `systemd` 作为 PID 1。
- 首次安装需使用 `root` / `sudo` 执行 `scripts/install.sh`；非 root 用户在重新登录后可直接运行 `cordtui`（安装脚本会自动将 `$SUDO_USER` 加入 `cordtui` 组）。
- 交互式 TUI 需要真实终端 TTY（推荐支持 UTF-8 与 256 色/真彩色的 SSH 或 tmux 会话）；非交互 CLI 子命令可在脚本与管道中直接运行。

---

## 2. 安装与快速开始

### 2.1 一条命令安装（零配置）

仓库提供幂等安装脚本 [scripts/install.sh](../scripts/install.sh)，执行后会自动完成：
1. 检查 root 权限、`systemd` 与 CPU 架构（`x86_64` / `aarch64`）；
2. 下载并校验上游 `concord` 内核（`SHA256SUMS`），自动兼容新旧 glibc 环境（必要时拉取独立 Alpine v3.21 musl 运行库，零系统库污染）；
3. 安装 `cordtui` 与 `cordd` 到 `/usr/local/bin/`；
4. 创建低权限系统用户/组 `cordtui` 与目录 `/etc/cordtui`、`/var/lib/cordtui`（`2770`）；
5. 若通过 `sudo` 运行，自动将 `$SUDO_USER` 加入 `cordtui` 组；
6. 安装并立即执行 `systemctl enable --now cordd.service`。

```bash
# 在线一键安装
curl -fsSL https://raw.githubusercontent.com/Hero2633/cordtui/main/scripts/install.sh | sudo bash

# 在已克隆仓库本地从源码构建安装
sudo ./scripts/install.sh --from-source

# 仅演练计划（不修改系统文件，无需 root）
./scripts/install.sh --dry-run
```

#### 安装脚本参数速查

| 参数 | 说明 |
| :--- | :--- |
| `--cordtui-version <tag>` | 指定 `cordtui` Release 版本号（默认最新 Release；可用 `CORDTUI_REPO` 覆盖仓库） |
| `--concord-version <tag>` | 指定 `concord` Release 版本号（默认最新 Release；可用 `CONCORD_REPO` 覆盖仓库） |
| `--cordtui-bin <path>` | 直接安装本地已有 `cordtui` 二进制（离线或未发版环境） |
| `--cordd-bin <path>` | 直接安装本地已有 `cordd` 二进制（同目录存在 `cordd` 时可自动识别） |
| `--from-source` | 在本地仓库执行 `cargo build --release -p cordtui-app -p cordtui-cordd` 构建安装 |
| `--skip-concord` | 跳过上游 `concord` 内核安装 |
| `--skip-systemd` | 跳过 `cordd.service` 安装与启动 |
| `--dry-run` | 演练模式，仅打印将执行的操作，不修改系统文件 |

> **非 root 用户说明**：若使用普通用户加 `sudo` 执行安装，脚本会自动将该用户加入 `cordtui` 组；请**重新登录 SSH（或执行 `newgrp cordtui`）** 后再直接运行 `cordtui`。`root` 用户安装后可立即使用。

### 2.2 开始使用（3 步）

安装完成后**无需编辑任何配置文件**，也不需要提前通过命令行导入订阅：

```bash
cordtui
```

1. 在仪表盘按 `a` 或点击「导入订阅」，填写名称，按 `Tab` 输入 URL 或本地 YAML 路径。导入后进入配置列表并选中新条目。核对后按 `Enter` 或点击该行的「启用」。已有订阅时按 `3` 管理配置。
2. **设置自动更新间隔（可选）**：按 `6` 进入「工具」→「设置」→「备份与恢复」，调整「订阅自动更新间隔」（`关闭 / 6h / 12h / 24h / 自定义(0..720h)`）；由 `cordd` 内置调度并持久化保存至 `<state_dir>/cordd-settings.json`。
3. **日常代理控制**：在「仪表盘」切换规则/全局/直连模式、系统代理或 TUN（远程 SSH 服务器建议先使用 `mixed-port` 或系统代理，确认路由排除后再开 TUN）。

### 2.3 手动构建与 `musl` 静态编译（进阶参考）

需要 Rust 工具链（`rust-version >= 1.85`，Rust Edition 2024）：

```bash
git clone https://github.com/Hero2633/cordtui.git
cd cordtui

# 本机 release 构建
cargo build --release -p cordtui-app -p cordtui-cordd

# 或跨发行版静态构建（零宿主机 glibc / OpenSSL 依赖）
rustup target add x86_64-unknown-linux-musl
cargo build --release -p cordtui-app -p cordtui-cordd --target x86_64-unknown-linux-musl
```

---

## 3. 交互式 TUI 使用指南

直接执行 `cordtui` 即可启动全屏界面；如需禁用鼠标捕获方便终端划词复制，可附加 `--no-mouse`。

### 3.1 6 个主页面说明

默认 Obsidian。100 列及以上显示侧栏，小于 100 列自动改用顶部导航。建议至少 80×24。60×20 支持紧凑操作。见[两种尺寸的终端实拍](design/obsidian.md)。

出口 IP 和旗帜来自同一次查询。规则模式下，探测网站和其他网站可能走不同出口。“兜底”显示未命中前序规则时的出站策略，浏览策略组不会改变这行。按 `i` 可跳过缓存立即重测。按 `f` 或点击旗帜可在本次会话改用两位地区码，适用于不能组合显示国旗的字体。探测失败时可点击出口 IP 重试。

**查找短连接**。仪表盘的实时连接只统计当前活跃项。没有活跃项时，下方会标注并展示最近已关闭的连接。点击“最近请求”再点击列表，可在请求页筛选和查看详情。有长连接时也可按 `b` 或点击“历史”固定查看关闭记录，再次操作恢复实时列表。历史视图禁用断开操作，分流与主机排行也切到历史数据。

守护进程在内存中保留最近 64 条关闭记录，重新打开客户端仍能查看，重启守护进程后重新积累。尚无关闭记录时，“最近请求”显示观察到的活跃项。“域名连接”统计带主机名或 MITM 标记的连接，HTTP 页签只展示实际捕获的交换记录。

| 编号与页面 | 功能概览 | 专属高频操作 |
| :--- | :--- | :--- |
| **`1` 仪表盘（Dashboard）** | 运行状态、精确内核运行时长、右侧 `ON`/`OFF` 核心启停按钮、出口 IP/归属组织、Braille 实时波形、出站模式/系统代理/TUN 开关、内网 IP/Allow LAN、服务延迟列表、内存占用、3 胶囊（连接/请求/DNS）与策略组快捷卡 | `T`/`Space` 切换 TUN；`L` 切换 Allow LAN；`p` 刷新探针；`m` 切换模式；点击右侧 `ON`/`OFF` 热启停核心引擎 |
| **`2` 代理（Proxies）** | 顶部横向策略组胶囊 + 多列节点卡片网格，支持实时搜索、定位当前节点与并发延迟测速 | `[`/`]` 切策略组；`Enter` 或**单击节点卡**直接切换；`L` 定位；`t`/`T` 单节点/整组并发测速；`u` 取消固定；`s` 排序；`/` 过滤 |
| **`3` 配置（Profiles）** | 单列订阅列表，展示当前激活标记、更新时间与流量/到期进度条 | `a` 导入新订阅；`Enter` 、双击或点击「启用」激活（合并 → `concord -t` → 落盘 → 热重载）；`u`/`U` 更新选中/全部订阅；本地配置按 `n` 管理关联；`v` 校验告警；`d` 删除 |
| **`4` 请求（Requests）** | 双栏分析台：左栏「连接 / HTTP / DNS」页签（实时连接流与 `dns.watch` 全流量实时 DNS 流）；右栏抓包概览、实时吞吐、分流质量与热点主机 | `h`/`l`（或 `←`/`→`）切页签；`b` 固定或退出历史视图；`n` 主动 DNS 查询；`x`/`X` 断开选中/全部连接；`s` 排序；`Space` 暂停；`/` 过滤 |
| **`5` 流量统计（Traffic）** | 日/周/月维度切换、上下行总量占比、堆叠柱图以及「应用 / 域名 / 节点」三榜明细（`24h 持久化` 账本，跨重启恢复） | `v` 切换周期；`[`/`]` 前后翻页；点击明细按钮查看完整榜单 |
| **`6` 工具（Tools）** | 分组主菜单 + 二级子页：**资源**（规则与 Providers）、**核心 → 网络 / DNS / 日志 / Tailscale**、**MITM**、**设置**（中英双语、订阅自动更新间隔、主题、快捷键、路径） | `Enter`/`Space` 进入子页或开关项；日志页 `Space` 暂停、`f` 切级别、`c` 清屏；Tailscale 页切换/清除 Exit Node；MITM 页开关抓包/生成 CA |

代理页会自动记住排序（`s`）、分组或列表（`v`）、密度（`d`）、卡片大小（`c`）、隐藏超时（`H`），以及上次浏览的策略组和折叠的组。鼠标和键盘操作都会保存。重新打开后按 `2` 即可继续浏览。订阅更新后按组名匹配，找不到时显示第一组。恢复界面不会切换生效节点或重新测速。搜索词只在本次会话中使用。

在列表视图按 `Home` / `End` 跳到当前组首尾。按 `Enter` 可展开已折叠的组，再次确认才切换节点。若测速或连接更新恰好改变了行顺序，界面会提示核对新选中项。

选中节点时 `▸` 标示焦点，`✓` 标示已生效的节点。单击延迟数字只测速，单击卡片主体切换节点。

[延迟高亮示例](design/proxy-delay.png)中，1～99 ms 为绿色，100～149 ms 为蓝色，150～400 ms 为琥珀色，超过 400 ms 或超时为红色。灰色 `--` 表示暂无结果。

按 `6` 打开工具，首次进入时「常规」位于首行。再次按 `6` 从工具子页返回菜单。单行输入框超宽后显示输入末尾，按 Ctrl+U 清空。订阅 URL 在编辑时可见，切换到其他字段后隐藏路径与查询参数。常规等覆写表单中，「确认修改」暂存单项，按 `s` 保存并热重载。按 `r` 恢复所选项为跟随订阅，再保存。直接编辑 YAML 用 `Ctrl+S` 校验并保存。其他终端修改同一份覆写时，保存会提示冲突并保留草稿。在表单中按 `R` 或点击“放弃未保存修改”并确认，可重新载入。

### 哪些操作会随重启恢复

尚未激活有效订阅时，请先导入并激活，或在工具中保存覆写供下次使用。内置保底配置不转发流量。激活后，模式、TUN 和网络快捷开关会覆盖后续订阅的同名设置。手动选组和固定按订阅保存。自动选出的最佳节点会随健康检查更新。界面语言、地区码、主题、快捷键和代理视图按当前用户保存。内核热停只对本次运行有效。

从 v0.1.0 升级时，请先在本机记录运行中的模式、TUN 开关和手动选择。配套升级 `cordd` 与 `cordtui` 后，核对并重新设置旧版从未落盘的差异。重启后可用 `cordtui status` 在本机核对。避免公开输出中的组名。完整的[持久化矩阵、失败恢复与实测](persistence.md)列出了每项的存储位置。

### 3.2 全局快捷键与命令面板

- `1`~`6` 直达主页面，`Tab` / `Shift+Tab` 循环切换；
- `Ctrl+P` 或 `:` 打开命令面板。输入名称或设置键名，按 `Tab` 或点击分类缩小范围。方向键或滚轮移动焦点，`Enter` 或单击打开，`Ctrl+U` 清空。
- 试试 `tun.auto-route`、`dns.nameserver` 或订阅名称。节点和订阅先定位，再按 `Enter` 应用。诸如 `mode rule` 的命令直接执行。面板保留本次会话最近五项，退出后清空。见[图示](design/search.md)。
- `?` 打开/关闭帮助浮层；`r` 刷新当前页；`m` 切换代理模式；`/` 过滤；`Esc` 逐级关闭弹窗/返回菜单；`q` / `Ctrl+C` 退出（不影响后台 `cordd`）。
- 鼠标左键单击与滚轮均与键盘操作完全对等；弹窗遮罩点击等价于 `Esc`。完整规范见 [docs/keybindings.md](keybindings.md)。

---

## 4. 非交互 CLI 子命令参考

所有子命令不进入全屏 TUI，适合脚本与自动化运维。

### 4.1 全局选项（`cordtui`）

| 参数 | 环境变量 | 默认值 / 说明 |
| :--- | :--- | :--- |
| `-c` / `--config <PATH>` | `CORDTUI_CONFIG` | 可选的 `app.toml` 路径（不存在时直接以零配置默认值运行） |
| `--socket <PATH>` | `CORDTUI_SOCKET` | 控制面 Unix Socket，默认 `/run/cordtui/ctl.sock` |
| `--concord-bin <PATH>` | `CORDTUI_CONCORD_BIN` | `concord` 可执行文件路径（供 `upgrade` 使用） |
| `--log-file <PATH>` | `CORDTUI_LOG_FILE` | 交互式 TUI 客户端日志路径 |
| `--log-level <LEVEL>` | `CORDTUI_LOG_LEVEL` | 客户端日志级别 |
| `--no-mouse` | — | 禁用终端鼠标捕获 |

### 4.2 代理控制与状态

```bash
# 查看状态（支持 --json）
cordtui status
cordtui status --json

# 切换代理模式
cordtui mode rule     # rule | global | direct

# 切换策略组节点
cordtui switch "PROXY" "HK-01"

# 控制 TUN 虚拟网卡
cordtui tun on
cordtui tun off
```

### 4.3 `sysproxy` & `proxy-env` — 无头 Linux 系统代理

```bash
cordtui sysproxy status --json
sudo cordtui sysproxy on            # 可附加 --port 7890
sudo cordtui sysproxy off

# 在当前 Shell 会话临时启用或取消代理环境变量
eval "$(cordtui proxy-env)"
eval "$(cordtui proxy-env --unset)"
```

> 环境变量模式适用于新开 Bash 会话（`install.sh` 已安装 `/etc/profile.d/cordtui-proxy-hook.sh` 动态同步钩子）与 APT；已运行的非 Shell 后台进程如需透明接管请开启 `TUN`。

### 4.4 `profile` — 多订阅与配置管理

#### 从已导入的订阅维护本地节点

如果你自己维护分组、DNS 与规则，可以只同步本地 YAML 的静态节点。先备份，配套升级到 v0.1.1 或更新版本，先更新 `cordd`。旧服务保存索引时可能丢掉新版关联信息。

1. 导入一份本地 YAML 和需要的远程订阅。在配置页选择本地条目，按 `n` 或点击「节点同步」。也可在 Ctrl+P 搜索 `profile node-sync`。
2. 用空格勾选来源，`K`、`J` 调整顺序。鼠标点方框切换，点已选名称后用上移或下移排序。按 Enter 预览。仅为未关联的节点建议完全同名的来源，大小写、空格和表情符号都参与匹配。后选来源优先，同一来源取最后一个同名项。重复的本地名称需要先改名。
3. 在预览中按 Enter 给一行选择来源和上游节点，`d` 取消建议，`/` 可搜索。按 `s` 核对更改，检查将解除的关联，再按 `y` 保存。首次启用立即从来源缓存同步。Esc 可退出搜索、返回或取消预览。
4. 上游订阅更新成功后，守护进程根据固定的来源和原名更新本地托管副本。断开 SSH 后仍生效。在配置页对远程条目按 `u` 或 `U` 可重新下载。同步弹窗内的 `u`、`U` 只读取已有缓存。

**同名也可能更换实际线路。** 同步会替换整条上游定义并恢复本地名。只处理静态 `proxies`，不展开 Provider，不递归补充依赖，不写回最初导入的文件。新节点不会自动加入。下载失败保留旧缓存。下载成功但名称消失时保留本地节点，管理页显示「缺失」。此时激活配置的代理卡片和列表显示「超时」，按 H 也会隐藏它，即使旧线路实测仍可用。可等待同名回归、手动改绑或解除。

- `p` 切换总暂停，空格切换单个关联。恢复后立即检查重新启用的关联。暂停状态随配置保存。
- `U` 同步全部可越过总暂停，仍跳过单独暂停的节点。`u` 明确同步当前节点一次，允许越过两级暂停。两者均不改开关。
- `a` 管理来源，`d` 解除当前关联。解除和删除来源都保留已有本地参数。重新导入同名订阅不会重新关联。
- 多端并发时服务会拒绝已过期的编辑。按 `r` 确认放弃草稿后重新预览。失败时核对别名、上游依赖与校验报告。可查看[实机图示](design/node-sync.md)及[存储边界](persistence.md)。

#### 管理命令

| 子命令 | 说明与示例 |
| :--- | :--- |
| `profile list` | 列出所有订阅及激活状态 |
| `profile import-url <NAME> <URL>` | 导入远端 HTTP/HTTPS 订阅 |
| `profile import-file <NAME> <PATH>` | 导入本地 YAML 文件 |
| `profile validate <ID>` | 合并覆写后执行 `concord -t` 预校验并打印告警 |
| `profile activate <ID>` | 校验、落盘并热重载指定配置 |
| `profile update [ID] [--reload]` | 更新指定或全部远端订阅（当前激活配置更新后自动热重载） |
| `profile reload [ID]` | 重新合并覆写、校验并热重载 |
| `profile delete <ID> [--unlink]` | 删除指定配置及托管副本。被引用的来源先显示受影响的本地配置和数量，核对后加 `--unlink` 明确解除这些关联 |

### 4.5 `cordd` 守护进程常用参数

`cordd` 通常由 `packaging/systemd/cordd.service` 自动托管运行（固定系统级默认值，无 XDG 回退）：

| 参数 | 环境变量 | 默认值 / 说明 |
| :--- | :--- | :--- |
| `--config-dir <PATH>` | `CORDD_CONFIG_DIR` | `/etc/cordtui`（含 `profiles.json`、`overrides.yaml`、`active.yaml`） |
| `--state-dir <PATH>` | `CORDD_STATE_DIR` | `/var/lib/cordtui`（含 `sources/`、`traffic_ledger.json`、`cordd-settings.json`、`last_apply.json`、`ipc/`） |
| `--socket <PATH>` | `CORDD_SOCKET` | `/run/cordtui/ctl.sock` |
| `--core-socket <PATH>` | `CORDD_CORE_SOCKET` | `<state_dir>/ipc/core.sock` |
| `--concord-bin <PATH>` | `CORDD_CONCORD_BIN` | `concord` |
| `--update-interval-secs <N>` | `CORDD_UPDATE_INTERVAL_SECS` | `0`（仅首次无 `cordd-settings.json` 时作为初始默认值） |
| `--log-level <LEVEL>` | `CORDD_LOG_LEVEL` | `info` |

---

## 5. 环境变量与路径说明

- **默认系统路径**：
  - 可执行文件：`/usr/local/bin/{cordtui,cordd,concord}`
  - 配置目录：`/etc/cordtui`（`cordtui:cordtui`，`2770`）
  - 状态目录：`/var/lib/cordtui`（`cordtui:cordtui`，`2770`，含 `sources/`、`ipc/core.sock`、`runtime/active.yaml`、`traffic_ledger.json`、`cordd-settings.json`、`last_apply.json`）
  - 控制 Socket：`/run/cordtui/ctl.sock`（`0660`，属组 `cordtui`）
  - TUI 客户端日志：`$XDG_STATE_HOME/cordtui/cordtui.log`（回退 `$HOME/.local/state/cordtui/cordtui.log`，权限 `0600`）
- **常用覆盖参数 / 环境变量**：`--socket` / `CORDTUI_SOCKET`、`--log-file` / `CORDTUI_LOG_FILE`、`--log-level` / `CORDTUI_LOG_LEVEL`、`--no-mouse` / `CORDTUI_MOUSE_ENABLED`。

---

## 6. 常见问题排查（FAQ）

### Q1：连接 `/run/cordtui/ctl.sock` 失败（权限被拒绝或连接被拒绝）

请按以下顺序排查：
1. **检查 `cordd.service` 是否正在运行**：
   ```bash
   sudo systemctl status cordd.service
   sudo journalctl -u cordd.service -n 50 --no-pager
   ```
   若服务未启动或异常退出，根据日志修复后执行 `sudo systemctl restart cordd.service`。
2. **检查 Socket 文件与权限**：
   ```bash
   ls -l /run/cordtui/ctl.sock
   ```
   正常应为 `srw-rw----`（`0660`），属主属组为 `cordtui:cordtui`。
3. **检查当前用户是否已加入 `cordtui` 组**：
   ```bash
   id
   ```
   若输出中不包含 `cordtui` 组：
   ```bash
   sudo usermod -aG cordtui "$USER"
   # 重新登录 SSH 或执行以下命令使组权限在当前会话生效
   newgrp cordtui
   ```
   `root` 用户可直接运行 `cordtui`，无需加入属组。

### Q2：直接运行 `cordtui` 报错需要 TTY

- 自动化脚本、Cron 或管道中请使用非交互子命令（如 `cordtui status --json`）。
- 通过 SSH 远程直接启动 TUI 时请加 `-t` 分配伪终端：`ssh -t user@server cordtui`。

### Q3：`concord -t` 校验失败或出现告警（warnings）

- 确认 `/usr/local/bin/concord` 存在且可执行。
- 运行 `cordtui profile validate <profile-id>` 查看结构化错误原因；常见原因包括订阅链接返回 HTML 错误页或 `overrides.yaml` 缩进错误。
- 手动核验最终文件：`sudo -u cordtui concord -t -c /etc/cordtui/active.yaml`。

### Q4：TUI 界面异常时如何查看调试日志？

```bash
cordtui --log-level debug --log-file /tmp/cordtui-debug.log
tail -f /tmp/cordtui-debug.log
```

排查完毕后请及时删除临时日志文件。

### Q5：远程 SSH 服务器开启 TUN 后会不会断联？

- 若内核路由接管默认路由且未排除 SSH 管理流量，可能导致断联。
- 建议仅需本机程序代理时保持 `tun.enable: false` 并使用 `mixed-port` 或 `cordtui sysproxy on`；确需开启 TUN 时先配置 `tun.route-exclude-address` 或准备好云厂商 VNC 应急入口。

---

## 7. 升级与卸载指南

### 7.1 一键升级（`cordtui upgrade`）

```bash
sudo cordtui upgrade                   # 同时升级 cordtui、cordd 与上游 concord
sudo cordtui upgrade --cordtui-only    # 仅升级 cordtui（及发行包内的 cordd）
sudo cordtui upgrade --concord-only    # 仅升级上游 concord
sudo cordtui upgrade --skip-restart    # 升级后不自动重启活跃的 cordd.service
sudo cordtui upgrade --dry-run         # 演练升级计划，不修改系统文件
```

支持选项：`--version`、`--concord-version`、`--cordtui-only`、`--concord-only`、`--concord-bin`、`--repo`、`--concord-repo`、`--skip-restart`、`--dry-run`。

### 7.2 一键卸载（`cordtui uninstall`）

```bash
# 安全卸载（停止并移除 cordd.service、二进制与代理文件，保留配置与订阅数据）
sudo cordtui uninstall

# 彻底卸载（同时清理 /etc/cordtui、/var/lib/cordtui 与 cordtui 系统用户；非交互需加 --yes / -y）
sudo cordtui uninstall --purge

# 仅卸载客户端与守护进程，保留上游 concord 内核
sudo cordtui uninstall --keep-concord
```

支持选项：`--purge`、`--keep-concord`、`-y` / `--yes`、`--dry-run`。

### 7.3 手动卸载参考

```bash
sudo systemctl disable --now cordd.service
sudo rm -f /etc/systemd/system/cordd.service
sudo systemctl daemon-reload
sudo systemctl reset-failed
sudo rm -f /usr/local/bin/cordtui /usr/local/bin/cordd /usr/local/bin/concord
sudo rm -f /etc/profile.d/cordtui-proxy-hook.sh /etc/profile.d/cordtui-proxy.sh
sudo rm -rf /etc/cordtui /var/lib/cordtui
sudo userdel cordtui 2>/dev/null || true
sudo groupdel cordtui 2>/dev/null || true
```

### 添加外部集合与导出日志

在「工具 → 资源 → Providers」按 `i` 粘贴 YAML，或按 `a` 从规则集模板开始。可一次添加多个命名集合。例如下面的片段定义一个内联域名集合。

```yaml
rule-providers:
  sample:
    type: inline
    behavior: domain
    payload:
      - example.com
```

按 `Ctrl+S` 保存。导入限 64 KiB，仅接受 `proxy-providers` 和 `rule-providers`，拒绝与已有覆写重名的集合。文件型集合使用相对于内核状态目录的路径，如 `./rules/sample.yaml`。内联集合不出现在内核外部集合列表中，可在配置预览中核对。导入完成后请查看重载结果，尚未激活订阅时会在下次激活时应用。定义集合后还需在规则或代理组中引用它。

Geo 自动更新默认关闭，启用后每 10 分钟检查各文件是否到期，默认间隔 24 小时。日志页按 `e` 将匹配的缓冲记录导出至客户端新文件，权限为 `0600`。日志可能包含访问地址和连接信息，分享前请脱敏。

## 常规、主题与快捷键

按 `6` 打开工具，选中「设置」分组里的「常规」，或在命令面板输入 `general`。用方向键选择字段，Enter 编辑，`r` 清除单项覆写，`s` 保存并尝试重载。修改混合端口后，请同步调整使用该端口的应用。关掉证书校验会影响订阅下载的安全性，建议保留默认校验。暂停流量统计会停止记账，恢复后仅记录新增字节。

在「工具 → 主题」按 `c` 或点击选择舒适、均衡或紧凑。也可以按 `Ctrl+P` 搜索 `density`。全局密度不覆盖代理页的网格列数与卡片大小。偏好键 `density` 接受 `comfortable`（默认）、`balanced` 和 `compact`。按 `j` / `k` 或滚轮移动色板焦点，按 Enter 应用。有勾选标记的色板为当前配色。

「工具 → 主题」按 `f` 或点击切换刷新策略。也可在 Ctrl+P 搜索“刷新策略”或 `refresh mode`。低带宽 SSH 可用省资源，持续观察请求时可用流畅。选项写入用户偏好 `refresh_mode`。

| 策略 | 流量 | 连接、DNS 与日志 | 内存 |
| --- | ---: | ---: | ---: |
| 省资源 `economy` | 2 秒 | 500 毫秒 | 5 秒 |
| 均衡 `balanced`（默认） | 1 秒 | 200 毫秒 | 2 秒 |
| 流畅 `smooth` | 500 毫秒 | 100 毫秒 | 1 秒 |

表内为对应样本触发的画面合并间隔。键鼠操作立即显示最新值。若上游每秒提供一次流量，流畅档仍然只有每秒一个真实样本。没有可见变化时不会定时重绘。流量账本和日志缓冲独立于刷新策略。

「主题」提供 Obsidian、Aurora、Ember、Amber、Ocean、Jade、OLED、Light 八套色板。旧配置保留原主题名。新版保存新色板时将名称写到 `modern_theme`，为旧客户端在 `theme` 写入兼容色板（Aurora 对应 Ocean，Obsidian 和 Ember 对应 Amber）。旧版重存偏好后按旧版选择显示。切换色板沿用同一套正式布局。按 `d` 可在仪表盘的内网地址与今日流量（UTC）之间切换。「快捷键管理」支持给页面和常用命令绑定 F1 至 F12 或 Alt 加小写字母。选择操作后按 Enter，再按新键或 Delete 清除，Esc 取消。用户偏好保存在 `$XDG_CONFIG_HOME/cordtui/preferences.toml`（默认 `$HOME/.config/cordtui/preferences.toml`），优先于 `app.toml` 的 `[ui.preferences]`。代理视图的 `[proxies]` 段包含策略组名称，分享文件前请脱敏。退出客户端后只删除该段即可重置代理视图。

「关于」显示客户端及内核版本。按 `u` 使用 curl 查询 GitHub 最新正式版，仓库或发布页不可见时会提示查询失败。按 `e` 或执行命令面板的 `copyEnv` 显示当前混合端口对应的 shell 命令，供终端选取复制。不会修改父进程环境或覆盖剪贴板。

## 编辑 YAML

全局覆写、订阅扩展和资源集合使用同一编辑器。用方向键、滚轮或点击移动光标。Home 和 End 跳到行首、行末，Ctrl+Home 和 Ctrl+End 跳到文档首尾。Enter 换行，Ctrl+U 清空。星号表示有修改。Ctrl+S 发起校验与保存，错误时保留草稿。退出有改动的草稿时，按 Esc 或 Enter 继续编辑，按 `y` 才放弃。强制退出和 SSH 断线无法恢复未提交的文本。

打开原始 YAML 前，请先保存或放弃表单修改。并发编辑同一文件时，第二次提交会检查原文。若提示其他客户端已修改，先将需要的草稿内容保存在安全位置，再关闭并重新打开，按最新版重新合并修改。请勿在共享屏幕、日志或工单中展示配置正文。

## 单条配置扩展

在「配置」选择一项，按大写 `E` 编辑 YAML，Ctrl+U 清空，Ctrl+S 校验保存，返回列表后按 Enter 激活。清空并保存可移除扩展。示例保留所有节点并在兜底规则前追加一条规则。

```yaml
include: '.*'
append-rules:
  - DOMAIN,example.com,DIRECT
scripts:
  tune: |
    function main(config) {
      config["unified-delay"] = true;
      return config;
    }
bindings: [tune]
```

- `include` 和 `exclude` 是用于筛选原始节点名的正则。被筛掉的节点会从显式组成员中移除。
- `proxies` 和 `proxy-groups` 使用内核 YAML 列表格式，同名对象会被替换。通过 `dialer-proxy` 引用上游节点或组，保存时检查循环引用。
- `links` 是分享链接列表，保存后解码为自定义节点。按大写 `S` 查看已保存自定义节点的分享链接。链接、扩展和备份可能包含凭据，请勿公开。
- `prepend-rules` 插入规则头部，`append-rules` 插入首个 MATCH 或 FINAL 前。之后按 `bindings` 顺序执行脚本，最后合并全局覆写并剥离外部控制器。只应使用可信脚本。单份扩展最多 64 KiB，最多绑定 8 个脚本，每个脚本使用独立的 QuickJS 运行时，内存上限 32 MiB，执行预算 250 ms。

### 表单提交与恢复

导入、元数据、端口、备份和文件导出提交后等待回执。Esc 可离开，已提交的请求仍会继续。同一客户端需等上一请求返回才能再次提交这类表单。失败时可修改当前草稿再试。超时或断连后先重新读取配置或检查目标文件，确认是否已经写入。恢复前请核对确认框列出的覆盖范围，合并也可能覆盖同 ID 配置。

### 升级前记录运行态

从 v0.1.0 升级前，单独记录 TUN 状态和手选节点。旧版运行态可能没有写入快照，升级后核对并按需重新设置。回退旧版本前先备份，保留新版本的索引和来源副本。远程启用 TUN 前确认管理路由。

系统代理文件记录执行命令时的端口。混合端口变化后，如需跟随，请重新执行 `cordtui sysproxy on`。使用独立端口时保留 `--port` 参数。单条规则开关在当前 Concord 上不可用，需要调整分流时可使用配置扩展。保存 Age 私钥尚不能解密加密订阅。
