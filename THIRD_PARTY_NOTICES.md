# Third-Party Notices

本项目（`cordtui`）为独立开源软件，采用 `GPL-3.0-or-later` 协议发布，与下列上游项目无官方隶属关系。

## 上游内核与设计参考

- **Concord**
  - Repository: https://github.com/concord-net/concord
  - License: GPL-3.0-or-later
  - 说明：`cordtui` 通过进程边界（原生 IPC 协议）驱动上游 Concord 二进制，不直接修改其源码。当前发布包只包含本项目的两个程序及许可文件。安装脚本单独获取 Concord。若未来捆绑其二进制，应标明对应版本、提交及源代码获取地址。
  - 协议契约测试夹具：`crates/concord-ipc/tests/fixtures/concord_api_schema.json` 来源于上游 `concord-net/concord` 仓库的 `schema/api.json`（commit `7305c410cbba7d09e75aef7f9e74c8cf85f375c3`，`GPL-3.0-or-later`），仅用于本地协议契约测试。
- **FlClash**
  - Repository: https://github.com/concord-net/FlClash
  - License: GPL-3.0
  - 说明：`cordtui` 的页面功能规划与交互体验受 FlClash 启发，未复用其品牌名称、应用图标或官网素材。

## Rust 直接依赖

下表按 Cargo 包的 `license` 字段分组，包含工作区直接使用的第三方 crate。完整依赖版本见 `Cargo.lock`。可用 `cargo metadata --locked --format-version 1` 核对来源和许可证表达式。

| 许可证表达式 | Crate |
| --- | --- |
| `MIT` | `crossterm`、`ratatui`、`rquickjs`、`serde_yaml_ng`、`tokio`、`tokio-util`、`tracing`、`tracing-subscriber` |
| `MIT OR Apache-2.0` | `anyhow`、`async-trait`、`clap`、`futures-util`、`hex`、`hmac`、`rand`、`regex`、`reqwest`、`saphyr-parser`、`serde`、`serde_json`、`sha2`、`thiserror`、`toml`、`unicode-segmentation`、`unicode-width` |
| `Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT` | `rustix` |

配置扩展脚本通过 `rquickjs` 使用 QuickJS-NG（MIT）。各项目的完整许可条件以其源码所附许可文件为准。

## 设计验证工具

- [Pillow](https://github.com/python-pillow/Pillow)（MIT-CMU）仅供开发时将脱敏单元格绘制成 PNG。
- [Fontconfig](https://www.freedesktop.org/wiki/Software/fontconfig/)（MIT 风格许可证）提供本机字体匹配。字体由开发环境提供，仓库不分发字体文件。

这些工具不参与 cordtui 或 cordd 的构建和运行。
