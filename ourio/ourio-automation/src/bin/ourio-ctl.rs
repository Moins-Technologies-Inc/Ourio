//! `ourio-ctl` CLI binary for inspecting and controlling a running Ourio instance.

use anyhow::Result;
use clap::Parser;
use ourio_automation::cli::{Cli, run_cli};

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<()> {
    let cli = Cli::parse();
    let output = run_cli(&cli).await?;
    println!("{output}");
    Ok(())
}
