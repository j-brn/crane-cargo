//! `crane-cargo` runs cargo test, build, clippy, doc, llvm-cov and tarpaulin through crane in the
//! Nix sandbox.

mod after_run;
mod base_choice;
mod call;
mod cargo_args;
mod cli;
mod filter;
mod guard;
mod install;
mod nix;
mod process;
mod recorded_base;
mod request;
mod run_lock;
mod working_tree;
mod workspace;

use anyhow::Result;
use clap::Parser;

use cli::{Cli, GuardStep};

fn main() -> Result<()> {
    match Cli::parse().invocation.split() {
        Ok((subcommand, own, tail)) => call::run(subcommand, own, &tail),
        Err(GuardStep::Record {
            source,
            base_source,
            state,
        }) => guard::record(&source, &base_source, &state),
        Err(GuardStep::Stamp { state, working_dir }) => guard::stamp(&state, &working_dir),
        Err(GuardStep::Precondition { state }) => guard::precondition(&state),
        Err(GuardStep::Verify {
            state,
            messages,
            output,
        }) => guard::verify(&state, &messages, &output),
    }
}
