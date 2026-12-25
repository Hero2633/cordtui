# Changelog

本项目变更记录遵循 [Keep a Changelog](https://keepachangelog.com/zh-CN/1.1.0/) 规范，版本号遵循 [语义化版本（SemVer）](https://semver.org/lang/zh-CN/)。

## [Unreleased]

> 当前为 Phase 0 架构设计与目录骨架阶段，尚未发布可运行版本。

### Added
- 完成项目规划、架构设计、实现方案、Concord 协议速查（锚定上游 `0.1.1` 开发快照 commit `7305c410`）、快捷键规范与 `AGENTS.md`。
- 初始化 Rust Cargo Workspace 骨架（`domain`、`backend-rest`、`profile-store`、`tui`、`app`）。
- 添加 `systemd` 部署模板（含 `concord.service`、`cordtui-update.timer` 与配套 `cordtui-update.service`）及 GitHub Actions CI / Release 工作流。
