//! `crane-cargo` runs cargo test, build, run, check, clippy, doc, llvm-cov and tarpaulin through
//! crane in the Nix sandbox.

mod after_run;
mod base_candidates;
mod base_choice;
mod cache_dir;
mod call;
mod cargo_args;
mod cargo_output;
mod cli;
mod derivation;
mod filter;
mod guard;
mod install;
mod nix;
mod nix_build;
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
use std::process::ExitCode;

use anyhow::Result;
use clap::Parser;

use cli::{Cli, FirstArgument, GuardStep};
use real_cargo::Reason;

fn main() -> ExitCode {
    let code = run().unwrap_or_else(|error| {
        nix_build::print_error(&error);

        ExitCode::FAILURE
    });

    terminal::clear_status();

    code
}

fn run() -> Result<ExitCode> {
    let reason = match FirstArgument::of(env::args_os().nth(1).as_deref()) {
        FirstArgument::Guard | FirstArgument::Call => None,
        FirstArgument::TopLevel => Some(Reason::TopLevel),
        FirstArgument::Unknown => Some(Reason::UnknownSubcommand),
    };

    if let Some(reason) = reason {
        real_cargo::hand_over(reason)?;
    }

    match Cli::parse().invocation.split() {
        Ok((subcommand, own, tail)) => call::run(subcommand, own, &tail)?,
        Err(step) => {
            if let Err(error) = guard_step(step) {
                guard::report(&format!("{error:?}"));

                return Ok(ExitCode::FAILURE);
            }
        }
    }

    Ok(ExitCode::SUCCESS)
}

fn guard_step(step: GuardStep) -> Result<()> {
    match step {
        GuardStep::Record {
            source,
            base_source,
            state,
        } => guard::record(&source, &base_source, &state),
        GuardStep::Stamp { state, working_dir } => guard::stamp(&state, &working_dir),
        GuardStep::Precondition { state } => guard::precondition(&state),
        GuardStep::Verify {
            state,
            messages,
            output,
        } => guard::verify(&state, &messages, &output),
    }
}
