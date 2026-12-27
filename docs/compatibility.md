# Concord 兼容性矩阵

[版本管理](version-management.md) · [控制协议](concord-protocol.md) · [上游验证工作流](https://github.com/Hero2633/cordtui/actions/workflows/concord.yml)

客户端按配套程序版本、内核正式标签和 Linux 架构查找[随发行版交付的矩阵](../crates/domain/src/compatibility.rs)。没有精确匹配时按待验证处理，数字构建号不可省略。自动升级和关于页的全部升级只选已验证内核。已知不兼容的组合在界面中显示原因及所需版本，显式 CLI 选版供维护者控制安装或回退。

| cordtui 与 cordd | Concord | 架构 | 结果与范围 |
| --- | --- | --- | --- |
| v0.1.4 候选 musl 包 | v0.1.1+3 | x86-64、ARM64 | [两个原生架构独立验证](https://github.com/Hero2633/cordtui/actions/runs/52073275227)。协议、启动、加载配置、重启、手选、HTTP 和 SOCKS5，内核为 GNU 版 |
| v0.1.3 候选 musl 包 | v0.1.1+3 | x86-64 | 已验证。两个内核归档和独立程序摘要、GNU 内核运行、协议、加载配置、重启、手选、HTTP 与 SOCKS5 |
| v0.1.3 候选 musl 包 | v0.1.1+3 | ARM64 | 已验证。原生 ARM64 执行与上行相同的全部检查 |
| v0.1.2 正式 musl 包 | v0.1.1+3 | x86-64 | 已验证。两个内核归档及独立程序摘要，GNU 内核运行、原生 IPC、受控配置、重启恢复、HTTP 与 SOCKS5。见下方复验命令 |

v0.1.3 的[首次双架构验证](https://github.com/Hero2633/cordtui/actions/runs/52055440820)对应提交 [ce9b4c4](https://github.com/Hero2633/cordtui/commit/ce9b4c4edb8394d0645ddd956e60b15bd8dbb7c2)。写入矩阵后，[4ad7020 的四包构建和原生复验](https://github.com/Hero2633/cordtui/actions/runs/52057427349)再次通过。两个架构的 GNU 与 musl 配套程序均已运行 `--version`。兼容性报告分别来自两个原生架构，均使用 musl 配套程序与 GNU 内核。两次验证的上游提交、接口定义摘要、包摘要、协议和运行结果逐项一致。服务管理、TUN 与旧系统独立运行库另见[升级实测](design/vm-checks.md#upgrade-013)。

## 如何复验

使用 Python 3.10 或以上版本、Linux、稳定版 Rust 和 curl。以下命令只在临时目录运行独立服务，不读取用户订阅，不开启 TUN，不申请管理员权限。将 `BIN_DIR` 指向已核验的对应发行包目录即可复验正式组合。也可用开发构建排查下一版本的适配问题，报告中的版本来自实际运行程序。

```bash
cargo build --locked -p cordtui-app -p cordtui-cordd
BIN_DIR=target/debug
python3 -B scripts/compat/test_check.py
report="$(mktemp -d)/compatibility.json"
python3 -B scripts/compat/check.py --bin-dir "$BIN_DIR" --report "$report"
```

1. 从官方最新正式发布获取标签，拒绝草稿、预发布和非数字版本。逐层解析附注标签，固定提交后再读取该提交的 `schema/api.json`。按当前架构分别核对 GNU 和 musl 的归档、独立程序摘要和 ELF 架构。
2. 先测试原始夹具，再用独立路径运行同一组契约测试。基线文件保持不变。v0.1.1+3 对应提交 [fcd534e](https://github.com/concord-net/concord/tree/fcd534e14290150415c52bff02509ad330499105)，相对于 [7305c41](https://github.com/concord-net/concord/tree/7305c410cbba7d09e75aef7f9e74c8cf85f375c3) 新增 3 个方法，缺失 0 个方法。两次各 5 项契约测试均通过。新增方法不代表已实现对应功能。
3. 对 GNU 内核执行 `-t`，启动独立守护进程并加载合成配置，手选 DIRECT。重启前后确认引擎、实际版本、组选择和混合端口，通过两种协议请求受控回环服务。两次都须返回 204 且命中本次监听器。验证范围不含其他架构、其他内核运行库、外部账号和公网线路。
4. 失败用例通过删除临时接口定义中的 `core.hello` 复现不兼容，确认基线仍通过。模拟网络异常、错误校验项、草稿和预发布均不能产生通过结果。

## 证据更新

[只读工作流](../.github/workflows/concord.yml)每天 UTC 04:23 运行一次，也可手动触发。x86-64 与 ARM64 分开执行。报告只包含版本、提交、平台、步骤、方法差异数量、公开摘要、验证范围和结论。报告写到新文件，工作流不改写仓库、发布版本或操作用户服务。

- `verified` 需要资产、契约和实际运行全部通过。开发分支的结果需用候选包复验后才可用于正式组合。
- `incompatible` 需要基线通过且同一上游契约失败可复现。运行或配置回归由维护者复验后记录具体原因和可用组合。
- `check_failed` 表示网络、资源、环境或未确认的运行失败，保留上次通过的证据。首次发现但尚未完成验证的版本保持待验证。

维护者在发布分支核对提交、实际包版本、架构与测试范围，同步更新本表和内置矩阵，随受信任的发布流程交付。应用不读取任意远程脚本或直接采用未审查的 CI 结果。旧版本看不到后续新组合时，可先升级配套程序。撤回有问题的推荐应删除对应行或记录可复现的回归，重新验证并发布修订版。
