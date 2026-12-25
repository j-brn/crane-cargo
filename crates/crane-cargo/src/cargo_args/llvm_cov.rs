//! What `llvm-cov` accepts as its first argument.

use anyhow::{Result, bail};

use super::flag::Rejected;

/// Rejects `word`, the first cargo argument that is not a flag, when it is a
/// cargo-llvm-cov subcommand that does not run the tests.
pub(super) fn reject_other_subcommand(word: &str) -> Result<()> {
    if ["run", "report", "clean", "show-env", "nextest-archive"].contains(&word) {
        bail!(Rejected::new(
            word,
            "llvm-cov runs the tests and writes the reports itself, so only test and nextest can come first"
        ));
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use anyhow::Result;

    use crate::cargo_args::{Parsed, Rejected};
    use crate::request::Subcommand;

    fn llvm_cov_call(list: &[&str]) -> Result<Parsed> {
        Parsed::of(Subcommand::LlvmCov, list)
    }

    fn message(list: &[&str]) -> String {
        llvm_cov_call(list).expect_err("rejected").to_string()
    }

    #[test]
    fn an_llvm_cov_subcommand_that_runs_no_tests_is_a_rejected_argument() {
        let error = llvm_cov_call(&["report"]).expect_err("rejected");

        assert!(error.is::<Rejected>(), "{error}");
    }

    #[test]
    fn llvm_cov_rejects_each_report_and_output_flag() {
        let reports =
            "the reports are written to target/llvm-cov: lcov.info, html/ and summary.txt";

        for (flag, reason) in [
            ("--open", reports),
            ("--output-path", reports),
            ("--output-dir", reports),
            ("--no-report", reports),
            ("--html", reports),
            ("--lcov", reports),
            ("--json", reports),
            ("--text", reports),
            ("--cobertura", reports),
            ("--codecov", reports),
            ("--summary-only", reports),
            ("--no-clean", "the sandbox run always starts clean"),
            ("--no-run", "the reports need the tests to run"),
        ] {
            let expected = format!("{flag} is not supported: {reason}");

            assert_eq!(message(&[flag]), expected);
            assert_eq!(message(&[&format!("{flag}=x")]), expected);
            assert_eq!(message(&["--release", flag, "x"]), expected);
        }
    }

    #[test]
    fn llvm_cov_passes_the_flags_the_reports_read() {
        for list in [
            &["--ignore-filename-regex", "gen"][..],
            &["--ignore-filename-regex=gen"],
            &["--workspace", "--exclude", "app"],
            &["--workspace", "--exclude=app"],
            &["--fail-under-lines", "80"],
            &["--fail-under-functions=80"],
            &["--fail-uncovered-lines", "3"],
            &["--fail-uncovered-regions=3"],
            &["--exclude-from-report", "app"],
            &[
                "--show-missing-lines",
                "--include-build-script",
                "--skip-functions",
            ],
            &[
                "--show-instantiations",
                "--no-default-ignore-filename-regex",
            ],
            &["--failure-mode", "all"],
            &["--dep-coverage", "x"],
            &["--remap-path-prefix"],
        ] {
            let result = llvm_cov_call(list).expect("accepted");

            assert_eq!(result.cargo_args, list, "{list:?} is not passed on");
        }
    }

    #[test]
    fn llvm_cov_report_flags_pass_after_the_separator() {
        let result = llvm_cov_call(&["--", "--lcov", "--exclude", "x"])
            .expect("tool arguments are not scanned");

        assert_eq!(result.cargo_args, ["--", "--lcov", "--exclude", "x"]);
    }

    #[test]
    fn llvm_cov_keeps_a_leading_test_and_nextest() {
        let test = llvm_cov_call(&["test", "--workspace"]).expect("accepted");
        let nextest = llvm_cov_call(&["nextest", "--workspace"]).expect("accepted");
        let later = llvm_cov_call(&["-p", "x", "test"]).expect("accepted");

        assert_eq!(test.cargo_args, ["test", "--workspace"]);
        assert_eq!(nextest.cargo_args, ["nextest", "--workspace"]);
        assert_eq!(later.cargo_args, ["-p", "x", "test"]);
    }

    #[test]
    fn llvm_cov_passes_a_word_after_a_leading_test_on_as_a_filter() {
        let result = llvm_cov_call(&["test", "report"]).expect("accepted");

        assert_eq!(result.cargo_args, ["test", "report"]);
    }

    #[test]
    fn llvm_cov_leading_word_ignores_profile_flags() {
        for list in [
            &["--release", "test", "--workspace"][..],
            &["--profile", "x", "test", "--workspace"],
            &["--profile=x", "test", "--workspace"],
        ] {
            let result = llvm_cov_call(list).expect("accepted");

            assert_eq!(result.cargo_args, ["test", "--workspace"], "{list:?}");
        }

        let nextest = llvm_cov_call(&["--release", "nextest"]).expect("accepted");

        assert_eq!(nextest.cargo_args, ["nextest"]);

        for word in ["run", "report", "clean", "show-env", "nextest-archive"] {
            for list in [&["--release", word][..], &["--profile", "x", word]] {
                let text = message(list);

                assert!(
                    text.starts_with(&format!("{word} is not supported")),
                    "{text}"
                );
            }
        }
    }

    #[test]
    fn llvm_cov_rejects_the_subcommands_that_run_no_tests() {
        for word in ["run", "report", "clean", "show-env", "nextest-archive"] {
            let text = message(&[word, "--workspace"]);

            assert!(
                text.starts_with(&format!("{word} is not supported: llvm-cov runs the tests")),
                "{text}"
            );
        }

        assert!(llvm_cov_call(&["-p", "x", "run"]).is_ok());
        assert!(Parsed::of(Subcommand::Test, &["test"]).is_ok());
        assert!(Parsed::of(Subcommand::Test, &["run"]).is_ok());
    }
}
