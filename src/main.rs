//! `crane-cargo` runs cargo test, build, run, check, clippy, doc, llvm-cov and tarpaulin through
//! crane in the Nix sandbox.

mod after_run;
mod base_candidates;
mod base_choice;
mod cache_dir;
mod call;
mod cargo_args;
mod cli;
mod derivation;
mod filter;
mod guard;
mod install;
mod nix;
mod process;
mod real_cargo;
mod record_file;
mod recorded_base;
mod recorded_plan;
mod request;
mod run_lock;
mod terminal;
mod tree_bases;
mod working_tree;
mod workspace;

use std::env;

use anyhow::Result;
use clap::Parser;

use cli::{Cli, FirstArgument, GuardStep};
use real_cargo::Reason;

fn main() -> Result<()> {
    let reason = match FirstArgument::of(env::args_os().nth(1).as_deref()) {
        FirstArgument::Guard | FirstArgument::Call => None,
        FirstArgument::TopLevel => Some(Reason::TopLevel),
        FirstArgument::Unknown => Some(Reason::UnknownSubcommand),
    };

    if let Some(reason) = reason {
        real_cargo::hand_over(reason)?;
    }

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
