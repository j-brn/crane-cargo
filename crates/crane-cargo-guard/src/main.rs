//! The guard that runs inside the sandbox when a run inherits a workspace base.

mod build_script;
mod dep_info;
#[cfg(test)]
mod fixture;
mod normalize;
mod precondition;
mod record;
mod report;
mod stamp;
mod state;
mod verify;

use std::path::PathBuf;
use std::process::ExitCode;

use anyhow::Result;
use clap::Parser;

use record::record;
use report::report;
use stamp::stamp;
use verify::verify;

const BASE_NONE_HINT: &str = "with crane-cargo, --base none runs without a workspace base";

/// Checks inside the sandbox that a run may trust the workspace base it inherits.
#[derive(Parser, Debug)]
#[command(name = "crane-cargo-guard")]
struct Cli {
    #[command(subcommand)]
    step: Step,
}

/// A step of the guard.
#[derive(clap::Subcommand, Debug)]
enum Step {
    /// List the paths that differ between the run's source and the base's source.
    Record {
        /// The run's unpacked source tree.
        #[arg(long)]
        source: PathBuf,
        /// The source tree the base was built from.
        #[arg(long)]
        base_source: PathBuf,
        /// The directory that receives the guard's state file.
        #[arg(long)]
        state: PathBuf,
    },
    /// Give the recorded paths a current modification time and fail when an inherited
    /// artifact is too new.
    Stamp {
        /// The directory that holds the guard's state file.
        #[arg(long)]
        state: PathBuf,
        /// The directory cargo runs in.
        #[arg(long)]
        working_dir: PathBuf,
    },
    /// Fail when cargo reported a unit as fresh although one of its inputs was recorded.
    Verify {
        /// The directory that holds the guard's state file.
        #[arg(long)]
        state: PathBuf,
        /// The file that holds cargo's JSON messages.
        #[arg(long)]
        messages: PathBuf,
        /// The empty file to create when the check passes.
        #[arg(long)]
        output: PathBuf,
    },
}

fn main() -> ExitCode {
    match run(Cli::parse().step) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            report(&format!("{error:?}"));

            ExitCode::FAILURE
        }
    }
}

fn run(step: Step) -> Result<()> {
    match step {
        Step::Record {
            source,
            base_source,
            state,
        } => record(&source, &base_source, &state),
        Step::Stamp { state, working_dir } => stamp(&state, &working_dir),
        Step::Verify {
            state,
            messages,
            output,
        } => verify(&state, &messages, &output),
    }
}

#[cfg(test)]
mod tests {
    use clap::CommandFactory;

    use super::Cli;

    #[test]
    fn definitions_are_consistent() {
        Cli::command().debug_assert();
    }
}
