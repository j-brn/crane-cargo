//! Command-line definitions of `crane-cargo`.

use std::ffi::OsStr;
use std::iter;
use std::path::PathBuf;

use clap::{ArgAction, Command, CommandFactory, Parser};

use crate::after_run::{llvm_cov_reports, tarpaulin_reports};
use crate::request::Subcommand;

const GUARD: &str = "guard";

/// Runs cargo test, build, run, check, clippy, doc, llvm-cov and tarpaulin through crane in the
/// Nix sandbox.
#[derive(Parser, Debug)]
#[command(name = "crane-cargo", version, about)]
pub(crate) struct Cli {
    #[command(subcommand)]
    pub(crate) invocation: Invocation,
}

/// What `--base` asks for, with the revision as given or, once resolved, as
/// its workspace base.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) enum BaseFlag<R = String> {
    /// No `--base`: the call picks a base itself.
    #[default]
    Automatic,
    /// `--base none`: no workspace base.
    None,
    /// `--base <rev>`.
    Revision(R),
}

impl From<Option<String>> for BaseFlag {
    fn from(flag: Option<String>) -> Self {
        match flag {
            None => Self::Automatic,
            Some(text) if text == "none" => Self::None,
            Some(revision) => Self::Revision(revision),
        }
    }
}

/// The flags that belong to `crane-cargo` itself.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct OwnFlags<R = String> {
    pub(crate) base: BaseFlag<R>,
    pub(crate) changed: bool,
    pub(crate) rerun: bool,
    pub(crate) add_untracked: bool,
    pub(crate) evaluate: bool,
}

/// The flags every call subcommand takes and the arguments for cargo. A
/// positional with `allow_hyphen_values` takes precedence over the flags after
/// it, so an own flag behind the first cargo argument lands in `args` and
/// `cargo_args` rejects it. Clap consumes a first `--`, so what follows the
/// separator is a field of its own and `split` puts the separator back.
#[derive(clap::Args, Debug)]
pub(crate) struct CallArgs {
    /// Run git add -N on untracked source files instead of refusing
    #[arg(long, overrides_with = "add_untracked")]
    add_untracked: bool,
    /// Evaluate the plan again instead of reusing a recorded one
    #[arg(long, overrides_with = "evaluate")]
    evaluate: bool,
    /// Print the whole output, nix's included; -vv also passes -vv to cargo
    #[arg(short, long, action = ArgAction::Count)]
    verbose: u8,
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
            evaluate: self.evaluate,
            ..OwnFlags::default()
        };
        let tail = iter::repeat_n("-v".to_owned(), self.verbose.into())
            .chain(self.args)
            .chain(separator)
            .chain(self.rest);

        (own, tail.collect())
    }
}

/// The arguments of a subcommand that can inherit a base.
#[derive(clap::Args, Debug)]
pub(crate) struct BasedArgs {
    /// Inherit the compiled workspace of this revision; none means no workspace base, and without the flag one is picked automatically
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
                base: BaseFlag::from(self.base),
                ..own
            },
            tail,
        )
    }
}

/// The flag of a subcommand whose passing result is cached.
#[derive(clap::Args, Debug)]
pub(crate) struct RerunArgs {
    /// Run again although the result is cached
    #[arg(long, overrides_with = "rerun")]
    rerun: bool,
}

/// The arguments of `crane-cargo test`.
#[derive(clap::Args, Debug)]
pub(crate) struct TestArgs {
    #[command(flatten)]
    based: BasedArgs,
    /// Run only the tests of packages changed since --base, or HEAD
    #[arg(long, overrides_with = "changed")]
    changed: bool,
    #[command(flatten)]
    rerun: RerunArgs,
}

/// The arguments of `crane-cargo clippy`.
#[derive(clap::Args, Debug)]
pub(crate) struct ClippyArgs {
    #[command(flatten)]
    based: BasedArgs,
    #[command(flatten)]
    rerun: RerunArgs,
}

/// The arguments of `crane-cargo check`.
#[derive(clap::Args, Debug)]
pub(crate) struct CheckArgs {
    #[command(flatten)]
    call: CallArgs,
    #[command(flatten)]
    rerun: RerunArgs,
}

/// A subcommand of `crane-cargo` and the hidden guard.
#[derive(clap::Subcommand, Debug)]
pub(crate) enum Invocation {
    /// Run cargo nextest and the doctests through crane.
    #[command(
        name = Subcommand::Test.name(),
        visible_alias = "t",
        after_help = "Every other argument goes to cargo nextest."
    )]
    Test(TestArgs),
    /// Build through crane and copy the binaries into the target directory.
    #[command(
        name = Subcommand::Build.name(),
        visible_alias = "b",
        after_help = "Every other argument goes to cargo build."
    )]
    Build(BasedArgs),
    /// Build one binary through crane, copy it into the target directory and run it.
    #[command(
        name = Subcommand::Run.name(),
        visible_alias = "r",
        after_help = "Every other argument goes to cargo run. The program's arguments start at the\n\
                      first argument that is not a flag, or after a literal --."
    )]
    Run(BasedArgs),
    /// Run cargo clippy through crane.
    #[command(
        name = Subcommand::Clippy.name(),
        after_help = "Every other argument goes to cargo clippy."
    )]
    Clippy(ClippyArgs),
    /// Run cargo check through crane on the compiled dependencies.
    #[command(
        name = Subcommand::Check.name(),
        visible_alias = "c",
        after_help = "Every other argument goes to cargo check."
    )]
    Check(CheckArgs),
    /// Build the documentation through crane and copy it into the target directory.
    #[command(
        name = Subcommand::Doc.name(),
        visible_alias = "d",
        after_help = "Every other argument goes to cargo doc. Dependencies are never documented.\n\
                      The documentation is written to <target>/doc."
    )]
    Doc(CallArgs),
    /// Run cargo llvm-cov through crane and copy the reports into the target directory.
    #[command(
        name = Subcommand::LlvmCov.name(),
        after_help = format!("Every other argument goes to cargo llvm-cov; a leading nextest runs the tests with cargo nextest.\nThe reports are written to <target>/{}.", llvm_cov_reports())
    )]
    LlvmCov(CallArgs),
    /// Run cargo tarpaulin through crane and copy the reports into the target directory.
    #[command(
        name = Subcommand::Tarpaulin.name(),
        after_help = format!("Every other argument goes to cargo tarpaulin. It runs on x86_64-linux only.\nThe reports are written to <target>/{}.", tarpaulin_reports())
    )]
    Tarpaulin(CallArgs),
    /// Run a step of the guard inside the sandbox.
    #[command(name = GUARD, hide = true, subcommand)]
    Guard(GuardStep),
}

/// What the first argument after the program name names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FirstArgument {
    /// The hidden guard.
    Guard,
    /// A call subcommand or its short form.
    Call,
    /// No argument, a flag, or `help`.
    TopLevel,
    /// Anything else.
    Unknown,
}

impl FirstArgument {
    /// The class of `argument`, looked up in the subcommands clap knows.
    pub(crate) fn of(argument: Option<&OsStr>) -> Self {
        let Some(argument) = argument else {
            return Self::TopLevel;
        };

        if argument.as_encoded_bytes().starts_with(b"-") {
            return Self::TopLevel;
        }

        let mut command = Cli::command();
        command.build();

        match command.find_subcommand(argument).map(Command::get_name) {
            None => Self::Unknown,
            Some("help") => Self::TopLevel,
            Some(GUARD) => Self::Guard,
            Some(_) => Self::Call,
        }
    }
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
                args.rerun.rerun,
            ),
            Self::Build(args) => (Subcommand::Build, args.split(), false, false),
            Self::Run(args) => (Subcommand::Run, args.split(), false, false),
            Self::Clippy(args) => (
                Subcommand::Clippy,
                args.based.split(),
                false,
                args.rerun.rerun,
            ),
            Self::Check(args) => (
                Subcommand::Check,
                args.call.split(),
                false,
                args.rerun.rerun,
            ),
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
    use std::ffi::OsStr;

    use clap::{CommandFactory, Parser};

    use super::{BaseFlag, Cli, FirstArgument, OwnFlags, own_flag};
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

    #[test]
    fn base_none_and_an_absent_base_are_not_revisions() {
        assert_eq!(
            split(&["crane-cargo", "clippy", "--base", "none"]).1.base,
            BaseFlag::None
        );
        assert_eq!(split(&["crane-cargo", "test"]).1.base, BaseFlag::Automatic);
        assert_eq!(
            split(&["crane-cargo", "build", "--base=refs/heads/none"])
                .1
                .base,
            BaseFlag::Revision("refs/heads/none".into())
        );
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
            "--evaluate",
            "--verbose",
            "-p",
            "x",
        ]);

        assert_eq!(subcommand, Subcommand::Test);
        assert_eq!(
            own,
            OwnFlags {
                base: BaseFlag::Revision("HEAD".into()),
                changed: true,
                rerun: true,
                add_untracked: true,
                evaluate: true,
            }
        );
        assert_eq!(tail, ["-v", "-p", "x"]);
    }

    #[test]
    fn verbose_goes_on_as_often_as_it_is_given() {
        for (args, tail) in [
            (&["-v"][..], &["-v"][..]),
            (&["-vv"], &["-v", "-v"]),
            (&["-v", "--verbose", "x"], &["-v", "-v", "x"]),
            (&["-v", "-p", "x", "-v"], &["-v", "-p", "x", "-v"]),
            (&["-vp", "x"], &["-vp", "x"]),
            (&["--", "-v"], &["--", "-v"]),
        ] {
            let argv: Vec<&str> = ["crane-cargo", "build"]
                .iter()
                .chain(args)
                .copied()
                .collect();

            assert_eq!(split(&argv).2, tail, "{args:?}");
        }

        let (_, own, tail) = split(&["crane-cargo", "test", "-v", "--rerun"]);

        assert!(own.rerun);
        assert_eq!(tail, ["-v"]);
    }

    #[test]
    fn base_takes_an_equals_form() {
        let (_, own, tail) = split(&["crane-cargo", "build", "--base=abc", "--release"]);

        assert_eq!(own.base, BaseFlag::Revision("abc".into()));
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
        assert_eq!(own.base, BaseFlag::Revision("b".into()));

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
    fn own_flags_after_the_separator_pass_through() {
        let (_, own, tail) = split(&["crane-cargo", "build", "--", "--rerun", "--base", "x"]);

        assert_eq!(own, OwnFlags::default());
        assert_eq!(tail, ["--", "--rerun", "--base", "x"]);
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
        assert_eq!(split(&["crane-cargo", "run", "foo", "--"]).2, ["foo", "--"]);
    }

    #[test]
    fn help_and_the_flag_lookup_agree_on_the_flags_of_each_subcommand() {
        for (subcommand, flags) in [
            (
                Subcommand::Test,
                &[
                    "--base",
                    "--changed",
                    "--rerun",
                    "--add-untracked",
                    "--evaluate",
                    "--verbose",
                ][..],
            ),
            (
                Subcommand::Build,
                &["--base", "--add-untracked", "--evaluate", "--verbose"],
            ),
            (
                Subcommand::Run,
                &["--base", "--add-untracked", "--evaluate", "--verbose"],
            ),
            (
                Subcommand::Clippy,
                &[
                    "--base",
                    "--rerun",
                    "--add-untracked",
                    "--evaluate",
                    "--verbose",
                ],
            ),
            (
                Subcommand::Check,
                &["--rerun", "--add-untracked", "--evaluate", "--verbose"],
            ),
            (
                Subcommand::Doc,
                &["--add-untracked", "--evaluate", "--verbose"],
            ),
            (
                Subcommand::LlvmCov,
                &["--add-untracked", "--evaluate", "--verbose"],
            ),
            (
                Subcommand::Tarpaulin,
                &["--add-untracked", "--evaluate", "--verbose"],
            ),
        ] {
            let help = error(&["crane-cargo", subcommand.name(), "--help"]);

            for flag in [
                "--base",
                "--changed",
                "--rerun",
                "--add-untracked",
                "--evaluate",
                "--verbose",
            ] {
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

    #[test]
    fn evaluate_parses_on_every_call_subcommand_and_rerun_leaves_it_off() {
        for name in [
            "test",
            "build",
            "run",
            "clippy",
            "check",
            "doc",
            "llvm-cov",
            "tarpaulin",
        ] {
            assert!(
                split(&["crane-cargo", name, "--evaluate", "--verbose"])
                    .1
                    .evaluate,
                "{name}"
            );
            assert!(!split(&["crane-cargo", name]).1.evaluate, "{name}");
        }

        let (_, own, _) = split(&["crane-cargo", "test", "--rerun"]);

        assert!(own.rerun && !own.evaluate);
    }

    #[test]
    fn short_forms_name_their_subcommands() {
        for (short, subcommand) in [
            ("b", Subcommand::Build),
            ("c", Subcommand::Check),
            ("d", Subcommand::Doc),
            ("r", Subcommand::Run),
            ("t", Subcommand::Test),
        ] {
            assert_eq!(split(&["crane-cargo", short]).0, subcommand);
        }
    }

    #[test]
    fn the_first_argument_has_a_class() {
        for (argument, class) in [
            (Some("test"), FirstArgument::Call),
            (Some("build"), FirstArgument::Call),
            (Some("clippy"), FirstArgument::Call),
            (Some("doc"), FirstArgument::Call),
            (Some("llvm-cov"), FirstArgument::Call),
            (Some("tarpaulin"), FirstArgument::Call),
            (Some("run"), FirstArgument::Call),
            (Some("check"), FirstArgument::Call),
            (Some("b"), FirstArgument::Call),
            (Some("c"), FirstArgument::Call),
            (Some("d"), FirstArgument::Call),
            (Some("r"), FirstArgument::Call),
            (Some("t"), FirstArgument::Call),
            (Some("guard"), FirstArgument::Guard),
            (Some("help"), FirstArgument::TopLevel),
            (Some("--version"), FirstArgument::TopLevel),
            (Some("-q"), FirstArgument::TopLevel),
            (None, FirstArgument::TopLevel),
            (Some("fmt"), FirstArgument::Unknown),
            (Some("udeps"), FirstArgument::Unknown),
            (Some("+nightly"), FirstArgument::Unknown),
        ] {
            assert_eq!(
                FirstArgument::of(argument.map(OsStr::new)),
                class,
                "{argument:?}"
            );
        }
    }

    #[test]
    fn a_first_argument_that_is_not_utf8_is_unknown() {
        use std::os::unix::ffi::OsStrExt;

        assert_eq!(
            FirstArgument::of(Some(OsStr::from_bytes(b"\xff"))),
            FirstArgument::Unknown
        );
    }
}
