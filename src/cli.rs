//! Command-line definitions of `crane-cargo`.

use std::path::PathBuf;

use clap::Parser;

const TEST_FLAGS: &str = "\
Own flags, accepted anywhere before a literal `--`:
  --base <rev>      Inherit the compiled workspace of this revision
  --changed         Run only the tests of packages changed since --base, or HEAD
  --rerun           Run again although the result is cached
  --add-untracked   Run git add -N on untracked source files instead of refusing

Every other argument goes to cargo nextest.";

const BUILD_FLAGS: &str = "\
Own flags, accepted anywhere before a literal `--`:
  --base <rev>      Inherit the compiled workspace of this revision
  --add-untracked   Run git add -N on untracked source files instead of refusing

Every other argument goes to cargo build.";

const CLIPPY_FLAGS: &str = "\
Own flags, accepted anywhere before a literal `--`:
  --base <rev>      Inherit the compiled workspace of this revision
  --rerun           Run again although the result is cached
  --add-untracked   Run git add -N on untracked source files instead of refusing

Every other argument goes to cargo clippy.";

/// Runs cargo test, build and clippy through crane in the Nix sandbox.
#[derive(Parser, Debug)]
#[command(name = "crane-cargo", version, about)]
pub(crate) struct Cli {
    #[command(subcommand)]
    pub(crate) invocation: Invocation,
}

/// The arguments after a subcommand. Own flags may follow the first cargo
/// argument, which clap cannot express, so it hands over the whole list and
/// `cargo_args` reads it. Clap consumes a first `--`, so what follows the
/// separator is a field of its own and `tail` puts the separator back.
#[derive(clap::Args, Debug)]
pub(crate) struct CallArgs {
    /// Own flags and cargo's arguments.
    #[arg(allow_hyphen_values = true, value_name = "ARGS")]
    args: Vec<String>,
    /// Arguments for the cargo tool itself, after a literal `--`.
    #[arg(last = true, value_name = "TOOL_ARGS")]
    rest: Vec<String>,
}

impl CallArgs {
    /// The arguments as typed, with the `--` that separates the tool's arguments.
    pub(crate) fn tail(&self) -> Vec<String> {
        let separator = (!self.rest.is_empty()).then(|| "--".to_owned());

        self.args
            .iter()
            .cloned()
            .chain(separator)
            .chain(self.rest.iter().cloned())
            .collect()
    }
}

/// A subcommand of `crane-cargo` and the hidden guard.
#[derive(clap::Subcommand, Debug)]
pub(crate) enum Invocation {
    /// Run cargo nextest and the doctests through crane.
    #[command(
        override_usage = "crane-cargo test [--base <rev>] [--changed] [--rerun] [--add-untracked] [cargo nextest args]",
        after_help = TEST_FLAGS
    )]
    Test(CallArgs),
    /// Build through crane and copy the binaries into the target directory.
    #[command(
        override_usage = "crane-cargo build [--base <rev>] [--add-untracked] [cargo build args]",
        after_help = BUILD_FLAGS
    )]
    Build(CallArgs),
    /// Run cargo clippy through crane.
    #[command(
        override_usage = "crane-cargo clippy [--base <rev>] [--rerun] [--add-untracked] [cargo clippy args]",
        after_help = CLIPPY_FLAGS
    )]
    Clippy(CallArgs),
    /// Run a step of the guard inside the sandbox.
    #[command(hide = true, subcommand)]
    Guard(GuardStep),
}

/// A step of the guard that runs inside the sandbox.
#[derive(clap::Subcommand, Debug)]
pub(crate) enum GuardStep {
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
    /// Give the recorded paths a current modification time.
    Stamp {
        /// The directory that holds the guard's state file.
        #[arg(long)]
        state: PathBuf,
        /// The directory cargo runs in.
        #[arg(long)]
        working_dir: PathBuf,
    },
    /// Fail when the inherited artifacts are not older than every stamped path.
    Precondition {
        /// The directory that holds the guard's state file.
        #[arg(long)]
        state: PathBuf,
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

#[cfg(test)]
mod tests {
    use clap::{CommandFactory, Parser};

    use super::{Cli, Invocation};
    use crate::cargo_args::Parsed;
    use crate::request::Subcommand;

    #[test]
    fn definitions_are_consistent() {
        Cli::command().debug_assert();
    }

    fn tail(argv: &[&str]) -> Vec<String> {
        let cli = Cli::try_parse_from(argv).expect("arguments parse");

        match cli.invocation {
            Invocation::Test(call) | Invocation::Build(call) | Invocation::Clippy(call) => {
                call.tail()
            }
            Invocation::Guard(_) => unreachable!("not a call subcommand"),
        }
    }

    #[test]
    fn flags_after_the_first_cargo_argument_are_handed_over() {
        let args = tail(&["crane-cargo", "test", "-p", "x", "--rerun", "--base=HEAD"]);

        assert_eq!(args, ["-p", "x", "--rerun", "--base=HEAD"]);
    }

    #[test]
    fn separator_stays_in_the_list() {
        let args = tail(&["crane-cargo", "test", "-p", "x", "--", "--nocapture"]);

        assert_eq!(args, ["-p", "x", "--", "--nocapture"]);
    }

    #[test]
    fn a_leading_separator_stays_in_the_list() {
        assert_eq!(
            tail(&["crane-cargo", "test", "--", "--rerun"]),
            ["--", "--rerun"]
        );
        assert_eq!(
            tail(&["crane-cargo", "clippy", "--", "-D", "warnings"]),
            ["--", "-D", "warnings"]
        );
    }

    #[test]
    fn help_lists_exactly_the_own_flags_the_scan_accepts() {
        let command = Cli::command();

        for subcommand in [Subcommand::Test, Subcommand::Build, Subcommand::Clippy] {
            let help = command
                .find_subcommand(subcommand.name())
                .and_then(|sub| sub.get_after_help())
                .expect("subcommand has flag help")
                .to_string();

            for flag in ["--base=x", "--changed", "--rerun", "--add-untracked"] {
                let name = flag.split('=').next().expect("a name");
                let accepted = Parsed::parse(subcommand, &[flag.to_owned()]).is_ok();

                assert_eq!(
                    help.contains(name),
                    accepted,
                    "{} and {name}",
                    subcommand.name()
                );
            }
        }
    }

    #[test]
    fn help_documents_the_own_flags() {
        let err = Cli::try_parse_from(["crane-cargo", "test", "--help"]).expect_err("help exits");
        assert!(err.to_string().contains("--add-untracked"));
    }
}
