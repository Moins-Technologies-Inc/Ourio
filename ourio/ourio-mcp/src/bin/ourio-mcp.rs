//! `ourio-mcp` stdio JSON-RPC 2.0 MCP server binary.

use std::io;

use anyhow::Result;
use clap::Parser;
use ourio_mcp::cli::{Cli, run_stdio};
use tracing_subscriber::EnvFilter;

fn main() -> Result<()> {
    // MCP stdio reserves stdout exclusively for JSON-RPC frames; logs go to stderr only.
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    let _ = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(io::stderr)
        .with_ansi(false)
        .try_init();

    let cli = Cli::parse();
    run_stdio(&cli)?;
    Ok(())
}
