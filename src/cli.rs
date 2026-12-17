//! Command-line definitions of `crane-cargo`.

use std::path::PathBuf;

use clap::{Command, CommandFactory, Parser};

use crate::after_run::{llvm_cov_reports, tarpaulin_reports};
use crate::request::Subcommand;

/// Runs cargo test, build, clippy, doc, llvm-cov and tarpaulin through crane in the Nix sandbox.
#[derive(Parser, Debug)]
#[command(name = "crane-cargo", version, about)]
pub(crate) struct Cli {
    #[command(subcommand)]
    pub(crate) invocation: Invocation,
}

/// The flags that belong to `crane-cargo` itself.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct OwnFlags {
    pub(crate) base: Option<String>,
    pub(crate) changed: bool,
    pub(crate) rerun: bool,
    pub(crate) add_untracked: bool,
}

/// The flag every call subcommand takes and the arguments for cargo. A
/// positional with `allow_hyphen_values` takes precedence over the flags after
/// it, so an own flag behind the first cargo argument lands in `args` and
/// `cargo_args` rejects it. Clap consumes a first `--`, so what follows the
/// separator is a field of its own and `split` puts the separator back.
#[derive(clap::Args, Debug)]
pub(crate) struct CallArgs {
    /// Run git add -N on untracked source files instead of refusing
    #[arg(long, overrides_with = "add_untracked")]
    add_untracked: bool,
    /// Arguments for cargo; the options must come before the first one.
    #[arg(allow_hyphen_values = true, value_name = "ARGS")]
    args: Vec<String>,
    /// Arguments for the cargo tool itself, after a literal `--`.
    #[arg(last = true, value_name = "TOOL_ARGS")]
    rest: Vec<String>,
}

impl CallArgs {
    fn split(self) -> (OwnFlags, Vec<String>) {
        let separator = (!self.rest.is_empty()).then(|| "--".to_owned());
        let own = OwnFlags {
            add_untracked: self.add_untracked,
            ..OwnFlags::default()
        };
        let tail = self.args.into_iter().chain(separator).chain(self.rest);

        (own, tail.collect())
    }
}

/// The arguments of a subcommand that can inherit a base.
#[derive(clap::Args, Debug)]
pub(crate) struct BasedArgs {
    /// Inherit the compiled workspace of this revision
    #[arg(long, value_name = "rev", overrides_with = "base")]
    base: Option<String>,
    #[command(flatten)]
    call: CallArgs,
}

impl BasedArgs {
    fn split(self) -> (OwnFlags, Vec<String>) {
        let (own, tail) = self.call.split();

        (
            OwnFlags {
                base: self.base,
                ..own
            },
            tail,
        )
    }
}

/// The arguments of `crane-cargo test`.
#[derive(clap::Args, Debug)]
pub(crate) struct TestArgs {
    #[command(flatten)]
    based: BasedArgs,
    /// Run only the tests of packages changed since --base, or HEAD
    #[arg(long, overrides_with = "changed")]
    changed: bool,
    /// Run again although the result is cached
    #[arg(long, overrides_with = "rerun")]
    rerun: bool,
}

/// The arguments of `crane-cargo clippy`.
#[derive(clap::Args, Debug)]
pub(crate) struct ClippyArgs {
    #[command(flatten)]
    based: BasedArgs,
    /// Run again although the result is cached
    #[arg(long, overrides_with = "rerun")]
    rerun: bool,
}

/// A subcommand of `crane-cargo` and the hidden guard.
#[derive(clap::Subcommand, Debug)]
pub(crate) enum Invocation {
    /// Run cargo nextest and the doctests through crane.
    #[command(after_help = "Every other argument goes to cargo nextest.")]
    Test(TestArgs),
    /// Build through crane and copy the binaries into the target directory.
    #[command(after_help = "Every other argument goes to cargo build.")]
    Build(BasedArgs),
    /// Run cargo clippy through crane.
    #[command(after_help = "Every other argument goes to cargo clippy.")]
    Clippy(ClippyArgs),
    /// Build the documentation through crane and copy it into the target directory.
    #[command(
        after_help = "Every other argument goes to cargo doc. Dependencies are never documented.\n\
                      The documentation is written to <target>/doc."
    )]
    Doc(CallArgs),
    /// Run cargo llvm-cov through crane and copy the reports into the target directory.
    #[command(
        name = "llvm-cov",
        after_help = format!("Every other argument goes to cargo llvm-cov; a leading nextest runs the tests with cargo nextest.\nThe reports are written to <target>/{}.", llvm_cov_reports())
    )]
    LlvmCov(CallArgs),
    /// Run cargo tarpaulin through crane and copy the reports into the target directory.
    #[command(
        after_help = format!("Every other argument goes to cargo tarpaulin. It runs on x86_64-linux only.\nThe reports are written to <target>/{}.", tarpaulin_reports())
    )]
    Tarpaulin(CallArgs),
    /// Run a step of the guard inside the sandbox.
    #[command(hide = true, subcommand)]
    Guard(GuardStep),
}

impl Invocation {
    /// The subcommand of a call with its own flags and the arguments for
    /// cargo, with their `--` separator; a guard step comes back unchanged.
    pub(crate) fn split(self) -> Result<(Subcommand, OwnFlags, Vec<String>), GuardStep> {
        let (subcommand, (own, tail), changed, rerun) = match self {
            Self::Test(args) => (
                Subcommand::Test,
                args.based.split(),
                args.changed,
                args.rerun,
            ),
            Self::Build(args) => (Subcommand::Build, args.split(), false, false),
            Self::Clippy(args) => (Subcommand::Clippy, args.based.split(), false, args.rerun),
            Self::Doc(call) => (Subcommand::Doc, call.split(), false, false),
            Self::LlvmCov(call) => (Subcommand::LlvmCov, call.split(), false, false),
            Self::Tarpaulin(call) => (Subcommand::Tarpaulin, call.split(), false, false),
            Self::Guard(step) => return Err(step),
        };
        let own = OwnFlags {
            changed,
            rerun,
            ..own
        };

        Ok((subcommand, own, tail))
    }
}

/// Whether `name` is a long option of a call subcommand and, if so, whether
/// `subcommand` takes it.
pub(crate) fn own_flag(subcommand: Subcommand, name: &str) -> Option<bool> {
    let long = name.strip_prefix("--")?;
    let command = Cli::command();
    let takers: Vec<&str> = command
        .get_subcommands()
        .filter(|call| call.get_arguments().any(|arg| arg.get_long() == Some(long)))
        .map(Command::get_name)
        .collect();

    (!takers.is_empty()).then(|| takers.contains(&subcommand.name()))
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

    use super::{Cli, OwnFlags, own_flag};
    use crate::cargo_args::Parsed;
    use crate::request::Subcommand;

    #[test]
    fn definitions_are_consistent() {
        Cli::command().debug_assert();
    }

    fn split(argv: &[&str]) -> (Subcommand, OwnFlags, Vec<String>) {
        Cli::try_parse_from(argv)
            .expect("arguments parse")
            .invocation
            .split()
            .expect("a call subcommand")
    }

    fn error(argv: &[&str]) -> String {
        Cli::try_parse_from(argv)
            .expect_err("arguments are rejected")
            .to_string()
    }

    fn rejection(argv: &[&str]) -> String {
        let (subcommand, _, tail) = split(argv);

        Parsed::parse(subcommand, &tail)
            .expect_err("rejected")
            .to_string()
    }

    #[test]
    fn own_flags_before_the_cargo_arguments_parse() {
        let (subcommand, own, tail) = split(&[
            "crane-cargo",
            "test",
            "--base",
            "HEAD",
            "--changed",
            "--rerun",
            "--add-untracked",
            "-p",
            "x",
        ]);

        assert_eq!(subcommand, Subcommand::Test);
        assert_eq!(
            own,
            OwnFlags {
                base: Some("HEAD".into()),
                changed: true,
                rerun: true,
                add_untracked: true,
            }
        );
        assert_eq!(tail, ["-p", "x"]);
    }

    #[test]
    fn base_takes_an_equals_form() {
        let (_, own, tail) = split(&["crane-cargo", "build", "--base=abc", "--release"]);

        assert_eq!(own.base.as_deref(), Some("abc"));
        assert_eq!(tail, ["--release"]);
    }

    #[test]
    fn base_value_must_not_look_like_a_flag() {
        assert!(error(&["crane-cargo", "test", "--base", "--rerun"]).contains("--base"));
    }

    #[test]
    fn a_repeated_own_flag_is_not_an_error() {
        let (_, own, _) = split(&["crane-cargo", "test", "--rerun", "--rerun", "--changed"]);
        assert!(own.rerun && own.changed);

        let (_, own, _) = split(&["crane-cargo", "test", "--base", "a", "--base=b"]);
        assert_eq!(own.base.as_deref(), Some("b"));

        let (_, own, _) = split(&["crane-cargo", "build", "--add-untracked", "--add-untracked"]);
        assert!(own.add_untracked);
    }

    #[test]
    fn flags_after_the_first_cargo_argument_are_handed_over() {
        let (_, own, tail) = split(&["crane-cargo", "test", "-p", "x", "--rerun", "--base=HEAD"]);

        assert_eq!(own, OwnFlags::default());
        assert_eq!(tail, ["-p", "x", "--rerun", "--base=HEAD"]);
    }

    #[test]
    fn an_own_flag_after_the_first_cargo_argument_is_rejected() {
        assert_eq!(
            rejection(&["crane-cargo", "test", "-p", "x", "--rerun"]),
            "--rerun must come before the first cargo argument"
        );
        assert_eq!(
            rejection(&["crane-cargo", "build", "-p", "x", "--base=HEAD"]),
            "--base must come before the first cargo argument"
        );
    }

    #[test]
    fn flags_a_subcommand_lacks_are_rejected_at_any_position() {
        for (argv, message) in [
            (
                &["crane-cargo", "build", "--changed"][..],
                "build does not take --changed",
            ),
            (
                &["crane-cargo", "build", "--rerun"],
                "build does not take --rerun",
            ),
            (
                &["crane-cargo", "clippy", "--changed"],
                "clippy does not take --changed",
            ),
            (
                &["crane-cargo", "doc", "--base", "x"],
                "doc does not take --base",
            ),
            (
                &["crane-cargo", "llvm-cov", "--rerun"],
                "llvm-cov does not take --rerun",
            ),
            (
                &["crane-cargo", "tarpaulin", "--changed"],
                "tarpaulin does not take --changed",
            ),
            (
                &["crane-cargo", "build", "-p", "x", "--changed"],
                "build does not take --changed",
            ),
        ] {
            assert_eq!(rejection(argv), message, "{argv:?}");
        }
    }

    #[test]
    fn own_flags_after_the_separator_pass_through() {
        let (_, own, tail) = split(&["crane-cargo", "build", "--", "--rerun", "--base", "x"]);
        let parsed =
            Parsed::parse(Subcommand::Build, &tail).expect("tool arguments are not scanned");

        assert_eq!(own, OwnFlags::default());
        assert_eq!(parsed.cargo_args, ["--", "--rerun", "--base", "x"]);
    }

    #[test]
    fn separator_stays_in_the_list() {
        let (_, _, tail) = split(&["crane-cargo", "test", "-p", "x", "--", "--nocapture"]);

        assert_eq!(tail, ["-p", "x", "--", "--nocapture"]);
    }

    #[test]
    fn a_leading_separator_stays_in_the_list() {
        let (_, own, tail) = split(&["crane-cargo", "test", "--rerun", "--", "--rerun"]);

        assert!(own.rerun);
        assert_eq!(tail, ["--", "--rerun"]);
        assert_eq!(
            split(&["crane-cargo", "clippy", "--", "-D", "warnings"]).2,
            ["--", "-D", "warnings"]
        );
    }

    #[test]
    fn help_and_the_flag_lookup_agree_on_the_flags_of_each_subcommand() {
        for (subcommand, flags) in [
            (
                Subcommand::Test,
                &["--base", "--changed", "--rerun", "--add-untracked"][..],
            ),
            (Subcommand::Build, &["--base", "--add-untracked"]),
            (
                Subcommand::Clippy,
                &["--base", "--rerun", "--add-untracked"],
            ),
            (Subcommand::Doc, &["--add-untracked"]),
            (Subcommand::LlvmCov, &["--add-untracked"]),
            (Subcommand::Tarpaulin, &["--add-untracked"]),
        ] {
            let help = error(&["crane-cargo", subcommand.name(), "--help"]);

            for flag in ["--base", "--changed", "--rerun", "--add-untracked"] {
                let takes = flags.contains(&flag);

                assert_eq!(help.contains(flag), takes, "{subcommand:?} {flag}");
                assert_eq!(
                    own_flag(subcommand, flag),
                    Some(takes),
                    "{subcommand:?} {flag}"
                );
            }
        }

        assert_eq!(own_flag(Subcommand::Test, "--release"), None);
        assert_eq!(own_flag(Subcommand::Test, "-p"), None);
    }
}
