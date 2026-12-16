//! `crane-cargo` runs cargo test, build and clippy through crane in the Nix sandbox.

mod cli;
mod guard;

use anyhow::{Result, bail};
use clap::Parser;

use cli::{Cli, GuardStep, Subcommand};

fn main() -> Result<()> {
    match Cli::parse().subcommand {
        Subcommand::Test => bail!("crane-cargo test is not implemented"),
        Subcommand::Build => bail!("crane-cargo build is not implemented"),
        Subcommand::Clippy => bail!("crane-cargo clippy is not implemented"),
        Subcommand::Guard(GuardStep::Record) => guard::record(),
        Subcommand::Guard(GuardStep::Stamp) => guard::stamp(),
        Subcommand::Guard(GuardStep::Precondition) => guard::precondition(),
        Subcommand::Guard(GuardStep::Verify) => guard::verify(),
    }
}
