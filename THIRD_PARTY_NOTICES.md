# Third-Party Notices

本项目（`cordtui`）为独立开源软件，采用 `GPL-3.0-or-later` 协议发布，与下列上游项目无官方隶属关系。

## 上游内核与设计参考

- **Concord**
  - Repository: https://github.com/concord-net/concord
  - License: GPL-3.0-or-later
  - 说明：`cordtui` 通过进程边界（原生 IPC 协议）驱动上游 Concord 二进制，不直接修改其源码。若发行包附带预编译 `concord` 二进制，将在对应 Release Notes 中注明精确版本号、Commit SHA 及源码获取地址。
  - 协议契约测试夹具：`crates/concord-ipc/tests/fixtures/concord_api_schema.json` 来源于上游 `concord-net/concord` 仓库的 `schema/api.json`（commit `7305c410cbba7d09e75aef7f9e74c8cf85f375c3`，`GPL-3.0-or-later`），仅用于本地协议契约测试。
- **FlClash**
  - Repository: https://github.com/concord-net/FlClash
  - License: GPL-3.0
  - 说明：`cordtui` 的页面功能规划与交互体验受 FlClash 启发，未复用其品牌名称、应用图标或官网素材。

## 核心 Rust 开源依赖

- `regex` (MIT / Apache-2.0)
- `rquickjs` / QuickJS-NG (MIT)
- `saphyr-parser` (MIT / Apache-2.0)
- `ratatui` (MIT)
- `unicode-segmentation` / `unicode-width` (MIT / Apache-2.0)
- `crossterm` (MIT)
- `tokio` / `tokio-util` (MIT)
- `rustix` (MIT / Apache-2.0)
- `async-trait` (MIT / Apache-2.0)
- `futures-util` (MIT / Apache-2.0)
- `reqwest` (MIT / Apache-2.0)
- `serde` / `serde_json` / `serde_yaml_ng` / `toml` (MIT / Apache-2.0)
- `clap` (MIT / Apache-2.0)
- `thiserror` / `anyhow` (MIT / Apache-2.0)
- `hmac` / `sha2` / `hex` / `rand` (MIT / Apache-2.0)
- `tracing` / `tracing-subscriber` (MIT)

## 设计验证工具

- [Pillow](https://github.com/python-pillow/Pillow)（MIT-CMU）仅供开发时将脱敏单元格绘制成 PNG。
- [Fontconfig](https://www.freedesktop.org/wiki/Software/fontconfig/)（MIT 风格许可证）提供本机字体匹配。字体由开发环境提供，仓库不分发字体文件。

这些工具不参与 cordtui 或 cordd 的构建和运行。
