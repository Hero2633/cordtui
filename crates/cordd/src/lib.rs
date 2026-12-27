//! `cordd` 守护进程核心库（供 `main.rs` 入口与集成测试复用）。

pub mod cli;
pub mod convert;
pub mod core_manager;
pub mod hub;
mod image;
pub mod ledger;
pub mod mitm;
pub mod probe;
pub mod server;
pub mod settings;
pub mod tailnet;
