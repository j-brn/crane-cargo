//! A call's arguments sorted: what cargo gets, the profile, the selection and
//! what the program of `run` gets.

use std::slice::Iter;

use anyhow::{Context, Result, bail};

use super::flag::{self, Class};
use super::llvm_cov;
use super::run;
use super::selection::{self, Selection};
use crate::cli::own_flag;
use crate::request::{self, Subcommand};
use crate::workspace::Binary;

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
    /// Whether the arguments ask for the whole output.
    pub(crate) verbose: bool,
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

/// How often `token` asks for the whole output: once for `--verbose`, and once
/// for each `v` of `-v` or `-vv`.
fn verbosity(token: &str) -> usize {
    if token == "--verbose" {
        return 1;
    }

    token
        .strip_prefix('-')
        .filter(|short| short.bytes().all(|byte| byte == b'v'))
        .map_or(0, str::len)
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

impl Parsed {
    /// Sorts the cargo arguments, which follow the own flags. Everything from a
    /// literal `--` on belongs to the cargo tool. For `run`, the program's
    /// arguments start instead at the first positional argument or after a
    /// literal `--`. `-v` and `--verbose` are taken out, and two or more of
    /// them become one `-vv`.
    ///
    /// # Errors
    ///
    /// Fails on an own flag after the first cargo argument or one the
    /// subcommand does not take, a flag without its value or with one it does
    /// not take, and an invalid profile. A rejected flag, a cargo-llvm-cov
    /// subcommand that runs no tests and, for `run`, a flag `run` reads unlike
    /// `build` fail with [`flag::Rejected`].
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
            verbose: false,
        };
        let mut tokens = args.iter();
        let mut verbose_count = 0;

        while let Some(token) = tokens.next() {
            if subcommand == Subcommand::Run
                && let Some(program_args) = run::program_args(token, tokens.as_slice())
            {
                parsed.program_args = program_args;
                break;
            }

            if token == "--" {
                let rest = tokens.as_slice();
                parsed.narrowed |= has_positional(subcommand, rest);
                parsed.cargo_args.push(token.clone());
                parsed.cargo_args.extend_from_slice(rest);
                break;
            }

            match verbosity(token) {
                0 => parsed.read_argument(token, &mut tokens)?,
                count => verbose_count += count,
            }
        }

        if verbose_count > 1 {
            Class::from_flag(subcommand, "-vv")?;
            selection::insert_before_separator(&mut parsed.cargo_args, vec!["-vv".to_owned()]);
        }

        parsed.verbose = verbose_count > 0;
        parsed.finish()
    }

    /// Reads `token`, a flag for cargo or a positional argument, and takes the
    /// value of a flag from `tokens`.
    fn read_argument(&mut self, token: &str, tokens: &mut Iter<'_, String>) -> Result<()> {
        let subcommand = self.subcommand;
        let (name, attached) = flag::split(subcommand, token);

        if subcommand == Subcommand::Run {
            run::reject_unlike_build(
                token,
                name,
                attached,
                tokens.as_slice().first(),
                self.packages(),
            )?;
        }

        match own_flag(subcommand, name) {
            Some(true) => bail!("{name} must come before the first cargo argument"),
            Some(false) => bail!("{} does not take {name}", subcommand.name()),
            None => {}
        }

        let class = Class::from_flag(subcommand, name)?;

        if subcommand == Subcommand::LlvmCov
            && self.cargo_args.is_empty()
            && matches!(class, Class::Other)
            && !token.starts_with('-')
        {
            llvm_cov::reject_other_subcommand(token)?;
        }

        if attached.is_some() && !class.takes_value() && !matches!(class, Class::Other) {
            bail!("{name} does not take a value");
        }

        let mut raw = vec![token.to_owned()];
        let value = take_value(class, name, attached, tokens, &mut raw)?;

        self.has_no_tests |= name == "--no-tests";

        if name == "--bin" {
            self.bins.extend(value.clone());
        }

        self.apply(token, class, value, raw);

        Ok(())
    }

    /// The binaries the call names with `--bin`.
    pub(crate) fn bins(&self) -> &[String] {
        &self.bins
    }

    /// Selects `package` as cargo does from inside its directory, unless the
    /// call already selects packages.
    pub(crate) fn default_package(&mut self, package: &str) {
        if !self.selection.packages.is_empty() || self.selection.workspace {
            return;
        }

        let flag = vec!["-p".to_owned(), package.to_owned()];

        self.selection
            .add_package(&mut self.cargo_args, flag, package.to_owned());
    }

    /// Completes the arguments of `run` so that cargo builds `binary`: with
    /// `--bin` when the call names no binary, and with `-p` and its package
    /// when the call names no package.
    pub(crate) fn select_binary(&mut self, binary: &Binary) {
        if self.bins.is_empty() {
            self.cargo_args
                .extend(["--bin".to_owned(), binary.name.clone()]);
        }

        self.default_package(&binary.package);
    }

    /// The packages the call names with `-p`.
    pub(crate) fn packages(&self) -> &[String] {
        &self.selection.packages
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
}

#[cfg(test)]
mod tests {
    use super::Parsed;
    use crate::cargo_args::Rejected;
    use crate::request::Subcommand;
    use crate::workspace::Binary;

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
                Subcommand::Check,
                &["--base", "x"],
                "check does not take --base",
            ),
            (
                Subcommand::Check,
                &["--changed"],
                "check does not take --changed",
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
            (
                Subcommand::Run,
                &["-p", "x", "--changed"],
                "run does not take --changed",
            ),
        ] {
            assert_eq!(message(subcommand, list), text, "{list:?}");
        }
    }

    #[test]
    fn verbose_is_taken_out_at_any_position_and_two_of_them_become_one_flag() {
        for (subcommand, list, verbose, cargo_args) in [
            (
                Subcommand::Build,
                &["-p", "x", "-v"][..],
                true,
                &["-p", "x"][..],
            ),
            (
                Subcommand::Test,
                &["-p", "x", "--verbose"],
                true,
                &["-p", "x"],
            ),
            (
                Subcommand::Build,
                &["-p", "x", "-vv"],
                true,
                &["-p", "x", "-vv"],
            ),
            (Subcommand::Build, &["-vv"], true, &["-vv"]),
            (Subcommand::Build, &["-v", "-v"], true, &["-vv"]),
            (
                Subcommand::Build,
                &["-v", "-p", "x", "--verbose", "--", "-v"],
                true,
                &["-p", "x", "-vv", "--", "-v"],
            ),
            (Subcommand::Build, &["-p", "-v"], false, &["-p", "-v"]),
            (Subcommand::Build, &["-vp", "x"], false, &["-vp", "x"]),
            (Subcommand::Clippy, &["--", "-v"], false, &["--", "-v"]),
            (Subcommand::Run, &["-v", "x", "-v"], true, &[]),
            (Subcommand::Run, &["x", "-v"], false, &[]),
        ] {
            let parsed = Parsed::of(subcommand, list).expect("the arguments are accepted");

            assert_eq!(parsed.verbose, verbose, "{list:?}");
            assert_eq!(parsed.cargo_args, cargo_args, "{list:?}");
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
        assert!(rejection(&["-v", "-p", "x", "-v"]).contains("-vv"));
    }

    #[test]
    fn locked_is_dropped_for_every_subcommand() {
        for subcommand in [
            Subcommand::Test,
            Subcommand::Build,
            Subcommand::Clippy,
            Subcommand::Check,
            Subcommand::Doc,
            Subcommand::LlvmCov,
            Subcommand::Tarpaulin,
            Subcommand::Run,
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

    #[test]
    fn run_names_the_chosen_binary_and_its_package_unless_the_call_does() {
        let binary = Binary::fixture("app", "pkg", false);

        for (list, completed) in [
            (&[][..], &["--bin", "app", "-p", "pkg"][..]),
            (&["-p", "pkg", "--", "a"], &["-p", "pkg", "--bin", "app"]),
            (&["--bin", "app", "x"], &["--bin", "app", "-p", "pkg"]),
            (&["--bin=app", "-p", "pkg"], &["--bin=app", "-p", "pkg"]),
        ] {
            let mut parsed = Parsed::of(Subcommand::Run, list).expect("accepted");
            let program_args = parsed.program_args.clone();

            parsed.select_binary(&binary);

            assert_eq!(parsed.cargo_args, completed, "{list:?}");
            assert_eq!(parsed.program_args, program_args, "{list:?}");
        }
    }
}
