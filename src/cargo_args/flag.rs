//! The class of a cargo flag, the flags each subcommand rejects, and how a
//! token splits into the flag and an attached value.

use anyhow::{Result, bail};

use crate::after_run::{llvm_cov_reports, tarpaulin_reports};
use crate::request::Subcommand;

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
            bail!("{name} is not supported: {reason}");
        }

        let group = CLASSES.iter().find(|group| {
            (group.subcommands.is_empty() || group.subcommands.contains(&subcommand))
                && group.names.contains(&name)
        });

        match (group, rejection(name)) {
            (Some(group), _) => Ok(group.class),
            (None, Some(reason)) => bail!("{name} is not supported: {reason}"),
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
            "--cargo-message-format",
            "-R",
            "--platform-filter",
            "--flaky-result",
            "--debugger",
            "--tracer",
            "--stress-count",
            "--stress-duration",
            "--show-progress",
            "--max-progress-running",
            "--message-format-version",
            "--archive-file",
            "--archive-format",
            "--extract-to",
            "--cargo-metadata",
            "--workspace-remap",
            "--binaries-metadata",
            "--target-dir-remap",
            "--build-dir-remap",
            "--config-file",
            "--user-config-file",
            "--tool-config-file",
            "-P",
        ],
    },
    Group {
        subcommands: &[Subcommand::LlvmCov],
        class: Class::PassValue,
        names: &[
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
        (Subcommand::Doc, "--open") => "the documentation is written to target/doc",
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

fn rejection(name: &str) -> Option<&'static str> {
    match name {
        "--locked" => Some("the sandbox always runs with --locked"),
        "--message-format" => Some("crane sets cargo's message format"),
        "--cargo-profile" => Some("use --profile or --release"),
        "--target-dir" => Some("the sandbox owns the target directory"),
        "--manifest-path" => Some("the sandbox runs on the workspace root"),
        "--config" => Some("the sandbox sees no cargo configuration"),
        "--target" => Some("cross compilation is not supported"),
        "-Z" => Some("unstable cargo flags are not supported"),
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

    use super::{CLASSES, Class, split};
    use crate::request::Subcommand;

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
}
