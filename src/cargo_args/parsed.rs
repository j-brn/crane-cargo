use std::slice::Iter;

use anyhow::{Context, Result, bail};

use super::flag::{self, Class, Rejected};
use super::selection::{self, Selection};
use crate::cli::own_flag;
use crate::request::{self, Subcommand};

/// A call's arguments, sorted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Parsed {
    pub(crate) profile: String,
    pub(crate) cargo_args: Vec<String>,
    pub(super) subcommand: Subcommand,
    pub(super) selection: Selection,
    pub(super) filtersets: Vec<String>,
    pub(super) filterset_arg_positions: Vec<usize>,
    release: bool,
    named_profile: Option<String>,
    pub(super) narrowed: bool,
    pub(super) has_no_tests: bool,
    bins: Vec<String>,
    /// The arguments of the program `run` starts.
    pub(crate) program_args: Vec<String>,
}

/// Rejects `token`, the first cargo argument left after the profile flags, when
/// it is a cargo-llvm-cov subcommand that does not run the tests.
fn reject_llvm_cov_subcommand(subcommand: Subcommand, token: &str) -> Result<()> {
    if subcommand == Subcommand::LlvmCov
        && ["run", "report", "clean", "show-env", "nextest-archive"].contains(&token)
    {
        bail!(Rejected::new(
            token,
            "llvm-cov runs the tests and writes the reports itself, so only test and nextest can come first"
        ));
    }

    Ok(())
}

fn take_value(
    class: Class,
    name: &str,
    attached: Option<&str>,
    tokens: &mut Iter<'_, String>,
    raw: &mut Vec<String>,
) -> Result<Option<String>> {
    if !class.takes_value() {
        return Ok(None);
    }

    if let Some(value) = attached {
        return Ok(Some(value.to_owned()));
    }

    let next = tokens
        .next()
        .with_context(|| format!("{name} needs a value"))?;
    raw.push(next.clone());

    Ok(Some(next.clone()))
}

/// Whether `args`, the arguments after a literal `--`, hold one that is neither
/// a flag nor the value of a flag, such as a test name.
fn has_positional(subcommand: Subcommand, args: &[String]) -> bool {
    let mut args = args.iter();

    while let Some(arg) = args.next() {
        if !arg.starts_with('-') {
            return true;
        }

        if Class::from_flag(subcommand, arg).is_ok_and(|class| class.takes_value()) {
            args.next();
        }
    }

    false
}

/// Splits the arguments of `run` into cargo's and the program's: the program's
/// start at the first positional argument, or after a literal `--`, which the
/// program receives only when it follows a positional argument, as with cargo.
///
/// Rejects what `run` reads differently from `build`: a cluster of short flags
/// other than `-vv`, a second package, and `-p` or `--bin` without a value,
/// with which cargo lists the choices.
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "unused until the command has a run subcommand")
)]
fn split_run(args: &[String]) -> Result<(&[String], &[String])> {
    let mut position = 0;
    let mut has_package = false;

    while let Some(token) = args.get(position) {
        if token == "--" {
            return Ok((&args[..position], &args[position + 1..]));
        }

        if token == "-" || !token.starts_with('-') {
            return Ok(args.split_at(position));
        }

        let (name, attached) = flag::split(Subcommand::Build, token);
        let is_cluster = !token.starts_with("--")
            && token.len() > 2
            && attached.is_none()
            && !token[1..].bytes().all(|byte| byte == b'v');
        let is_package = matches!(name, "-p" | "--package");
        let lacks_value = (is_package || name == "--bin")
            && attached.is_none()
            && args
                .get(position + 1)
                .is_none_or(|next| next.starts_with('-'));
        let reason = match (is_cluster, lacks_value, is_package && has_package) {
            (true, _, _) => Some("cargo run reads it as several short flags"),
            (_, true, _) => Some("without a value cargo run lists the choices"),
            (_, _, true) => Some("cargo run takes one package"),
            (false, false, false) => flag::run_rejection(name),
        };

        if let Some(reason) = reason {
            bail!(Rejected::new(name, reason));
        }

        has_package |= is_package;

        let takes_value = Class::from_flag(Subcommand::Build, name)?.takes_value();

        position += if takes_value && attached.is_none() {
            2
        } else {
            1
        };
    }

    Ok((args, &[]))
}

impl Parsed {
    /// Sorts the cargo arguments, which follow the own flags. Everything from a
    /// literal `--` on belongs to the cargo tool.
    ///
    /// # Errors
    ///
    /// Fails on an own flag after the first cargo argument or one the
    /// subcommand does not take, a flag without its value or with one it does
    /// not take, and an invalid profile. A rejected flag and a cargo-llvm-cov
    /// subcommand that runs no tests fail with [`Rejected`].
    pub(crate) fn parse(subcommand: Subcommand, args: &[String]) -> Result<Self> {
        let mut parsed = Self {
            profile: String::new(),
            cargo_args: Vec::new(),
            subcommand,
            selection: Selection::default(),
            filtersets: Vec::new(),
            filterset_arg_positions: Vec::new(),
            release: false,
            named_profile: None,
            narrowed: false,
            has_no_tests: false,
            bins: Vec::new(),
            program_args: Vec::new(),
        };
        let mut tokens = args.iter();

        while let Some(token) = tokens.next() {
            if token == "--" {
                let rest = tokens.as_slice();
                parsed.narrowed |= has_positional(subcommand, rest);
                parsed.cargo_args.push(token.clone());
                parsed.cargo_args.extend_from_slice(rest);
                break;
            }

            let (name, attached) = flag::split(subcommand, token);

            match own_flag(subcommand, name) {
                Some(true) => bail!("{name} must come before the first cargo argument"),
                Some(false) => bail!("{} does not take {name}", subcommand.name()),
                None => {}
            }

            let class = Class::from_flag(subcommand, name)?;

            if parsed.cargo_args.is_empty()
                && matches!(class, Class::Other)
                && !token.starts_with('-')
            {
                reject_llvm_cov_subcommand(subcommand, token)?;
            }

            if attached.is_some() && !class.takes_value() && !matches!(class, Class::Other) {
                bail!("{name} does not take a value");
            }

            let mut raw = vec![token.clone()];
            let value = take_value(class, name, attached, &mut tokens, &mut raw)?;

            parsed.has_no_tests |= name == "--no-tests";

            if name == "--bin" {
                parsed.bins.extend(value.clone());
            }

            parsed.apply(token, class, value, raw);
        }

        parsed.finish()
    }

    /// Sorts the arguments of `run`, which builds as `build` does, and keeps
    /// the program's arguments out of the cargo arguments.
    ///
    /// # Errors
    ///
    /// Fails as [`Parsed::parse`] does for `build`, and with [`Rejected`] on a
    /// flag `run` does not take.
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "unused until the command has a run subcommand")
    )]
    pub(crate) fn parse_run(args: &[String]) -> Result<Self> {
        let (cargo_args, program_args) = split_run(args)?;
        let mut parsed = Self::parse(Subcommand::Build, cargo_args)?;

        parsed.program_args = program_args.to_vec();

        Ok(parsed)
    }

    /// The binaries the call names with `--bin`.
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "unused until the command has a run subcommand")
    )]
    pub(crate) fn bins(&self) -> &[String] {
        &self.bins
    }

    fn apply(&mut self, token: &str, class: Class, value: Option<String>, raw: Vec<String>) {
        let text = value.unwrap_or_default();
        let args = &mut self.cargo_args;

        match class {
            Class::Profile => self.named_profile = Some(text),
            Class::Release => self.release = true,
            Class::Package => self.selection.add_package(args, raw, text),
            Class::Exclude => self.selection.add_exclude(args, raw, text),
            Class::Workspace => self.selection.add_workspace(args, raw),
            Class::SelectionValue | Class::SelectionBare => {
                self.selection.add_feature_flag(args, raw);
            }
            Class::Filterset => {
                self.narrowed = true;
                self.filtersets.push(text);
                self.filterset_arg_positions
                    .extend(selection::insert_before_separator(args, raw));
            }
            Class::NarrowValue | Class::NarrowBare => {
                self.narrowed = true;
                args.extend(raw);
            }
            Class::PassValue => args.extend(raw),
            Class::Locked => {}
            Class::Other => {
                self.narrowed |= !token.starts_with('-');
                args.extend(raw);
            }
        }
    }

    fn finish(mut self) -> Result<Self> {
        self.profile = match (self.release, self.named_profile.take()) {
            (true, Some(_)) => bail!("--release and --profile cannot be combined"),
            (true, None) => "release".to_owned(),
            (false, Some(name)) => name,
            (false, None) => "dev".to_owned(),
        };

        if !request::is_name(&self.profile) {
            bail!(
                "invalid profile name {:?}: use letters, digits, - and _",
                self.profile
            );
        }

        Ok(self)
    }
}

#[cfg(test)]
impl Parsed {
    pub(super) fn of(subcommand: Subcommand, list: &[&str]) -> Result<Self> {
        let args: Vec<String> = list.iter().map(|arg| (*arg).to_owned()).collect();

        Self::parse(subcommand, &args)
    }

    pub(super) fn test_call(list: &[&str]) -> Self {
        Self::of(Subcommand::Test, list).expect("the arguments are accepted")
    }

    pub(super) fn run_call(list: &[&str]) -> Result<Self> {
        let args: Vec<String> = list.iter().map(|arg| (*arg).to_owned()).collect();

        Self::parse_run(&args)
    }
}

#[cfg(test)]
mod tests {
    use super::{Parsed, Rejected};
    use crate::request::Subcommand;

    fn message(subcommand: Subcommand, list: &[&str]) -> String {
        Parsed::of(subcommand, list)
            .expect_err("rejected")
            .to_string()
    }

    fn rejection(list: &[&str]) -> String {
        message(Subcommand::Test, list)
    }

    #[test]
    fn own_flags_after_the_first_cargo_argument_fail() {
        for list in [
            &["-p", "x", "--rerun"][..],
            &["-p", "x", "--base", "HEAD"],
            &["--no-fail-fast", "--base=HEAD"],
            &["-p", "x", "--changed"],
            &["x", "--add-untracked"],
        ] {
            assert!(
                rejection(list).contains("must come before the first cargo argument"),
                "{list:?}"
            );
        }
    }

    #[test]
    fn an_own_flag_after_the_first_cargo_argument_is_rejected() {
        assert_eq!(
            rejection(&["-p", "x", "--rerun"]),
            "--rerun must come before the first cargo argument"
        );
        assert_eq!(
            message(Subcommand::Build, &["-p", "x", "--base=HEAD"]),
            "--base must come before the first cargo argument"
        );
    }

    #[test]
    fn flags_a_subcommand_lacks_are_rejected_at_any_position() {
        for (subcommand, list, text) in [
            (
                Subcommand::Build,
                &["--changed"][..],
                "build does not take --changed",
            ),
            (
                Subcommand::Build,
                &["--rerun"],
                "build does not take --rerun",
            ),
            (
                Subcommand::Clippy,
                &["--changed"],
                "clippy does not take --changed",
            ),
            (
                Subcommand::Doc,
                &["--base", "x"],
                "doc does not take --base",
            ),
            (
                Subcommand::LlvmCov,
                &["--rerun"],
                "llvm-cov does not take --rerun",
            ),
            (
                Subcommand::Tarpaulin,
                &["--changed"],
                "tarpaulin does not take --changed",
            ),
            (
                Subcommand::Build,
                &["-p", "x", "--changed"],
                "build does not take --changed",
            ),
        ] {
            assert_eq!(message(subcommand, list), text, "{list:?}");
        }
    }

    #[test]
    fn own_flags_after_the_separator_pass_through_for_build() {
        let result = Parsed::of(Subcommand::Build, &["--", "--rerun", "--base", "x"])
            .expect("tool arguments are not scanned");

        assert_eq!(result.cargo_args, ["--", "--rerun", "--base", "x"]);
    }

    #[test]
    fn own_flags_after_the_separator_belong_to_the_tool() {
        let result = Parsed::test_call(&["-p", "x", "--", "--rerun", "-D", "warnings"]);

        assert_eq!(
            result.cargo_args,
            ["-p", "x", "--", "--rerun", "-D", "warnings"]
        );
    }

    #[test]
    fn a_leading_separator_is_kept() {
        let test = Parsed::test_call(&["--", "--rerun"]);
        let clippy = Parsed::test_call(&["--", "-D", "warnings"]);

        assert_eq!(test.cargo_args, ["--", "--rerun"]);
        assert_eq!(clippy.cargo_args, ["--", "-D", "warnings"]);
    }

    #[test]
    fn flags_without_a_value_reject_one() {
        for flag in ["--release", "--workspace", "--lib", "--all-features"] {
            assert!(
                rejection(&[&format!("{flag}=false")]).contains("does not take a value"),
                "{flag}"
            );
        }
    }

    #[test]
    fn profile_flags_leave_the_cargo_arguments() {
        assert_eq!(Parsed::test_call(&[]).profile, "dev");
        assert_eq!(
            Parsed::test_call(&["--release", "-p", "x"]).cargo_args,
            ["-p", "x"]
        );
        assert_eq!(Parsed::test_call(&["--release"]).profile, "release");
        assert_eq!(Parsed::test_call(&["-r"]).profile, "release");
        assert_eq!(Parsed::test_call(&["--profile", "bench"]).profile, "bench");
        assert_eq!(
            Parsed::test_call(&["-p", "x", "--profile=ci"]).profile,
            "ci"
        );
        assert!(Parsed::test_call(&["--profile=ci"]).cargo_args.is_empty());
    }

    #[test]
    fn release_and_profile_conflict() {
        assert!(rejection(&["--release", "--profile", "ci"]).contains("cannot be combined"));
        assert!(rejection(&["--profile=ci", "-r"]).contains("cannot be combined"));
    }

    #[test]
    fn profile_names_are_restricted() {
        for name in ["", "a/b", "../x", "a b", "a;b"] {
            assert!(
                rejection(&[&format!("--profile={name}")]).contains("invalid profile name"),
                "{name:?}"
            );
        }
    }

    #[test]
    fn rejected_flags_and_their_equals_forms() {
        for flag in [
            "--message-format",
            "--cargo-profile",
            "--target-dir",
            "--artifact-dir",
            "--timings",
            "--manifest-path",
            "-m",
            "--config",
            "--target",
            "-Z",
            "--unit-graph",
        ] {
            assert!(rejection(&["-p", "x", flag, "v"]).contains(flag), "{flag}");
            assert!(rejection(&[&format!("{flag}=v")]).contains(flag), "{flag}=");
        }

        assert!(rejection(&["-Zunstable-options"]).contains("-Z"));
        assert!(rejection(&["-mCargo.toml"]).contains("-m"));
        assert!(rejection(&["-vv"]).contains("-vv"));
    }

    #[test]
    fn locked_is_dropped_for_every_subcommand() {
        for subcommand in [
            Subcommand::Test,
            Subcommand::Build,
            Subcommand::Clippy,
            Subcommand::Doc,
            Subcommand::LlvmCov,
            Subcommand::Tarpaulin,
        ] {
            let result =
                Parsed::of(subcommand, &["--locked", "-p", "x", "--locked"]).expect("accepted");

            assert_eq!(result.cargo_args, ["-p", "x"], "{}", subcommand.name());
        }

        assert_eq!(
            Parsed::test_call(&["--", "--locked"]).cargo_args,
            ["--", "--locked"]
        );
    }

    #[test]
    fn an_llvm_cov_subcommand_that_runs_no_tests_is_a_rejected_argument() {
        let error = Parsed::of(Subcommand::LlvmCov, &["report"]).expect_err("rejected");

        assert!(error.is::<Rejected>(), "{error}");
    }

    #[test]
    fn misplaced_own_flags_and_malformed_arguments_are_not_rejected_arguments() {
        for (subcommand, list) in [
            (Subcommand::Test, &["-p", "x", "--rerun"][..]),
            (Subcommand::Build, &["--changed"]),
            (Subcommand::Test, &["--release=false"]),
            (Subcommand::Test, &["--profile=a/b"]),
        ] {
            let error = Parsed::of(subcommand, list).expect_err("rejected");

            assert!(!error.is::<Rejected>(), "{list:?}: {error}");
        }
    }

    #[test]
    fn rejected_flags_after_the_separator_pass() {
        let result = Parsed::test_call(&["--", "--target", "x"]);

        assert_eq!(result.cargo_args, ["--", "--target", "x"]);
    }

    #[test]
    fn similar_flag_names_are_not_rejected() {
        let result =
            Parsed::of(Subcommand::LlvmCov, &["--cargo-message-format", "json"]).expect("accepted");

        assert_eq!(result.cargo_args, ["--cargo-message-format", "json"]);
    }

    #[test]
    fn doc_rejects_open_and_passes_no_deps_on() {
        assert_eq!(
            message(Subcommand::Doc, &["--open"]),
            "--open is not supported: the documentation is written to target/doc"
        );

        let result = Parsed::of(Subcommand::Doc, &["--no-deps", "--release", "--workspace"])
            .expect("accepted");

        assert_eq!(result.cargo_args, ["--no-deps", "--workspace"]);
        assert_eq!(result.profile, "release");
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

            assert_eq!(message(Subcommand::LlvmCov, &[flag]), expected);
            assert_eq!(
                message(Subcommand::LlvmCov, &[&format!("{flag}=x")]),
                expected
            );
            assert_eq!(
                message(Subcommand::LlvmCov, &["--release", flag, "x"]),
                expected
            );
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
            let result = Parsed::of(Subcommand::LlvmCov, list).expect("accepted");

            assert_eq!(result.cargo_args, list, "{list:?} is not passed on");
        }
    }

    #[test]
    fn llvm_cov_report_flags_pass_after_the_separator() {
        let result = Parsed::of(Subcommand::LlvmCov, &["--", "--lcov", "--exclude", "x"])
            .expect("tool arguments are not scanned");

        assert_eq!(result.cargo_args, ["--", "--lcov", "--exclude", "x"]);
    }

    #[test]
    fn llvm_cov_keeps_a_leading_test_and_nextest() {
        let test = Parsed::of(Subcommand::LlvmCov, &["test", "--workspace"]).expect("accepted");
        let nextest =
            Parsed::of(Subcommand::LlvmCov, &["nextest", "--workspace"]).expect("accepted");
        let later = Parsed::of(Subcommand::LlvmCov, &["-p", "x", "test"]).expect("accepted");

        assert_eq!(test.cargo_args, ["test", "--workspace"]);
        assert_eq!(nextest.cargo_args, ["nextest", "--workspace"]);
        assert_eq!(later.cargo_args, ["-p", "x", "test"]);
    }

    #[test]
    fn llvm_cov_passes_a_word_after_a_leading_test_on_as_a_filter() {
        let result = Parsed::of(Subcommand::LlvmCov, &["test", "report"]).expect("accepted");

        assert_eq!(result.cargo_args, ["test", "report"]);
    }

    #[test]
    fn llvm_cov_leading_word_ignores_profile_flags() {
        for list in [
            &["--release", "test", "--workspace"][..],
            &["--profile", "x", "test", "--workspace"],
            &["--profile=x", "test", "--workspace"],
        ] {
            let result = Parsed::of(Subcommand::LlvmCov, list).expect("accepted");

            assert_eq!(result.cargo_args, ["test", "--workspace"], "{list:?}");
        }

        let nextest = Parsed::of(Subcommand::LlvmCov, &["--release", "nextest"]).expect("accepted");

        assert_eq!(nextest.cargo_args, ["nextest"]);

        for word in ["run", "report", "clean", "show-env", "nextest-archive"] {
            for list in [&["--release", word][..], &["--profile", "x", word]] {
                let text = message(Subcommand::LlvmCov, list);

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
            let text = message(Subcommand::LlvmCov, &[word, "--workspace"]);

            assert!(
                text.starts_with(&format!("{word} is not supported: llvm-cov runs the tests")),
                "{text}"
            );
        }

        assert!(Parsed::of(Subcommand::LlvmCov, &["-p", "x", "run"]).is_ok());
        assert!(Parsed::of(Subcommand::Test, &["test"]).is_ok());
        assert!(Parsed::of(Subcommand::Test, &["run"]).is_ok());
    }

    #[test]
    fn tarpaulin_rejects_each_report_and_root_flag() {
        let reports =
            "the reports are written to target/tarpaulin: cobertura.xml and tarpaulin-report.html";

        for (flag, reason) in [
            ("--out", reports),
            ("-o", reports),
            ("--output-dir", reports),
            ("--root", "the sandbox sets the root"),
            ("-r", "the sandbox sets the root"),
            ("--print-rust-flags", "it prints and exits without a report"),
            (
                "--print-rustdoc-flags",
                "it prints and exits without a report",
            ),
            ("--no-run", "the reports need the tests to run"),
        ] {
            let expected = format!("{flag} is not supported: {reason}");

            assert_eq!(message(Subcommand::Tarpaulin, &[flag]), expected);
            assert_eq!(
                message(Subcommand::Tarpaulin, &[&format!("{flag}=x")]),
                expected
            );
        }

        assert!(Parsed::of(Subcommand::Test, &["-o"]).is_ok());
    }

    #[test]
    fn tarpaulin_config_is_its_own_flag() {
        let result = Parsed::of(
            Subcommand::Tarpaulin,
            &["--config", "tarpaulin.toml", "--workspace"],
        )
        .expect("accepted");
        let attached = Parsed::of(Subcommand::Tarpaulin, &["--config=t.toml"]).expect("accepted");

        assert_eq!(
            result.cargo_args,
            ["--config", "tarpaulin.toml", "--workspace"]
        );
        assert_eq!(attached.cargo_args, ["--config=t.toml"]);
        assert!(message(Subcommand::Tarpaulin, &["--config"]).contains("needs a value"));
        assert!(message(Subcommand::LlvmCov, &["--config", "x"]).contains("not supported"));
    }

    #[test]
    fn the_new_subcommands_extract_the_profile_and_select_the_member() {
        for subcommand in [Subcommand::Doc, Subcommand::LlvmCov, Subcommand::Tarpaulin] {
            let mut release = Parsed::of(subcommand, &["--release"]).expect("accepted");
            let named = Parsed::of(subcommand, &["--profile", "ci"]).expect("accepted");

            release.default_package("a");

            assert_eq!(release.profile, "release");
            assert_eq!(release.cargo_args, ["-p", "a"]);
            assert_eq!(named.profile, "ci");
            assert!(named.cargo_args.is_empty());
        }
    }
}
