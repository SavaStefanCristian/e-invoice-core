//! Standalone CLI binary for `e-invoice-core`.

use clap::Parser;

/// EU e-invoice compiler and compliance validator CLI.
#[derive(Debug, Parser)]
#[command(name = "e-invoice", version, about)]
struct Cli {}

fn main() {
    let _cli = Cli::parse();
}
