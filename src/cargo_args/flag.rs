//! The class of a cargo flag, the flags each subcommand rejects with
//! [`Rejected`], and how a token splits into the flag and an attached value.

use std::{error, fmt};

use anyhow::{Result, bail};

use crate::after_run::{llvm_cov_reports, tarpaulin_reports};
use crate::request::Subcommand;

const UNSTABLE: &str = "unstable cargo flags are not supported";

/// A cargo argument this program rejects, and why. Invoked as `cargo`, such a
/// call goes to the real cargo.
#[derive(Debug)]
pub(crate) struct Rejected {
    argument: String,
    reason: String,
}

impl Rejected {
    pub(super) fn new(argument: &str, reason: &str) -> Self {
        Self {
            argument: argument.to_owned(),
            reason: reason.to_owned(),
        }
    }
}

impl fmt::Display for Rejected {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "{} is not supported: {}",
            self.argument, self.reason
        )
    }
}

impl error::Error for Rejected {}

#[derive(Clone, Copy)]
pub(super) enum Class {
    Profile,
    Release,
    Package,
    Exclude,
    Workspace,
    SelectionValue,
    SelectionBare,
    Filterset,
    NarrowValue,
    NarrowBare,
    PassValue,
    Locked,
    Other,
}

impl Class {
    pub(super) fn takes_value(self) -> bool {
        matches!(
            self,
            Self::Profile
                | Self::Package
                | Self::Exclude
                | Self::SelectionValue
                | Self::Filterset
                | Self::NarrowValue
                | Self::PassValue
        )
    }

    pub(super) fn from_flag(subcommand: Subcommand, name: &str) -> Result<Self> {
        if let Some(reason) = subcommand_rejection(subcommand, name) {
            bail!(Rejected::new(name, &reason));
        }

        let group = CLASSES.iter().find(|group| {
            (group.subcommands.is_empty() || group.subcommands.contains(&subcommand))
                && group.names.contains(&name)
        });

        match (group, rejection(name)) {
            (Some(group), _) => Ok(group.class),
            (None, Some(reason)) => bail!(Rejected::new(name, reason)),
            (None, None) => Ok(Self::Other),
        }
    }
}

struct Group {
    /// The subcommands that give the flags this class; none means every subcommand.
    subcommands: &'static [Subcommand],
    class: Class,
    names: &'static [&'static str],
}

const CLASSES: &[Group] = &[
    Group {
        subcommands: &[Subcommand::Tarpaulin],
        class: Class::PassValue,
        names: &["--config"],
    },
    Group {
        subcommands: &[Subcommand::Test, Subcommand::LlvmCov],
        class: Class::PassValue,
        names: &[
            "--platform-filter",
            "--flaky-result",
            "--stress-count",
            "--stress-duration",
            "--show-progress",
            "--max-progress-running",
            "--config-file",
            "-P",
        ],
    },
    Group {
        subcommands: &[Subcommand::LlvmCov],
        class: Class::PassValue,
        names: &[
            "--cargo-message-format",
            "--message-format-version",
            "-R",
            "--debugger",
            "--tracer",
            "--archive-file",
            "--archive-format",
            "--extract-to",
            "--cargo-metadata",
            "--workspace-remap",
            "--binaries-metadata",
            "--target-dir-remap",
            "--build-dir-remap",
            "--user-config-file",
            "--tool-config-file",
            "--exclude-from-test",
            "--exclude-from-report",
            "--dep-coverage",
            "--ignore-filename-regex",
            "--failure-mode",
            "--fail-under-functions",
            "--fail-under-lines",
            "--fail-under-file-lines",
            "--fail-under-regions",
            "--fail-uncovered-lines",
            "--fail-uncovered-regions",
            "--fail-uncovered-functions",
        ],
    },
    Group {
        subcommands: &[],
        class: Class::Locked,
        names: &["--locked"],
    },
    Group {
        subcommands: &[],
        class: Class::Release,
        names: &["--release", "-r"],
    },
    Group {
        subcommands: &[],
        class: Class::Profile,
        names: &["--profile"],
    },
    Group {
        subcommands: &[],
        class: Class::Package,
        names: &["-p", "--package"],
    },
    Group {
        subcommands: &[],
        class: Class::Exclude,
        names: &["--exclude"],
    },
    Group {
        subcommands: &[],
        class: Class::Workspace,
        names: &["--workspace", "--all"],
    },
    Group {
        subcommands: &[],
        class: Class::SelectionValue,
        names: &["--features", "-F"],
    },
    Group {
        subcommands: &[],
        class: Class::SelectionBare,
        names: &["--all-features", "--no-default-features"],
    },
    Group {
        subcommands: &[],
        class: Class::Filterset,
        names: &["-E", "--filterset", "--filter-expr"],
    },
    Group {
        subcommands: &[],
        class: Class::NarrowValue,
        names: &["--bin", "--test", "--example", "--bench"],
    },
    Group {
        subcommands: &[],
        class: Class::NarrowBare,
        names: &["--lib", "--bins", "--tests", "--examples", "--benches"],
    },
    Group {
        subcommands: &[],
        class: Class::PassValue,
        names: &[
            "-j",
            "--jobs",
            "--build-jobs",
            "--test-threads",
            "--color",
            "--retries",
            "--status-level",
            "--final-status-level",
            "--failure-output",
            "--success-output",
            "--partition",
            "--run-ignored",
            "--max-fail",
            "--no-tests",
        ],
    },
];

fn subcommand_rejection(subcommand: Subcommand, name: &str) -> Option<String> {
    const NEEDS_TESTS: &str = "the reports need the tests to run";

    let reason = match (subcommand, name) {
        (Subcommand::Test, "--doc") => "doctests run only as part of a whole-workspace test",
        (Subcommand::Test, "--no-run") => "the test binaries stay in the sandbox",
        (Subcommand::Test, "-q" | "--quiet" | "-vv") => "nextest does not take it",
        (Subcommand::Test, "--cargo-message-format" | "--message-format-version") => {
            "the messages stay in the sandbox log"
        }
        (Subcommand::Test, "-R") => "the recorded test runs are outside the sandbox",
        (Subcommand::Test, "--debugger" | "--tracer") => {
            "the sandbox holds no debugger or tracer and no terminal"
        }
        (
            Subcommand::Test,
            "--archive-file"
            | "--archive-format"
            | "--extract-to"
            | "--extract-overwrite"
            | "--persist-extract-tempdir"
            | "--cargo-metadata"
            | "--workspace-remap"
            | "--binaries-metadata"
            | "--target-dir-remap"
            | "--build-dir-remap",
        ) => "the sandbox builds the tests from source",
        (Subcommand::Test, "--user-config-file" | "--tool-config-file") => {
            "the sandbox sees no configuration outside the workspace"
        }
        (Subcommand::Clippy, "--fix") => "the fixes would stay in the sandbox",
        (Subcommand::Clippy, "--explain" | "-V" | "--version") => {
            "it prints and exits without linting"
        }
        (Subcommand::Doc, "--open") => "the documentation is written to target/doc",
        (Subcommand::Doc, "--output-format") => UNSTABLE,
        (
            Subcommand::LlvmCov,
            "--open" | "--output-path" | "--output-dir" | "--no-report" | "--html" | "--lcov"
            | "--json" | "--text" | "--cobertura" | "--codecov" | "--summary-only",
        ) => {
            return Some(format!(
                "the reports are written to target/{}",
                llvm_cov_reports()
            ));
        }
        (Subcommand::LlvmCov, "--no-clean") => "the sandbox run always starts clean",
        (Subcommand::LlvmCov | Subcommand::Tarpaulin, "--no-run") => NEEDS_TESTS,
        (Subcommand::Tarpaulin, "--out" | "-o" | "--output-dir") => {
            return Some(format!(
                "the reports are written to target/{}",
                tarpaulin_reports()
            ));
        }
        (Subcommand::Tarpaulin, "--root" | "-r") => "the sandbox sets the root",
        (Subcommand::Tarpaulin, "--print-rust-flags" | "--print-rustdoc-flags") => {
            "it prints and exits without a report"
        }
        _ => return None,
    };

    Some(reason.to_owned())
}

/// Why `run` rejects the flag `name` that `build` takes, if it does.
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "unused until the command has a run subcommand")
)]
pub(super) fn run_rejection(name: &str) -> Option<&'static str> {
    match name {
        "--example" => Some("only binaries run outside the sandbox"),
        "--lib"
        | "--bins"
        | "--examples"
        | "--test"
        | "--tests"
        | "--bench"
        | "--benches"
        | "--all-targets"
        | "--workspace"
        | "--all"
        | "--exclude"
        | "--future-incompat-report" => Some("cargo run does not take it"),
        _ => None,
    }
}

fn rejection(name: &str) -> Option<&'static str> {
    match name {
        "--message-format" => Some("crane sets cargo's message format"),
        "--cargo-profile" => Some("use --profile or --release"),
        "--target-dir" => Some("the sandbox owns the target directory"),
        "--artifact-dir" => Some("the artifacts stay in the sandbox"),
        "--timings" => Some("the timing report stays in the sandbox"),
        "--manifest-path" | "-m" => Some("the sandbox runs on the workspace root"),
        "--config" => Some("the sandbox sees no cargo configuration"),
        "--target" => Some("cross compilation is not supported"),
        "-Z" | "--unit-graph" => Some(UNSTABLE),
        _ => None,
    }
}

/// Splits a token into the flag name and the value attached to it, if any. A
/// rejected flag splits too, so the rejection names it.
pub(super) fn split(subcommand: Subcommand, token: &str) -> (&str, Option<&str>) {
    if token.starts_with("--") {
        return match token.split_once('=') {
            Some((name, value)) => (name, Some(value)),
            None => (token, None),
        };
    }

    match token.get(..2) {
        // A rejected flag splits too, so the rejection names it.
        Some(short)
            if token.len() > 2
                && match Class::from_flag(subcommand, short) {
                    Ok(class) => class.takes_value(),
                    Err(_) => true,
                } =>
        {
            let value = &token[2..];

            (short, Some(value.strip_prefix('=').unwrap_or(value)))
        }
        _ => (token, None),
    }
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};
    use std::{env, fs};

    use super::{CLASSES, Class, Rejected, split};
    use crate::cargo_args::Parsed;
    use crate::request::Subcommand;

    #[test]
    fn flags_without_an_effect_outside_the_sandbox_are_rejected() {
        let everywhere = [
            "--artifact-dir",
            "--timings",
            "--unit-graph",
            "-m",
            "--manifest-path",
            "--target-dir",
            "--message-format",
        ];
        let rows = [
            (Subcommand::Build, &everywhere[..]),
            (Subcommand::Clippy, &everywhere),
            (Subcommand::Doc, &everywhere),
            (Subcommand::Test, &everywhere),
            (
                Subcommand::Clippy,
                &["--fix", "--explain", "-V", "--version"],
            ),
            (Subcommand::Doc, &["--open", "--output-format"]),
            (
                Subcommand::Test,
                &[
                    "--doc",
                    "--no-run",
                    "-R",
                    "--debugger",
                    "--tracer",
                    "--archive-file",
                    "--archive-format",
                    "--extract-to",
                    "--extract-overwrite",
                    "--persist-extract-tempdir",
                    "--cargo-metadata",
                    "--workspace-remap",
                    "--binaries-metadata",
                    "--target-dir-remap",
                    "--build-dir-remap",
                    "--user-config-file",
                    "--tool-config-file",
                    "-q",
                    "--quiet",
                    "-vv",
                    "--cargo-message-format",
                    "--message-format-version",
                ],
            ),
        ];

        for (subcommand, flags) in rows {
            for flag in flags {
                let Err(error) = Class::from_flag(subcommand, flag) else {
                    panic!("{} accepts {flag}", subcommand.name());
                };

                assert!(error.is::<Rejected>(), "{flag}: {error}");
                assert!(
                    error
                        .to_string()
                        .starts_with(&format!("{flag} is not supported: ")),
                    "{error}"
                );
            }
        }
    }

    #[test]
    fn flags_kept_for_one_subcommand_stay_classed_there() {
        for (subcommand, flag) in [
            (Subcommand::LlvmCov, "-R"),
            (Subcommand::LlvmCov, "--archive-file"),
            (Subcommand::LlvmCov, "--cargo-message-format"),
            (Subcommand::LlvmCov, "--message-format-version"),
            (Subcommand::Test, "--config-file"),
        ] {
            assert!(
                Class::from_flag(subcommand, flag).unwrap().takes_value(),
                "{} does not take a value after {flag}",
                subcommand.name()
            );
        }

        for flag in ["-v", "--verbose"] {
            assert!(Class::from_flag(Subcommand::Test, flag).is_ok(), "{flag}");
        }
    }

    #[test]
    fn only_short_flags_that_take_a_value_split_off_an_attached_one() {
        for flag in ["-p", "-F", "-E", "-j"] {
            assert_eq!(
                split(Subcommand::Test, &format!("{flag}x")),
                (flag, Some("x"))
            );
            assert!(
                Class::from_flag(Subcommand::Test, flag)
                    .unwrap()
                    .takes_value()
            );
        }

        assert_eq!(split(Subcommand::Test, "-rx"), ("-rx", None));
        assert_eq!(split(Subcommand::Test, "-Zx"), ("-Z", Some("x")));
        assert_eq!(split(Subcommand::Test, "-p=x"), ("-p", Some("x")));
    }

    #[test]
    fn value_flags_agree_with_the_llvm_cov_routing_table() {
        let path = env::var("CRANE_CARGO_LLVM_COV_FLAGS")
            .expect("the dev shell and the nextest check set CRANE_CARGO_LLVM_COV_FLAGS");
        let table = fs::read_to_string(path).expect("the routing table is readable");
        let routed: BTreeMap<&str, bool> = table
            .lines()
            .map(|line| {
                let (flag, takes_value) = line.split_once(' ').expect("a flag and a boolean");
                let takes_value: bool = takes_value
                    .parse()
                    .unwrap_or_else(|_| panic!("{flag} takes true or false, not {takes_value:?}"));

                (flag, takes_value)
            })
            .collect();
        let classified = CLASSES.iter().flat_map(|group| group.names.iter());
        let flags: BTreeSet<&str> = routed.keys().chain(classified).copied().collect();
        let mismatched: Vec<&str> = flags
            .into_iter()
            .filter(|flag| match Class::from_flag(Subcommand::LlvmCov, flag) {
                // The profile and rejected flags never reach the routing table.
                Ok(Class::Profile) | Err(_) => false,
                Ok(class) => class.takes_value() != routed.get(flag).copied().unwrap_or(false),
            })
            .collect();

        assert!(routed.values().any(|takes_value| *takes_value));
        assert!(routed.values().any(|takes_value| !*takes_value));
        assert!(
            mismatched.is_empty(),
            "these flags take a value on one side only: {mismatched:?}"
        );
    }

    #[test]
    fn run_rejects_examples_and_the_flags_it_lacks_or_the_sandbox_voids() {
        for flag in [
            "--example",
            "--lib",
            "--bins",
            "--examples",
            "--test",
            "--tests",
            "--bench",
            "--benches",
            "--all-targets",
            "--workspace",
            "--all",
            "--exclude",
            "--future-incompat-report",
            "--artifact-dir",
            "--message-format",
            "--config",
            "-Z",
            "--target",
            "--target-dir",
            "--unit-graph",
            "--timings",
            "-m",
            "--manifest-path",
        ] {
            for list in [&["-p", "app", flag, "v"][..], &[&format!("{flag}=v")]] {
                let error = Parsed::run_call(list).expect_err("rejected");

                assert!(error.is::<Rejected>(), "{list:?}: {error}");
            }
        }
    }

    #[test]
    fn run_never_reads_a_flag_value_as_a_program_argument() {
        for flag in [
            "-p",
            "--package",
            "--bin",
            "-F",
            "--features",
            "-j",
            "--jobs",
            "--profile",
            "--color",
        ] {
            let parsed = Parsed::run_call(&[flag, "v", "x"]).expect("accepted");

            assert_eq!(parsed.program_args, ["x"], "{flag}");
        }

        for flag in ["--all-features", "--no-default-features", "--keep-going"] {
            let parsed = Parsed::run_call(&[flag, "x"]).expect("accepted");

            assert_eq!(parsed.program_args, ["x"], "{flag}");
        }
    }

    #[test]
    fn run_rejects_what_it_reads_unlike_build() {
        for list in [
            &["-p", "a", "--package=b"][..],
            &["-p"],
            &["-p", "--release"],
            &["--bin", "--release", "x"],
            &["-rp", "app"],
            &["-rj", "1", "x"],
            &["-qp", "foo"],
        ] {
            let error = Parsed::run_call(list).expect_err("rejected");

            assert!(error.is::<Rejected>(), "{list:?}: {error}");
        }
    }

    #[test]
    fn run_keeps_the_program_arguments_out_of_the_cargo_arguments() {
        for (list, cargo, program) in [
            (
                &["-p", "app", "--", "a", "b"][..],
                &["-p", "app"][..],
                &["a", "b"][..],
            ),
            (&["-p", "app", "a", "b"], &["-p", "app"], &["a", "b"]),
            (
                &["-j", "2", "x", "-p", "y"],
                &["-j", "2"],
                &["x", "-p", "y"],
            ),
            (
                &["-Fa", "--jobs=2", "-", "x"],
                &["-Fa", "--jobs=2"],
                &["-", "x"],
            ),
            (&["--", "--", "a"], &[], &["--", "a"]),
            (&["--release", "--bin", "app"], &["--bin", "app"], &[]),
            (&["-vv", "x"], &["-vv"], &["x"]),
            (&["-j2", "x"], &["-j2"], &["x"]),
            (&["-pfoo", "x"], &["-pfoo"], &["x"]),
        ] {
            let parsed = Parsed::run_call(list).expect("accepted");

            assert_eq!(parsed.cargo_args, cargo, "{list:?}");
            assert_eq!(parsed.program_args, program, "{list:?}");
        }
    }

    #[test]
    fn a_separator_after_the_first_program_argument_reaches_the_program() {
        let parsed = Parsed::run_call(&["foo", "--", "a"]).expect("accepted");

        assert!(parsed.cargo_args.is_empty());
        assert_eq!(parsed.program_args, ["foo", "--", "a"]);
    }

    #[test]
    fn run_exposes_the_packages_and_binaries_it_names() {
        let parsed =
            Parsed::run_call(&["-p", "a", "--bin", "x", "--bin=y", "z"]).expect("accepted");

        assert_eq!(parsed.packages(), ["a"]);
        assert_eq!(parsed.bins(), ["x", "y"]);
        assert_eq!(parsed.program_args, ["z"]);
    }
}
