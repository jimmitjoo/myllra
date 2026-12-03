//! The one binary: `kupan serve` runs the server, every other subcommand is the command line.

use std::process::ExitCode;

#[tokio::main]
async fn main() -> ExitCode {
    kupan::cli::run().await
}
