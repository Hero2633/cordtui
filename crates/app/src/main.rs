//! `cordtui` 可执行文件入口：负责解析 CLI 参数、加载配置并委派至 `cordtui_app::run`。

use anyhow::Result;
use clap::Parser;
use cordtui_app::cli::Cli;

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();
    cordtui_app::run(cli).await
}
