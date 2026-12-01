//! `opskit`: monitoring, debugging (query, antrean, cache, log), dan deploy untuk aplikasi yang
//! dijelaskan `ops.toml`. Lihat docs/ops.md.

mod cli;
mod error;
mod fmt;
mod tui;
mod web;

use std::process::ExitCode;

use clap::Parser;

#[tokio::main]
async fn main() -> ExitCode {
    let args = cli::Cli::parse();
    match cli::run(args).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(error::AppError::Unhealthy) => ExitCode::FAILURE,
        Err(e) => {
            eprintln!("opskit: {e}");
            ExitCode::FAILURE
        }
    }
}
