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
mod install;
mod nix;
mod nix_build;
mod plan_record;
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

use cli::{Cli, FirstArgument};
use real_cargo::Reason;

fn main() -> ExitCode {
    let code = match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            nix_build::print_error(&error);

            ExitCode::FAILURE
        }
    };

    terminal::clear_status();

    code
}

fn run() -> Result<()> {
    let reason = match FirstArgument::of(env::args_os().nth(1).as_deref()) {
        FirstArgument::Call => None,
        FirstArgument::TopLevel => Some(Reason::TopLevel),
        FirstArgument::Unknown => Some(Reason::UnknownSubcommand),
    };

    if let Some(reason) = reason {
        real_cargo::hand_over(reason)?;
    }

    let (subcommand, own, tail) = Cli::parse().invocation.split();

    call::run(subcommand, own, &tail)
}
