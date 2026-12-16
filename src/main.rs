//! `crane-cargo` runs cargo test, build and clippy through crane in the Nix sandbox.

mod binaries;
mod call;
mod cargo_args;
mod cli;
mod filter;
mod guard;
mod nix;
mod process;
mod request;
mod working_tree;
mod workspace;

use anyhow::Result;
use clap::Parser;

use cli::{Cli, GuardStep, Invocation};
use request::Subcommand;

fn main() -> Result<()> {
    match Cli::parse().invocation {
        Invocation::Test(args) => call::run(Subcommand::Test, &args.tail()),
        Invocation::Build(args) => call::run(Subcommand::Build, &args.tail()),
        Invocation::Clippy(args) => call::run(Subcommand::Clippy, &args.tail()),
        Invocation::Guard(GuardStep::Record {
            source,
            base_source,
            state,
        }) => guard::record(&source, &base_source, &state),
        Invocation::Guard(GuardStep::Stamp { state, working_dir }) => {
            guard::stamp(&state, &working_dir)
        }
        Invocation::Guard(GuardStep::Precondition { state }) => guard::precondition(&state),
        Invocation::Guard(GuardStep::Verify {
            state,
            messages,
            output,
        }) => guard::verify(&state, &messages, &output),
    }
}
