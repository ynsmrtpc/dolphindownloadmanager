//! Command-line interface for Dolphin Download Manager (`ddm`).

mod cli;
mod commands;
mod progress;

use anyhow::Result;

#[tokio::main]
async fn main() -> Result<()> {
    if std::env::var_os("RUST_LOG").is_some() {
        let _ = tracing_subscriber::fmt()
            .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
            .try_init();
    }

    let args = cli::parse_cli(std::env::args().skip(1))?;
    commands::execute(args).await
}
