# 贡献指南

[项目文档](docs/README.md) · [开发路线图](docs/roadmap.md) · [模块边界](docs/architecture.md) · [实现与测试索引](docs/implementation.md)

## 准备开发环境

在 Linux 上安装 Git、稳定版 Rust、Rustfmt 和 Clippy。工作区使用 Rust 2024，`Cargo.toml` 声明的最低 Rust 版本为 1.85。CI 使用稳定版工具链。离线预览和常规测试不需要安装系统服务或提供订阅。

```sh
git clone https://github.com/Hero2633/cordtui.git
cd cordtui
rustup component add rustfmt clippy
cargo build --locked -p cordtui-app -p cordtui-cordd
cargo run --locked -p cordtui-tui --example design_preview -- baseline
```

最后一条命令在交互终端中用示例数据展示正式渲染器。首次构建会获取依赖。预览可检查布局与导航，实际代理转发要在隔离的 Linux 环境中验证。

## 开发流程

1. 读[工程规范](AGENTS.md)，运行 `git status -sb`、`git worktree list` 和 `git log -1 --oneline`，确认当前分支和现有改动。从最新 `main` 创建 `feat/<name>`、`fix/<name>` 或 `docs/<name>`。
2. 用最小样例复现问题。说明预期行为、实际结果和影响范围。在[实现索引](docs/implementation.md)找到对应测试。新增协议或配置字段时说明旧版本的行为。
3. 修改代码并补充回归测试。同步用户指南、按键或协议说明。完成路线图任务时，在同一提交更新[路线图](docs/roadmap.md)和 [AGENTS.md](AGENTS.md) 的阶段摘要。
4. 运行下方检查。提交前审核 `git diff --cached`，确认只包含本次变更。PR 描述中列出验证范围、未验证项和必要的回退步骤。

<a id="checks"></a>

## 提交前检查

在仓库根目录执行。采集器要求输出目录尚不存在。下列命令与 [CI](.github/workflows/ci.yml) 对齐。

```bash
cargo fmt --all -- --check
cargo check --workspace --all-targets --locked
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo test --locked -p cordtui-tui --example design_preview
out="$(mktemp -d)/screens"
scripts/design/capture.sh "$out"
test "$(find "$out" -name '*.cells' | wc -l)" -eq 392
baseline="$PWD/scripts/design/obsidian.sha256"
(cd "$out" && sha256sum --check "$baseline")
git diff --check
git diff --cached --check
```

- **界面变更**按[设计规范](docs/design/system.md)和[验收方法](docs/design/acceptance.md)提供双语、窄屏、键鼠和终端恢复证据。提交脱敏前后图，比较相同负载下的 CPU、RSS 和终端输出。逐项核实视觉差异后再更新相应参考值。
- **运行行为变更**在独立环境中验证成功、失败和恢复路径。使用真实服务时先备份，确认管理路由可用，避免多个进程共用配置或控制套接字。
- **隐私检查**覆盖提交内容、图片、测试夹具和日志。使用 `example.com`、相对路径和生成的样例。不得提交真实订阅、令牌、证书私钥、节点、主机标识或个人路径。

## 提交与许可

采用 Conventional Commits，例如 `fix(tui): preserve drafts after a rejected save`。一个提交聚焦一项可独立验证的变更。

使用 `git commit -s` 添加 DCO 的 `Signed-off-by`。有 AI 协作时，按[署名规则](AGENTS.md#attribution)在同一尾注区添加经核实的 `Co-authored-by`。贡献按 [GPL-3.0-or-later](LICENSE) 发布。引入新依赖或上游材料时更新[第三方声明](THIRD_PARTY_NOTICES.md)。

## 发布维护

上游同步按[兼容性矩阵](docs/compatibility.md)执行。先运行 `python3 -B scripts/compat/test_check.py` 验证失败路径，再用候选包运行正式版契约和本机回环测试。只采用同版本、同架构的完整证据。

发布前核对工作区版本、`Cargo.lock`、中英文安装示例与 [CHANGELOG](CHANGELOG.md)。确认主线 CI 通过、目标标签不存在，再从核验过的提交创建带注释的版本标签。保留已有发布标签和资产。

[Release 工作流](.github/workflows/release.yml)在升级开发分支变更工作区版本、代码、许可或打包脚本时构建候选包。分支构建没有发布权限。归档内容和两程序版本分别在两种原生架构复核，开发分支还会用候选 musl 包执行契约和受控转发测试。正式发布仅由与工作区版本匹配的 `v*.*.*` 标签触发。标签对应的双语说明放在 `docs/releases/<tag>.md`，同名版本已存在时停止。`cargo zigbuild` 构建 x86-64 与 ARM64 各自的 GNU 和 musl 包。每个归档包含 `cordtui`、`cordd`、`LICENSE` 和 `THIRD_PARTY_NOTICES.md`，另有一份 `SHA256SUMS`。

发布后核对版本说明、标签、资产数量与正式版状态。下载归档验证校验和、架构与两个程序的版本。使用上一正式版执行[升级流程](docs/user-guide.md#upgrade)，记录服务、配置、节点选择和实际转发结果。区分模拟器启动检查与真实环境中的业务验证。

用 Python 3.11 及以上版本在与发布标签相同的工作树核对归档。将四个包和清单下载到空目录，运行 `python3 scripts/verify-release.py dist target/verify-native --require-manifest`，输出目录须为全新路径。此命令核对四个清单项、归档结构、架构和许可，并在本机执行对应架构的 GNU、musl 两套程序。另一架构需要独立复验。
