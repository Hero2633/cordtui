# cordtui 用户使用手册

本手册面向希望在无头 Linux Server 或个人 Linux 主机上安装、配置、日常使用及卸载 `cordtui` 的用户。所有命令均可直接复制执行（请按实际环境替换 `<placeholder>` 占位符）。

---

## 目录

1. [简介与运行前提](#1-简介与运行前提)
2. [安装指南](#2-安装指南)
3. [快速上手（两种部署模式）](#3-快速上手两种部署模式)
4. [配置文件 `app.toml` 与环境变量详解](#4-配置文件-apptoml-与环境变量详解)
5. [交互式 TUI 使用指南](#5-交互式-tui-使用指南)
6. [非交互 CLI 子命令参考](#6-非交互-cli-子命令参考)
7. [常见问题排查（FAQ）](#7-常见问题排查faq)
8. [升级与卸载指南](#8-升级与卸载指南)

---

## 1. 简介与运行前提

`cordtui` 是一款基于 Rust（`ratatui` + `crossterm` + `tokio`）编写的终端代理控制客户端，专为无桌面环境的 Linux Server 设计。它采用**控制面与数据面分离**的架构：

- **数据面（上游 [Concord](https://github.com/concord-net/concord) 内核）**：负责实际的代理转发、规则分流、TUN 虚拟网卡与 DNS 处理，在后台常驻运行（由 `systemd` 托管为路线 1 `concord.service` 或路线 2 `cordd.service`）。
- **控制面（`cordtui` / `cordd`）**：支持双后端模式无缝切换——
  - **路线 1（独立 REST 模式，默认）**：`cordtui` 直连本机 `127.0.0.1:9090` REST/WebSocket 控制接口，提供多订阅管理、覆写合并与 `concord -t` 预校验；
  - **路线 2（`cordd` 守护进程模式，推荐）**：`cordd` 通过私有 Unix Socket + 原生 IPC / JSON-RPC 2.0 托管 `concord` 子进程（剥离外部 HTTP 控制器，纯 Unix Socket `/run/cordtui/ctl.sock` 隔离），解锁精确内核运行时长、仪表盘 `ON`/`OFF` 核心启停、`dns.watch` 全流量实时 DNS 流、24h 持久化流量账本、Tailscale 与 MITM 面板。
- **随时附着、退出不断网**：按 `q` / `Ctrl+C` 退出 `cordtui`，或直接断开 SSH 会话，**不会**影响后台运行的 `concord` 内核、`cordd` 守护进程与现有代理转发。

### 运行前提

- Linux 系统（`x86_64` / `aarch64` 均可）。
- 已安装上游 `concord` 可执行文件（用于运行内核与 `concord -t` 配置预校验）。
- 交互式 TUI 模式需要真实的终端 TTY（支持 UTF-8 与 256 色/真彩色，推荐在 SSH、tmux 或现代终端模拟器中运行）；非交互 CLI 子命令可在脚本、管道和 `systemd` 定时任务中直接运行。

---

## 2. 安装指南

### 2.1 一键安装（推荐）

仓库内置了幂等、安全的生产级安装脚本 [scripts/install.sh](../scripts/install.sh)，可一次性完成以下工作：

- 自动识别 Linux CPU 架构（`x86_64` / `aarch64`）与宿主机 glibc 版本；
- 自动下载并校验上游 `concord` 内核（`SHA256SUMS`）：glibc `>= 2.39` 时优先安装 `gnu` 包并实测验证；旧 glibc 或运行校验失败时自动切换官方 `musl` 包，必要时从 Alpine v3.21 官方仓库拉取 `musl` / `libgcc` / `libstdc++` 至独立目录并生成 wrapper，**零系统库污染**；
- 自动安装 `cordtui`（优先级：`--cordtui-bin` > `--from-source` > GitHub Release 预编译包并校验 `SHA256SUMS` > 本地仓库自动回退源码构建）；
- 幂等初始化配置目录、`app.toml`（自动生成随机 `secret`，绝不覆盖已有文件）、`overrides.yaml`（默认 `tun.enable: false` 防止远程 SSH 断联）以及 `systemd` 服务单元（尚未导入订阅时不强行启动服务）。

#### 远程一键安装

```bash
# 生产级系统部署（路线 1 默认 REST 模式，安装到 /usr/local/bin、/etc/cordtui、/var/lib/cordtui 与 systemd）
curl -fsSL https://raw.githubusercontent.com/Hero2633/cordtui/main/scripts/install.sh | sudo bash

# 生产级系统部署（路线 2 cordd 原生 IPC 守护进程模式，解锁全部高级特性）
curl -fsSL https://raw.githubusercontent.com/Hero2633/cordtui/main/scripts/install.sh | sudo bash -s -- --backend daemon

# 单用户部署（无需 root，安装到 $HOME/.local/bin 与 $XDG_CONFIG_HOME/cordtui）
curl -fsSL https://raw.githubusercontent.com/Hero2633/cordtui/main/scripts/install.sh | bash -s -- --mode user
```

#### 本地仓库安装与常用选项

```bash
# 在仓库根目录执行系统级安装
sudo ./scripts/install.sh

# 先演练查看将执行的操作（不修改系统文件）
./scripts/install.sh --mode system --dry-run

# 本地从源码编译安装（适用于未发版或自定义构建环境）
sudo ./scripts/install.sh --from-source

# 直接安装本地已有二进制且跳过上游 concord 安装
./scripts/install.sh --mode user --skip-concord --cordtui-bin ./target/release/cordtui
```

#### 常用参数速查

| 参数 | 说明 |
| :--- | :--- |
| `--mode system\|user` | 指定部署模式；默认在 root/`sudo` 下为 `system`，非 root 需使用 `sudo` 或 `--mode user` |
| `--backend rest\|daemon` | 指定后端运行模式：`rest`（路线 1 独立模式，默认）或 `daemon`（路线 2 `cordd` 守护进程模式） |
| `--cordtui-version <tag>` | 指定 `cordtui` Release 版本号（默认查最新 Release；可用 `CORDTUI_REPO` 覆盖仓库） |
| `--concord-version <tag>` | 指定 `concord` Release 版本号（默认查 `concord-net/concord` 最新 Release；可用 `CONCORD_REPO` 覆盖仓库） |
| `--cordtui-bin <path>` | 直接安装本地已有 `cordtui` 二进制文件 |
| `--cordd-bin <path>` | 可选，直接安装本地已有 `cordd` 守护进程二进制文件 |
| `--from-source` | 在本地仓库执行 `cargo build --release` 构建安装 `cordtui`（及 `cordd`） |
| `--skip-concord` | 跳过上游 `concord` 内核安装 |
| `--skip-systemd` | 跳过 `systemd` unit 文件安装（仅 `system` 模式生效） |
| `--dry-run` | 演练模式，仅输出计划动作，不写入任何文件 |

> **提示**：使用一键安装完成后，可直接跳至第 3 节中对应模式的「导入订阅 → 激活配置 → 启动服务与进入 TUI」步骤。后续升级与卸载无需再下载其他脚本，直接运行 `cordtui upgrade` 与 `cordtui uninstall` 即可。

---

### 2.2 手动安装上游 `concord` 内核（进阶参考）

`cordtui` 不内置代理内核，需先安装上游 `concord` 可执行文件：

1. 前往上游 Releases 页面获取匹配当前 CPU 架构的 Linux 二进制包：
   <https://github.com/concord-net/concord/releases>
2. 解压并将可执行文件安装到 `/usr/local/bin/concord`：

```bash
# 假设已下载并解压得到 concord 二进制文件
sudo install -m 0755 ./concord /usr/local/bin/concord

# 验证安装是否成功
concord --version
```

> **旧版 glibc 系统提示**：如果在 Ubuntu 22.04、Debian 11 等 glibc 版本较旧的服务器上运行预编译二进制遇到 `GLIBC_2.xx not found` 报错，请优先下载对应架构的 **musl 静态链接版本**，或在目标同版本系统上从源码编译 `concord`。

---

### 2.3 手动从源码构建安装 `cordtui`（进阶参考）

从源码构建 `cordtui` 需要 Rust 工具链（`rust-version >= 1.85`，Rust Edition 2024）。

#### 方式一：本机源码构建安装（glibc 环境）

```bash
git clone https://github.com/<your-org-or-user>/cordtui.git
cd cordtui

# 编译 release 二进制（产物位于 target/release/cordtui 与 target/release/cordd）
cargo build --release -p cordtui-app -p cordtui-cordd

# 安装到系统 PATH
sudo install -m 0755 target/release/cordtui /usr/local/bin/cordtui
sudo install -m 0755 target/release/cordd /usr/local/bin/cordd
```

#### 方式二：跨发行版静态二进制构建（`musl`，推荐用于服务器零依赖分发）

`cordtui` 全部网络栈均基于纯 Rust TLS（`rustls`），不依赖宿主机 OpenSSL 动态库。使用 `x86_64-unknown-linux-musl` 编译出的二进制可零依赖复制到 Ubuntu 22.04 等旧版 glibc Linux 服务器上直接运行：

```bash
# 1. 安装 musl 工具链（以 Debian/Ubuntu 为例）
sudo apt-get update && sudo apt-get install -y musl-tools

# 2. 添加 Rust musl 编译目标
rustup target add x86_64-unknown-linux-musl

# 3. 静态编译 release 二进制（含 cordtui 与路线 2 守护进程 cordd）
cargo build --release -p cordtui-app -p cordtui-cordd --target x86_64-unknown-linux-musl

# 4. 本机安装，或使用 scp 分发到目标服务器的 /usr/local/bin/
sudo install -m 0755 target/x86_64-unknown-linux-musl/release/cordtui /usr/local/bin/cordtui
sudo install -m 0755 target/x86_64-unknown-linux-musl/release/cordd /usr/local/bin/cordd
```

#### 验证安装

```bash
cordtui --version
cordtui --help
```

---

## 3. 快速上手（两种部署模式）

按使用场景任选一种部署方式：

- **模式 A（单用户快速上手）**：配置全部位于 `$XDG_CONFIG_HOME/cordtui/`（默认 `$HOME/.config/cordtui/`），无需修改系统目录，适合个人主机或快速体验。
- **模式 B（生产级 `systemd` 常驻部署）**：使用低权限 `cordtui` 系统用户、`/etc/cordtui` 与 `/var/lib/cordtui` 标准目录布局，自带开机自启、崩溃自动拉起与每日凌晨订阅自动更新，推荐 Linux Server 长期运行。

---

### 模式 A：单用户快速上手

#### 步骤 1：生成随机 `secret` 并创建 `app.toml`

`app.toml` 包含控制器认证密钥，务必设置 `0600` 权限，仅当前用户可读：

```bash
CONFIG_DIR="${XDG_CONFIG_HOME:-$HOME/.config}/cordtui"
mkdir -p "$CONFIG_DIR"
chmod 700 "$CONFIG_DIR"

# 生成 32 字节随机十六进制密钥
SECRET="$(openssl rand -hex 32)"

umask 077
cat > "$CONFIG_DIR/app.toml" <<EOF
[backend]
mode = "rest"
controller = "http://127.0.0.1:9090"
secret = "${SECRET}"
concord_bin = "/usr/local/bin/concord"
deployment = "user"

[ui]
# 可选：自定义节点测速探测端点（留空时使用占位地址，建议配置可达的 204 接口）
delay_test_url = "https://www.gstatic.com/generate_204"
delay_test_timeout_ms = 5000
delay_test_concurrency = 16
mouse_enabled = true

[logging]
level = "info"
EOF
chmod 600 "$CONFIG_DIR/app.toml"
```

#### 步骤 2：（可选但强烈推荐）配置全局覆写 `overrides.yaml`

`cordtui` 在校验与激活任意订阅前，会自动将 `$XDG_CONFIG_HOME/cordtui/overrides.yaml` 与原始订阅做深度合并（YAML Mapping 递归合并，数组与标量由覆写值替换），并**强制锁定** `external-controller` 与 `secret` 为 `app.toml` 中的值，避免激活后控制面失联。

> **SSH 远程服务器防断联警告**：如果你通过 SSH 管理远程服务器，**强烈建议首次部署时先在 `overrides.yaml` 中显式关闭 TUN（`tun: { enable: false }`）**，待确认代理端口与节点均正常、且了解服务器路由规则后再按需开启 TUN，避免因全局路由劫持或未放行 SSH 入站流量导致失联！

```bash
cat > "$CONFIG_DIR/overrides.yaml" <<'EOF'
mixed-port: 7890
allow-lan: false
mode: rule
log-level: info
tun:
  enable: false
EOF
```

#### 步骤 3：导入订阅、预校验并生成激活配置

```bash
# 导入远端订阅（也可使用 import-file 导入本地 YAML：cordtui profile import-file my-local ./config.yaml）
cordtui profile import-url my-sub "https://example.com/subscribe?token=<your-token>"

# 查看生成的 profile ID
cordtui profile list

# 使用 concord -t 预校验合并后的配置（将 <profile-id> 替换为上一步输出的 ID）
cordtui profile validate <profile-id>
```

接下来首次生成 `active.yaml` 并启动 `concord` 内核：

> **首次启动小提示**：`cordtui profile activate <id>` 会依次完成「覆写合并 → `concord -t` 校验 → 原子落盘 `runtime/active.yaml` → 调用运行中内核热重载」。如果此时 `concord` 尚未启动，前 3 步已经把校验通过的 `runtime/active.yaml` 成功落盘，第 4 步热重载会提示 `core is unreachable`（属预期现象），直接继续启动 `concord` 即可。

```bash
# 生成并落盘 $CONFIG_DIR/runtime/active.yaml
cordtui profile activate <profile-id> || true

# 确认激活配置文件已生成
ls -la "$CONFIG_DIR/runtime/active.yaml"

# 在后台启动 concord 内核（日志可写入状态目录方便排查）
STATE_DIR="${XDG_STATE_HOME:-$HOME/.local/state}/cordtui"
mkdir -p "$STATE_DIR"
nohup /usr/local/bin/concord run \
  -c "$CONFIG_DIR/runtime/active.yaml" \
  -d "$STATE_DIR" \
  > "$STATE_DIR/concord.log" 2>&1 &
```

#### 步骤 4：验证状态并启动交互式 TUI

```bash
# 先用非交互命令快速验证内核连通性
cordtui status

# 进入全屏交互式 TUI
cordtui
```

---

### 模式 B：生产级 `systemd` 常驻部署（推荐 Linux Server）

仓库在 `packaging/systemd/` 中提供了开箱即用的四个 unit 模板（按路线二选一启用 `concord.service` 或 `cordd.service`，二者通过 `Conflicts=` 互斥）：

- `packaging/systemd/cordd.service`（**路线 2 推荐**）：以低权限用户 `cordtui` 常驻运行 `cordd` 守护进程，托管上游 `concord` 原生 IPC 子进程，暴露 `/run/cordtui/ctl.sock`（`0660`）供 `cordtui` 属组成员附着，并持久化 24h 流量账本至 `/var/lib/cordtui/traffic_ledger.json`；仅授予 `CAP_NET_ADMIN` 和 `CAP_NET_BIND_SERVICE` 最小能力与 `NoNewPrivileges=true`。
- `packaging/systemd/concord.service`（路线 1 独立模式）：以低权限用户 `cordtui` 直接常驻运行 `concord run`（本机 REST/WS），同样仅授予 `CAP_NET_ADMIN` 和 `CAP_NET_BIND_SERVICE`，启动前自动执行 `concord -t` 预校验，支持 `systemctl reload concord`（`SIGHUP`）。
- `packaging/systemd/cordtui-update.service`：一次性更新全部远端订阅并在当前激活配置更新后自动热重载内核。
- `packaging/systemd/cordtui-update.timer`：每天凌晨 `04:00`（附带最多 30 分钟随机延迟 `RandomizedDelaySec=1800` 及 `Persistent=true`）触发订阅更新。

#### 步骤 1：创建低权限系统用户与目录权限

```bash
# 1. 创建无登录 Shell 的系统用户与同名用户组
sudo useradd --system --no-create-home --shell /usr/sbin/nologin cordtui

# 2. 创建系统级配置目录与状态目录，并开启 setgid 位（2770）保持属组一致
sudo install -d -o cordtui -g cordtui -m 2770 /etc/cordtui /var/lib/cordtui

# 3. 将日常运维用户加入 cordtui 组（加入后需重新登录 SSH 或执行 newgrp cordtui 生效）
sudo usermod -aG cordtui "$USER"
```

#### 步骤 2：配置 `/etc/cordtui/app.toml` 与可选 `/etc/cordtui/overrides.yaml`

```bash
SECRET="$(openssl rand -hex 32)"

sudo tee /etc/cordtui/app.toml > /dev/null <<EOF
[backend]
mode = "rest"
controller = "http://127.0.0.1:9090"
secret = "${SECRET}"
concord_bin = "/usr/local/bin/concord"
deployment = "system"
config_dir = "/etc/cordtui"
state_dir = "/var/lib/cordtui"
active_config_path = "/etc/cordtui/active.yaml"

[ui]
delay_test_url = "https://www.gstatic.com/generate_204"
delay_test_timeout_ms = 5000
delay_test_concurrency = 16
mouse_enabled = true

[logging]
level = "info"
EOF

# 仅允许 cordtui 用户与 cordtui 组成员读取（防止其他本地用户读取 secret）
sudo chown cordtui:cordtui /etc/cordtui/app.toml
sudo chmod 0640 /etc/cordtui/app.toml
```

如需统一覆盖默认端口或先禁用 TUN（远程 SSH 服务器强烈建议先禁用 TUN）：

```bash
sudo tee /etc/cordtui/overrides.yaml > /dev/null <<'EOF'
mixed-port: 7890
allow-lan: false
mode: rule
log-level: info
tun:
  enable: false
EOF
sudo chown cordtui:cordtui /etc/cordtui/overrides.yaml
sudo chmod 0640 /etc/cordtui/overrides.yaml
```

#### 步骤 3：导入订阅并生成 `/etc/cordtui/active.yaml`

使用 `cordtui` 系统用户执行首次导入与激活，确保 `/etc/cordtui/profiles.json`、`/var/lib/cordtui/sources/` 与 `/etc/cordtui/active.yaml` 的属主与权限完全正确：

```bash
# 导入远端订阅
sudo -u cordtui /usr/local/bin/cordtui --config /etc/cordtui/app.toml \
  profile import-url main-sub "https://example.com/subscribe?token=<your-token>"

# 查询导入后的 profile ID
sudo -u cordtui /usr/local/bin/cordtui --config /etc/cordtui/app.toml profile list

# 预校验
sudo -u cordtui /usr/local/bin/cordtui --config /etc/cordtui/app.toml \
  profile validate <profile-id>

# 落盘 /etc/cordtui/active.yaml（内核尚未启动时热重载步骤会报错，可忽略）
sudo -u cordtui /usr/local/bin/cordtui --config /etc/cordtui/app.toml \
  profile activate <profile-id> || true

# 核验 active.yaml 已生成且能通过 concord -t 校验
sudo -u cordtui /usr/local/bin/concord -t -c /etc/cordtui/active.yaml
```

#### 步骤 4：安装并启用 `systemd` 服务与定时任务

在 `cordtui` 源码仓库根目录下执行（路线 2 与路线 1 二选一）：

```bash
# 安装全部 unit 模板
sudo install -m 0644 packaging/systemd/cordd.service /etc/systemd/system/cordd.service
sudo install -m 0644 packaging/systemd/concord.service /etc/systemd/system/concord.service
sudo install -m 0644 packaging/systemd/cordtui-update.service /etc/systemd/system/cordtui-update.service
sudo install -m 0644 packaging/systemd/cordtui-update.timer /etc/systemd/system/cordtui-update.timer
sudo systemctl daemon-reload

# 方式 1：启用路线 2 守护进程模式（推荐；需将 /etc/cordtui/app.toml 中 [backend].mode 设为 "daemon"）
sudo systemctl enable --now cordd.service

# 方式 2：或启用路线 1 独立 REST 模式（与 cordd.service 互斥）
# sudo systemctl enable --now concord.service

# （可选）启用每日定时更新订阅
sudo systemctl enable --now cordtui-update.timer
```

#### 步骤 5：查看服务状态、日志与日常附着

```bash
# 检查服务与定时器运行状态（按所选路线查看 cordd.service 或 concord.service）
sudo systemctl status cordd.service
sudo systemctl list-timers cordtui-update.timer

# 查看守护进程或内核日志
sudo journalctl -u cordd.service -n 50 --no-pager

# 重新登录 SSH 使 cordtui 用户组生效后，日常运维无需 sudo，直接运行即可自动回退读取 /etc/cordtui/app.toml
cordtui status
cordtui
```

> **提示**：当 `$XDG_CONFIG_HOME/cordtui/app.toml` 不存在时，`cordtui` 会自动回退读取 `/etc/cordtui/app.toml`，并自动推断 `deployment = "system"`。如果个人目录下也有一份 `app.toml`，请显式传入 `--config /etc/cordtui/app.toml` 或设置 `export CORDTUI_CONFIG=/etc/cordtui/app.toml`。

---

## 4. 配置文件 `app.toml` 与环境变量详解

### 4.1 配置文件查找顺序

1. CLI 参数 `-c` / `--config <PATH>`（显式指定但文件不存在时**直接报错**）
2. 环境变量 `CORDTUI_CONFIG`（显式指定但文件不存在时**直接报错**）
3. 用户默认路径：`$XDG_CONFIG_HOME/cordtui/app.toml`（未设置 `XDG_CONFIG_HOME` 时回退 `$HOME/.config/cordtui/app.toml`）
4. 系统回退路径：`/etc/cordtui/app.toml`（命中此路径且未显式指定 `deployment` 时自动推断为 `"system"`）
5. 以上均不存在时，使用内置安全默认值运行。

### 4.2 配置合并优先级

```text
CLI 参数  >  环境变量 (CORDTUI_*)  >  app.toml  >  内置默认值
```

### 4.3 完整 `app.toml` 字段与环境变量对照表

#### `[backend]` 节

| `app.toml` 键名 | 对应环境变量 | 对应 CLI 参数 | 类型 / 可选值 | 默认值 | 说明 |
| :--- | :--- | :--- | :--- | :--- | :--- |
| `mode` | `CORDTUI_BACKEND_MODE` | `--backend-mode <rest\|daemon>` | `"rest"` \| `"daemon"` | `"rest"` | 后端通信模式：`"rest"`（路线 1 独立 REST/WS）或 `"daemon"`（路线 2 `cordd` 原生 IPC） |
| `socket` | `CORDTUI_SOCKET` | `--socket <PATH>` | Unix Socket 路径 | system 或存在系统 Socket 时 `/run/cordtui/ctl.sock`；否则优先 `$XDG_RUNTIME_DIR/cordtui/ctl.sock`，回退 `<config_dir>/ctl.sock` | 路线 2 `cordd` 控制面 Unix Socket 路径 |
| `controller` | `CORDTUI_CONTROLLER` | `--controller <URL>` | URL（须以 `http://` 或 `https://` 开头） | `"http://127.0.0.1:9090"` | Concord 控制面基础 URL |
| `secret` | `CORDTUI_SECRET` | `--secret <SECRET>` | 字符串 | 无（未启用鉴权） | 控制面 Bearer Token；空字符串视为未设置 |
| `concord_bin` | `CORDTUI_CONCORD_BIN` | `--concord-bin <PATH>` | 文件路径或命令名 | `"concord"` | 用于 `concord -t` 配置预校验的可执行文件路径 |
| `request_timeout_ms` | `CORDTUI_REQUEST_TIMEOUT_MS` | — | 正整数（毫秒） | `10000` | 单次 REST 请求超时时间 |
| `deployment` | `CORDTUI_DEPLOYMENT` | — | `"user"` \| `"system"` | `"user"`（加载 `/etc/cordtui/app.toml` 时自动为 `"system"`） | 决定默认目录布局 |
| `config_dir` | `CORDTUI_CONFIG_DIR` | — | 目录路径 | user: `$XDG_CONFIG_HOME/cordtui`<br>system: `/etc/cordtui` | 存放 `profiles.json`、`overrides.yaml` 的目录 |
| `state_dir` | `CORDTUI_STATE_DIR` | — | 目录路径 | user: 同 `config_dir`<br>system: `/var/lib/cordtui` | 存放原始订阅目录 `sources/` 的根目录 |
| `active_config_path` | `CORDTUI_ACTIVE_CONFIG_PATH` | — | 文件路径 | user: `<config_dir>/runtime/active.yaml`<br>system: `/etc/cordtui/active.yaml` | 合并校验通过后原子落盘的激活配置路径 |

#### `[ui]` 节

| `app.toml` 键名 | 对应环境变量 | 对应 CLI 参数 | 类型 / 可选值 | 默认值 | 说明 |
| :--- | :--- | :--- | :--- | :--- | :--- |
| `delay_test_url` | `CORDTUI_DELAY_TEST_URL` | — | URL 字符串 | 无（未配置时回退占位地址 `https://example.com/generate_204`） | 节点延迟测速使用的 HTTP 探测 URL，建议配置可达的 204 端点 |
| `delay_test_timeout_ms` | `CORDTUI_DELAY_TEST_TIMEOUT_MS` | — | 正整数（毫秒） | `5000` | 单节点测速超时时间 |
| `delay_test_concurrency` | `CORDTUI_DELAY_TEST_CONCURRENCY` | — | 正整数 | `16` | 组内批量测速的最大并发数（Semaphore 限流） |
| `log_buffer_capacity` | `CORDTUI_LOG_BUFFER_CAPACITY` | — | 正整数 | `2000` | Logs 页面有界环形日志缓存的最大条数 |
| `mouse_enabled` | `CORDTUI_MOUSE_ENABLED` | `--no-mouse` | 布尔值（环境变量支持 `true/false/1/0/yes/no/on/off`） | `true` | 是否开启终端鼠标捕获；传入 `--no-mouse` 时强制关闭 |
| `language` | `CORDTUI_LANGUAGE` | — | `"zh-CN"` \| `"en-US"` | `"zh-CN"` | TUI 界面默认语言（可在 TUI 内随时热切换） |
| `probe_exit_ip` | — | — | 布尔值 | `true` | 是否在仪表盘启用出口公网 IP 探测 |
| `exit_ip_urls` | — | — | URL 字符串数组 | 内置公开 GeoIP 探测列表 | 自定义出口 IP 探测端点列表 |
| `service_probes` | — | — | `{ name, url }` 数组 | 内置 2×2 服务探测列表 | 自定义仪表盘 2×2 服务延迟探测目标 |

#### `[logging]` 节

| `app.toml` 键名 | 对应环境变量 | 对应 CLI 参数 | 类型 / 可选值 | 默认值 | 说明 |
| :--- | :--- | :--- | :--- | :--- | :--- |
| `file` | `CORDTUI_LOG_FILE` | `--log-file <PATH>` | 文件路径 | `$XDG_STATE_HOME/cordtui/cordtui.log`（回退 `$HOME/.local/state/cordtui/cordtui.log`） | 交互式 TUI 模式客户端日志写入路径（权限 `0600`，绝不写入 stdout/stderr） |
| `level` | `CORDTUI_LOG_LEVEL` | `--log-level <LEVEL>` | 日志过滤级别（如 `error`、`warn`、`info`、`debug`、`trace`） | `"info"` | 支持 `tracing` `EnvFilter` 语法；无效值自动回退为 `"info"` |

### 4.4 完整 `app.toml` 参考示例

```toml
[backend]
mode = "rest"                          # "rest" (路线 1，默认) | "daemon" (路线 2)
# socket = "/run/cordtui/ctl.sock"     # 路线 2 生效；省略时按部署模式自动推导
controller = "http://127.0.0.1:9090"
secret = "<generated-random-secret>"
concord_bin = "/usr/local/bin/concord"
request_timeout_ms = 10000
deployment = "user"
# 以下三项按需覆盖，通常随 deployment 自动推导即可
# config_dir = "$HOME/.config/cordtui"
# state_dir = "$HOME/.config/cordtui"
# active_config_path = "$HOME/.config/cordtui/runtime/active.yaml"

[ui]
delay_test_url = "https://www.gstatic.com/generate_204"
delay_test_timeout_ms = 5000
delay_test_concurrency = 16
log_buffer_capacity = 2000
mouse_enabled = true
language = "zh-CN"
probe_exit_ip = true

[logging]
# 留空或省略时默认写入 $XDG_STATE_HOME/cordtui/cordtui.log
# file = "$HOME/.local/state/cordtui/cordtui.log"
level = "info"
```

---

## 5. 交互式 TUI 使用指南

直接执行 `cordtui`（不带子命令）即可启动全屏终端界面。如需禁用鼠标捕获以方便使用终端自带的划词复制，可附加 `--no-mouse`：

```bash
cordtui
# 或禁用鼠标捕获
cordtui --no-mouse
```

### 5.1 6 个主页面说明

| 编号与页面 | 功能概览 | 专属高频操作 |
| :--- | :--- | :--- |
| **`1` 仪表盘（Dashboard）** | 4 行无硬边框卡片网格：运行状态、出口 IP/归属组织、右侧 `ON`/`OFF` 核心启停按钮（路线 2）、Braille 实时上下行波形、出站模式/系统代理/TUN 开关、内网 IP/Allow LAN、2×2 服务探针、内存占用、左下 3 胶囊（连接/请求/DNS）与策略组快捷卡 | `T`/`Space` 切换 TUN；`L` 切换 Allow LAN；`p` 刷新探针；`m` 切换代理模式；点击右侧 `ON`/`OFF` 按钮启停核心引擎（路线 2） |
| **`2` 代理（Proxies）** | 顶部横向策略组胶囊 + 多列节点卡片网格，支持实时搜索、定位当前节点与并发延迟测速 | `[`/`]` 切策略组；`Enter` 或**鼠标单击节点卡**直接切换节点；`L` 定位当前节点；`t` 单节点测速；`T` 当前分组并发测速；`u` 取消固定节点；`s` 切换排序；`/` 实时过滤 |
| **`3` 配置（Profiles）** | 3 列紧凑订阅卡片，展示当前激活标记、更新时间与订阅流量/到期进度条 | `a` 弹窗导入新订阅（URL 或本地路径）；`Enter` 或双击激活配置（合并 → `concord -t` → 落盘 → 热重载）；`u` 更新选中订阅；`U` 更新全部远端订阅；`v` 仅预校验并查看告警明细；`d` 删除（二次确认）；`/` 过滤 |
| **`4` 请求（Requests）** | 双栏分析工作台：左栏「连接 / DNS」页签（按需订阅连接流；路线 2 解锁 `dns.watch` 全流量实时 DNS 流）；右栏展示抓包概览、实时吞吐、分流质量与热点主机排行 | `h`/`l`（或 `←`/`→`）切换连接/DNS 页签；`n` 弹窗发起主动 DNS 查询；`x` 断开选中连接；`X` 断开全部连接；`s` 切换排序；`Space` 暂停/恢复刷新；`/` 过滤 |
| **`5` 流量统计（Traffic）** | 日/周/月维度切换、上下行总量占比、堆叠柱图以及「应用 / 域名 / 节点」三榜明细；路线 2 展示 `24h 持久化` 徽章（读取 `cordd` 持久化账本），路线 1 展示 `附着采样` 徽章 | `v` 切换日/周/月周期；`[`/`]` 翻页查看上一/下一周期；点击排行明细按钮查看完整榜单 |
| **`6` 工具（Tools）** | 分组主菜单 + 二级子页：**资源**（规则与 Providers）、**核心 → 网络 / DNS / 日志 / Tailscale**、**MITM**、**设置**（中英双语热切换、主题、快捷键、备份/路径） | `Enter`/`Space` 进入子页或开关布尔项；日志页支持 `Space` 暂停、`f` 切级别、`c` 清屏；Tailscale 页（路线 2）支持 `Enter`/`Space` 切换与 `c` 清除 Exit Node；MITM 页（路线 2）支持 `Space` 开关抓包与 `g` 生成 CA 证书；`g` 更新 Geo、`f` 清缓存 |

### 5.2 全局快捷键速查

| 按键 | 作用 |
| :--- | :--- |
| `1` ~ `6` | 直达对应编号主页面 |
| `Tab` / `Shift+Tab` | 顺序 / 逆序切换主页面 |
| `Ctrl+P` 或 `:` | 打开模糊搜索**命令面板** |
| `?` | 打开/关闭**快捷键帮助浮层**（支持 `↑`/`↓`/`j`/`k`/`PageUp`/`PageDown` 滚动） |
| `m` | 循环切换代理模式（`Rule` → `Global` → `Direct`） |
| `r` | 刷新当前页面数据 |
| `↑`/`↓` 或 `k`/`j` | 列表光标上下移动（`g`/`G` 或 `Home`/`End` 跳至首尾，`Ctrl+U`/`Ctrl+D` 或 `PageUp`/`PageDown` 翻页） |
| `/` | 进入当前页实时过滤搜索（`Ctrl+U` 清空输入，`Esc` 退出） |
| `Esc` | 依次关闭弹窗 → 退出搜索模式 → 清除状态提示 |
| `q` / `Ctrl+C` | 安全退出 TUI 并恢复终端状态（**后台 `concord` 内核继续运行**） |

### 5.3 命令面板（`Ctrl+P` 或 `:`）

按下 `Ctrl+P` 或 `:` 打开命令面板，支持英文与拼音关键词模糊检索（如输入 `cesu` 匹配测速、`qingli` 匹配清理缓存），使用 `↑`/`↓`（或 `Ctrl+P`/`Ctrl+N`）选择、`Enter` 执行。内置指令包括：

- `requests` / `traffic` / `logs` / `dns` / `dns query`：快捷跳转对应页面或发起主动 DNS 查询
- `mode rule` / `mode global` / `mode direct`：切换代理模式
- `tun on` / `tun off` / `tun toggle`：控制 TUN 开关
- `sysproxy on` / `sysproxy off` / `sysproxy toggle`：控制无头 Linux 系统代理开关
- `delay group` / `probe refresh`：测试当前分组延迟 / 刷新出口 IP 与服务探针
- `profile reload` / `profile update-all`：重载当前激活配置 / 更新全部远端订阅
- `cache flush-dns` / `cache flush-fakeip`：清理 DNS / Fake-IP 缓存
- `geo update`：更新 GeoIP 与 GeoSite 数据库
- `connections close-all`：断开全部活跃连接（会弹出二次确认）
- `lang zh` / `lang en` / `lang toggle`：中英双语即时切换
- `quit`：退出 `cordtui`

### 5.4 鼠标交互说明与禁用方式

`cordtui` 默认启用终端鼠标捕获（键盘与鼠标操作完全对等）：

- **左键单击**：点击左侧导航项切换 6 大主页面；点击仪表盘出站模式/系统代理/Allow LAN/TUN 开关及右侧 `ON`/`OFF` 按钮（路线 2 启停核心引擎）；在代理页**单击节点卡片即可直接切换节点**；在工具 → Tailscale / MITM 中单击切换 Exit Node 或抓包开关；点击弹窗按钮或底栏快捷入口（命令面板/帮助/退出）。
- **左键双击**：双击配置卡片直接激活配置。
- **鼠标滚轮**：根据鼠标指针所在面板独立滚动（默认每次 3 行），左右分栏互不干扰。
- **弹窗外遮罩点击**：左键单击弹窗外遮罩区域即可关闭当前弹窗（等价于按 `Esc`）。
- **禁用鼠标捕获**：在不支持鼠标事件或需要直接用终端划词复制日志/连接信息时，可使用：
  - 临时禁用：`cordtui --no-mouse`
  - 环境变量：`CORDTUI_MOUSE_ENABLED=false cordtui`
  - 持久配置：在 `app.toml` 的 `[ui]` 节设置 `mouse_enabled = false`

> 完整键盘与鼠标映射规范详见 [快捷键与鼠标交互规范（docs/keybindings.md）](keybindings.md)。

---

## 6. 非交互 CLI 子命令参考

所有子命令均不进入全屏 TUI，适合在 Shell 脚本、监控探针、Cron 或 `systemd` 定时任务中调用。所有全局参数均可在子命令前后传入：
`-c/--config <PATH>`、`--backend-mode <rest|daemon>`、`--socket <PATH>`、`--controller <URL>`、`--secret <SECRET>`、`--concord-bin <PATH>`、`--log-file <PATH>`、`--log-level <LEVEL>`、`--no-mouse`。

### 6.1 `status` — 查看内核与代理状态

```bash
# 人类可读格式输出（内核版本、模式、TUN、Mixed Port、连接数与流量、代理分组）
cordtui status

# 输出标准 JSON（适合配合 jq 编排监控脚本）
cordtui status --json
cordtui status --json | jq '.mode, .tun.enable, .connections.active'
```

### 6.2 `mode` — 切换代理模式

```bash
cordtui mode rule     # 规则分流模式
cordtui mode global   # 全局代理模式
cordtui mode direct   # 全局直连模式
```

### 6.3 `switch` — 切换指定代理分组的节点

```bash
# 用法：cordtui switch <GROUP> <PROXY>
cordtui switch "PROXY" "HK-01"
```

### 6.4 `tun` — 控制 TUN 虚拟网卡开关

```bash
cordtui tun on
cordtui tun off
```

> **远程 SSH 操作提示**：通过 SSH 远程启用 `cordtui tun on` 前，请先确认内核配置中的 TUN 路由排除策略已放行当前 SSH 通道，避免失联。

### 6.4.1 `sysproxy` & `proxy-env` — 无头 Linux 系统代理管理

无需开启 TUN 即可为新登录 Shell、APT 以及已安装钩子的空闲 Bash 会话统一开启/关闭 HTTP/SOCKS 代理环境变量（默认 `no_proxy` 自动排除回环与 RFC1918 私网地址）：

```bash
# 查看当前系统代理与 Shell 钩子状态（支持 --json）
cordtui sysproxy status
cordtui sysproxy status --json

# 开启系统代理（默认读取运行中内核的 mixed-port，也可通过 --port 显式指定）
sudo cordtui sysproxy on            # root 下写入 /etc/profile.d/cordtui-proxy.sh、APT 与 /etc/cordtui/proxy.env
cordtui sysproxy on --port 7890     # 非 root 下写入 $XDG_CONFIG_HOME/cordtui/proxy.env

# 关闭系统代理并安全移除代理文件
sudo cordtui sysproxy off

# 幂等安装/卸载 ~/.bashrc 轻量 PROMPT_COMMAND 动态同步钩子
# 安装后，已打开的空闲 Bash 会话回车一次即可自动生效或取消代理
cordtui sysproxy install-hook
source ~/.bashrc
cordtui sysproxy uninstall-hook

# 仅在当前 Shell 会话临时启用或取消代理（无需写入磁盘文件）
eval "$(cordtui proxy-env)"
eval "$(cordtui proxy-env --port 7890)"
eval "$(cordtui proxy-env --unset)"
```

> **生效范围说明**：环境变量模式适用于新会话、APT 及已安装钩子的 Bash 终端；**已经运行中的非 Shell 后台进程**不会感知环境变量变化，如需透明接管请开启 `TUN`。若当前主机存在 GNOME 桌面会话（`DISPLAY`/`WAYLAND_DISPLAY` 且安装有 `gsettings`），开关会尽力同步 `org.gnome.system.proxy`。`cordtui uninstall` 会自动清理已生成的代理文件。

### 6.5 `profile` — 多订阅与配置生命周期管理

| 子命令 | 说明与示例 |
| :--- | :--- |
| `profile list` | 列出已导入的全部订阅/配置、来源、更新时间、订阅流量及激活状态（`*` 标记当前激活）：<br>`cordtui profile list` |
| `profile import-url <NAME> <URL>` | 导入远端 HTTP/HTTPS 订阅（自动下载并解析 `subscription-userinfo` 流量信息）：<br>`cordtui profile import-url main "https://example.com/subscribe?token=<your-token>"` |
| `profile import-file <NAME> <PATH>` | 导入本地 YAML 配置文件：<br>`cordtui profile import-file local-backup ./my-config.yaml` |
| `profile validate <ID>` | 将指定配置与 `overrides.yaml` 合并后执行 `concord -t` 校验并打印全部告警：<br>`cordtui profile validate <profile-id>` |
| `profile activate <ID>` | 覆写合并 → `concord -t` 校验 → 原子落盘 `active.yaml` → 调用内核热重载并标记为激活：<br>`cordtui profile activate <profile-id>` |
| `profile update [ID] [--reload]` | 更新指定 ID 订阅，或省略 `ID` 更新全部远端订阅。若更新的配置处于激活状态会自动重建并热重载；加 `--reload` 可强制在更新后重建并重载：<br>`cordtui profile update`<br>`cordtui profile update <profile-id> --reload` |
| `profile reload [ID]` | 重新合并覆写、校验并热重载指定配置（省略 `ID` 时重载当前激活配置；修改 `overrides.yaml` 后执行此命令即可生效）：<br>`cordtui profile reload` |
| `profile delete <ID>` | 删除指定配置索引及其原始订阅源文件：<br>`cordtui profile delete <profile-id>` |

### 6.6 `upgrade` & `uninstall` — 自管理升级与卸载

安装完成后，无需保留或重新下载安装/卸载脚本，直接通过内置子命令完成升级与卸载：

```bash
# 查看升级计划（演练）或执行原地升级（校验 SHA256 + 冒烟测试 + 原子替换）
cordtui upgrade --dry-run
sudo cordtui upgrade                   # 系统级部署
cordtui upgrade                        # 单用户部署
cordtui upgrade --cordtui-only         # 仅升级 cordtui 本体
cordtui upgrade --concord-only         # 仅升级上游 concord 内核

# 安全卸载（默认保留配置与订阅数据）
cordtui uninstall --dry-run
sudo cordtui uninstall                 # 系统级部署
cordtui uninstall                      # 单用户部署
sudo cordtui uninstall --purge         # 彻底删除配置、订阅与系统用户
```

详细参数与手动操作步骤见第 8 节 [升级与卸载指南](#8-升级与卸载指南)。

### 6.7 `cordd` — 路线 2 常驻守护进程命令行参数

`cordd` 通常由 `packaging/systemd/cordd.service` 托管启动，也可在单用户或调试场景下手动运行，支持以下命令行参数与环境变量：

| CLI 参数 | 对应环境变量 | 默认值 / 说明 |
| :--- | :--- | :--- |
| `--config-dir <PATH>` | `CORDD_CONFIG_DIR` | 配置目录（默认用户级 `$XDG_CONFIG_HOME/cordtui`，系统级由 `cordd.service` 传入 `/etc/cordtui`） |
| `--state-dir <PATH>` | `CORDD_STATE_DIR` | 状态目录（存放 `sources/`、`ipc/core.sock`、`traffic_ledger.json` 与 staging `runtime/active.yaml`；配置目录为 `/etc/cordtui` 时默认 `/var/lib/cordtui`） |
| `--socket <PATH>` | `CORDD_SOCKET` | 面向 `cordtui` 的控制面 Unix Socket（系统级默认 `/run/cordtui/ctl.sock`；单用户优先 `$XDG_RUNTIME_DIR/cordtui/ctl.sock`，回退 `<config_dir>/ctl.sock`） |
| `--core-socket <PATH>` | `CORDD_CORE_SOCKET` | 与受托管 `concord` 反向通信的私有 IPC Socket（默认 `<state_dir>/ipc/core.sock`，目录 `0700` / 文件 `0600`） |
| `--concord-bin <PATH>` | `CORDD_CONCORD_BIN` | 上游 `concord` 可执行文件路径（默认 `"concord"`） |
| `--update-interval-secs <N>` | `CORDD_UPDATE_INTERVAL_SECS` | 守护进程内嵌定时更新远端订阅的间隔秒数（默认 `0` 表示关闭） |
| `--log-level <LEVEL>` | `CORDD_LOG_LEVEL` | 守护进程日志级别（默认 `"info"`） |

---

## 7. 常见问题排查（FAQ）

### Q1：直接运行 `cordtui` 报错 `interactive TUI requires an attached TTY on stdin and stdout`

- **原因**：`cordtui` 无子命令时会启动全屏交互式 TUI，程序会主动检测标准输入与标准输出是否连接至真实终端 TTY，防止在管道、重定向、非交互 SSH 或 `systemd` 服务中损坏输出或挂起。
- **解决**：
  - 自动化脚本、Cron、`systemd` 服务请使用非交互子命令（如 `cordtui status --json`、`cordtui profile update`）。
  - 通过 SSH 启动交互式 TUI 时，如需在命令行直接传入命令，请加上 `-t` 分配伪终端：`ssh -t user@server cordtui`。

### Q2：报错 `authentication failed`（HTTP 401/403）或 `core is unreachable`

- **排查 `401/403`（鉴权失败）**：
  1. 核对 `cordtui` 使用的 `secret`（`app.toml` 中的 `[backend].secret`、`CORDTUI_SECRET` 或 `--secret`）与 `concord` 当前加载配置文件中的 `secret` 是否完全一致。
  2. 检查是否同时存在 `$XDG_CONFIG_HOME/cordtui/app.toml` 与 `/etc/cordtui/app.toml` 导致读取了错误的配置文件；可用 `cordtui --config /etc/cordtui/app.toml status` 显式验证。
  3. 修改 `app.toml` 中的 `secret` 后，执行 `cordtui profile reload`（或重启 `concord.service`）确保内核配置中的 `secret` 同步更新。
- **排查 `core is unreachable`（内核或守护进程不可达）**：
  1. **路线 1（`rest` 模式）**：确认 `concord` 正在运行（`sudo systemctl status concord.service` 或 `pgrep -af concord`），检查控制面端口监听地址与 `[backend].controller` 一致（`ss -tlnp | grep 9090`），并确认 `NO_PROXY` 包含 `127.0.0.1,localhost`。
  2. **路线 2（`daemon` 模式）**：确认 `cordd.service` 正在运行（`sudo systemctl status cordd.service`、`sudo journalctl -u cordd.service -n 50 --no-pager`），核查 `/run/cordtui/ctl.sock` 存在且权限为 `0660`、当前运维用户已加入 `cordtui` 属组（`id` 查看组列表；刚执行 `usermod -aG cordtui` 后需重新登录 SSH 生效），必要时用 `cordtui --backend-mode daemon --socket /run/cordtui/ctl.sock status` 显式验证。

### Q3：`concord -t` 校验失败或出现告警（warnings）如何排查？

- **找不到 `concord` 二进制**：确认 `/usr/local/bin/concord` 存在且具备可执行权限，或在 `app.toml` 中显式设置 `[backend].concord_bin = "/usr/local/bin/concord"`（或传入 `--concord-bin`）。
- **语法或字段错误**：先运行 `cordtui profile validate <profile-id>` 查看结构化错误原因；常见原因包括：
  - 远端订阅链接失效或返回了登录/错误 HTML 页面（`cordtui` 会在导入/更新阶段拦截 HTML 页面并报错）。
  - `overrides.yaml` 缩进错误或顶层不是 YAML 键值映射（Mapping）。
- **告警（warnings）**：`concord -t` 退出码为 0 但附带告警时，配置仍可正常激活，建议关注告警中的字段路径（如废弃选项或不支持的协议字段）并按需在 `overrides.yaml` 中修正。
- **直接手动核验最终落盘文件**：
  ```bash
  # 用户模式
  concord -t -c "${XDG_CONFIG_HOME:-$HOME/.config}/cordtui/runtime/active.yaml"
  # 系统模式
  sudo -u cordtui concord -t -c /etc/cordtui/active.yaml
  ```

### Q4：TUI 界面异常或操作无响应时如何查看调试日志？

交互式 TUI 模式绝不向终端 stdout/stderr 打印日志，所有客户端日志均写入独立文件（权限 `0600`）：

- **默认日志路径**：`$XDG_STATE_HOME/cordtui/cordtui.log`（未设置 `XDG_STATE_HOME` 时为 `$HOME/.local/state/cordtui/cordtui.log`）。
- **开启调试级别排查**：

```bash
# 临时以 debug 级别启动 TUI，并输出到指定文件
cordtui --log-level debug --log-file /tmp/cordtui-debug.log

# 在另一个终端窗口实时观察日志
tail -f /tmp/cordtui-debug.log
```

> **提示**：查看完调试日志后请及时删除临时日志文件。如果默认日志目录无写权限，`cordtui` 会静默降级丢弃日志而不阻断 TUI 启动，可通过 `--log-file` 显式指定可写路径。

### Q5：远程 SSH 服务器开启 TUN 后会不会断联？

- **风险说明**：开启 TUN（虚拟网卡接管系统流量）后，若内核路由配置接管了默认路由且未正确放行 SSH 入站/回包流量（或 `auto-route` 与现有策略路由冲突），可能导致当前 SSH 连接立即断开且无法重连。
- **安全实践**：
  1. 无头服务器如果仅需给本机特定程序（如 `curl`、Docker、Git、`apt`）提供代理，**优先使用 `mixed-port`（HTTP/SOCKS5 代理，如 `http://127.0.0.1:7890`）并保持 `tun.enable: false`**。
  2. 确需启用透明 TUN 代理时，务必在 `overrides.yaml` 中合理配置 `tun.route-exclude-address`（排除管理网段/公网 SSH 来源网段）或提前准备好云厂商 VNC / 控制台应急入口，再进行切换。

---

## 8. 升级与卸载指南

用户只需通过 `scripts/install.sh` 完成首次安装；安装完成后，**升级与卸载均通过 `cordtui` CLI 子命令完成**，无需再获取单独的卸载或升级脚本。

### 8.1 一键升级（`cordtui upgrade`）

`cordtui upgrade` 会自动识别 CPU 架构（`x86_64` / `aarch64`）与部署模式（`system` / `user`），从 GitHub Release 拉取最新预编译包与 `SHA256SUMS`（API 限流时自动回退 Web 302 重定向解析），严格校验 SHA256 哈希并在目标同级目录通过 `--version` 冒烟测试后再执行原子替换（失败自动清理临时文件，旧二进制完好无损）。当发行包同时包含 `cordd` 时会一并原子更新 `cordd` 并在对应 `systemd` 服务处于活跃态时自动重启 `cordd.service` / `concord.service`。

```bash
# 1. 系统级部署：一键升级 cordtui 与上游 concord 内核（活跃服务会自动 restart）
sudo cordtui upgrade

# 2. 单用户部署：一键升级
cordtui upgrade

# 3. 仅升级 cordtui 本体或仅升级 concord 内核
sudo cordtui upgrade --cordtui-only
sudo cordtui upgrade --concord-only

# 4. 指定目标版本或跳过自动重启 concord.service
sudo cordtui upgrade --version v0.2.0 --skip-restart
sudo cordtui upgrade --concord-version <tag>

# 5. 演练检查升级计划（不下载、不修改任何文件）
cordtui upgrade --dry-run
```

| 参数 | 说明 |
| :--- | :--- |
| `--version <TAG>` | 指定 `cordtui` 目标 Release tag（默认检查最新 Release） |
| `--concord-version <TAG>` | 指定上游 `concord` 目标 Release tag（默认检查最新 Release） |
| `--cordtui-only` | 仅升级 `cordtui` 本体，跳过 `concord` |
| `--concord-only` | 仅升级上游 `concord` 内核，跳过 `cordtui` |
| `--concord-bin <PATH>` | 显式指定 `concord` 路径（默认读取 `app.toml` 的 `[backend].concord_bin`） |
| `--repo <OWNER/NAME>` | 覆盖 `cordtui` 仓库（默认环境变量 `CORDTUI_REPO` 或 `Hero2633/cordtui`） |
| `--concord-repo <OWNER/NAME>` | 覆盖 `concord` 仓库（默认环境变量 `CONCORD_REPO` 或 `concord-net/concord`） |
| `--skip-restart` | 升级 `cordd` / `concord` 后不自动执行 `systemctl restart` 重启活跃服务（`concord.service` / `cordd.service`） |
| `--dry-run` | 演练模式，仅打印检测结果与计划步骤，不修改系统文件 |

> **提示**：对于旧版 glibc（`< 2.39`）服务器，`cordtui upgrade` 与 `install.sh` 保持同款自适应策略：`gnu` 包不兼容时自动切换 `musl` 包并在独立目录拉取 Alpine v3.21 运行库生成 wrapper，零系统库污染。

---

### 8.2 一键卸载（`cordtui uninstall`）

默认仅停止并移除 `systemd` 服务（含 `concord.service`、`cordd.service`、`cordtui-update.service`/`timer`）、程序二进制（`cordtui`、`cordd` 与可选 `concord`）及已生成的系统代理文件，**保留配置目录与订阅数据**以防误删；传入 `--purge` 后才会彻底清理配置、订阅与系统用户。

```bash
# 1. 安全卸载（自动识别部署模式，保留配置与订阅数据）
sudo cordtui uninstall        # 系统级部署
cordtui uninstall             # 单用户部署

# 2. 彻底卸载系统级部署（含 /etc/cordtui、/var/lib/cordtui 与 cordtui 系统用户）
sudo cordtui uninstall --mode system --purge

# 3. 彻底卸载单用户部署（跳过交互式确认）
cordtui uninstall --mode user --purge --yes

# 4. 仅卸载 cordtui，保留上游 concord 内核
sudo cordtui uninstall --keep-concord

# 5. 演练卸载步骤（不删除任何文件）
cordtui uninstall --mode system --purge --yes --dry-run
```

> **提示**：在非交互式环境（管道、脚本、CI）中执行 `--purge` 时，必须显式附加 `--yes`（或 `-y`）确认，否则命令会安全拒绝并返回非零退出码。

---

### 8.3 手动卸载系统级 `systemd` 部署（参考）

```bash
# 1. 停止并禁用定时任务与常驻服务（含路线 1 concord.service 与路线 2 cordd.service）
sudo systemctl disable --now cordtui-update.timer cordtui-update.service concord.service cordd.service

# 2. 删除 systemd unit 文件并刷新守护进程配置
sudo rm -f /etc/systemd/system/cordtui-update.timer \
           /etc/systemd/system/cordtui-update.service \
           /etc/systemd/system/concord.service \
           /etc/systemd/system/cordd.service
sudo systemctl daemon-reload
sudo systemctl reset-failed

# 3. 删除可执行文件（如仍需独立保留 concord 内核，可省略第三条）
sudo rm -f /usr/local/bin/cordtui
sudo rm -f /usr/local/bin/cordd
sudo rm -f /usr/local/bin/concord

# 4. 清理系统级配置与运行态数据（执行前请按需备份 overrides.yaml 等自定配置）
sudo rm -rf /etc/cordtui /var/lib/cordtui

# 5. （可选）清理当前用户产生的 TUI 本地日志与用户级配置
rm -rf "${XDG_STATE_HOME:-$HOME/.local/state}/cordtui"
rm -rf "${XDG_CONFIG_HOME:-$HOME/.config}/cordtui"

# 6. （可选）删除系统用户与用户组
sudo userdel cordtui 2>/dev/null || true
sudo groupdel cordtui 2>/dev/null || true
```

### 8.4 手动卸载单用户部署（参考）

```bash
# 1. 停止后台运行的 concord / cordd 进程
pkill -f "concord run" || true
pkill -x cordd || true

# 2. 删除可执行文件（如仍需独立保留 concord，可省略第三条）
sudo rm -f /usr/local/bin/cordtui
sudo rm -f /usr/local/bin/cordd
sudo rm -f /usr/local/bin/concord

# 3. 清理用户级配置、订阅缓存与 TUI 日志
rm -rf "${XDG_CONFIG_HOME:-$HOME/.config}/cordtui"
rm -rf "${XDG_STATE_HOME:-$HOME/.local/state}/cordtui"
```
