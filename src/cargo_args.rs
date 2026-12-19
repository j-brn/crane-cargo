//! Cargo's argument list: profile flags, the flags each subcommand rejects or
//! passes on, and the arguments that decide whether the doctests run.

use std::slice::Iter;

use anyhow::{Context, Result, bail};

use crate::after_run::{llvm_cov_reports, tarpaulin_reports};
use crate::cli::own_flag;
use crate::request::{self, Subcommand};
use crate::workspace::Member;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Selection {
    args: Vec<String>,
    packages: Vec<String>,
    excludes: Vec<String>,
    workspace: bool,
}

/// A call's arguments, sorted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Parsed {
    pub(crate) profile: String,
    pub(crate) cargo_args: Vec<String>,
    selection: Selection,
    release: bool,
    named_profile: Option<String>,
    narrowed: bool,
    has_filterset: bool,
    has_no_tests: bool,
}

#[derive(Clone, Copy)]
enum Class {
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
    fn takes_value(&self) -> bool {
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

    fn from_flag(subcommand: Subcommand, name: &str) -> Result<Self> {
        if let Some(reason) = subcommand_rejection(subcommand, name) {
            bail!("{name} is not supported: {reason}");
        }

        let class = CLASSES.iter().find(|(subcommands, _, names)| {
            (subcommands.is_empty() || subcommands.contains(&subcommand)) && names.contains(&name)
        });

        match (class, rejection(name)) {
            (Some((_, class, _)), _) => Ok(*class),
            (None, Some(reason)) => bail!("{name} is not supported: {reason}"),
            (None, None) => Ok(Self::Other),
        }
    }
}

/// The flags with a class of their own: the subcommands that give it, where
/// none means every subcommand, the class and the flag names.
const CLASSES: &[(&[Subcommand], Class, &[&str])] = &[
    (&[Subcommand::Tarpaulin], Class::PassValue, &["--config"]),
    (
        &[Subcommand::Test, Subcommand::LlvmCov],
        Class::PassValue,
        &[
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
    ),
    (
        &[Subcommand::LlvmCov],
        Class::PassValue,
        &[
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
    ),
    (&[], Class::Release, &["--release", "-r"]),
    (&[], Class::Profile, &["--profile"]),
    (&[], Class::Package, &["-p", "--package"]),
    (&[], Class::Exclude, &["--exclude"]),
    (&[], Class::Workspace, &["--workspace", "--all"]),
    (&[], Class::SelectionValue, &["--features", "-F"]),
    (
        &[],
        Class::SelectionBare,
        &["--all-features", "--no-default-features"],
    ),
    (&[], Class::Filterset, &["-E", "--filterset"]),
    (
        &[],
        Class::NarrowValue,
        &["--bin", "--test", "--example", "--bench"],
    ),
    (
        &[],
        Class::NarrowBare,
        &["--lib", "--bins", "--tests", "--examples", "--benches"],
    ),
    (
        &[],
        Class::PassValue,
        &[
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
    ),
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

/// Rejects `token`, the first cargo argument left after the profile flags, when
/// it is a cargo-llvm-cov subcommand that does not run the tests.
fn reject_llvm_cov_subcommand(subcommand: Subcommand, token: &str) -> Result<()> {
    if subcommand == Subcommand::LlvmCov
        && ["run", "report", "clean", "show-env", "nextest-archive"].contains(&token)
    {
        bail!(
            "{token} is not supported: llvm-cov runs the tests and writes the reports itself, so only test and nextest can come first"
        );
    }

    Ok(())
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

fn split_flag(subcommand: Subcommand, token: &str) -> (&str, Option<&str>) {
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

fn take_value(
    class: &Class,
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

impl Parsed {
    /// Sorts the cargo arguments, which follow the own flags. Everything from a
    /// literal `--` on belongs to the cargo tool.
    ///
    /// # Errors
    ///
    /// Fails on an own flag after the first cargo argument or one the
    /// subcommand does not take, a rejected flag, a flag without its value or
    /// with one it does not take, and an invalid profile.
    pub(crate) fn parse(subcommand: Subcommand, args: &[String]) -> Result<Self> {
        let mut parsed = Self {
            profile: String::new(),
            cargo_args: Vec::new(),
            selection: Selection::default(),
            release: false,
            named_profile: None,
            narrowed: false,
            has_filterset: false,
            has_no_tests: false,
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

            let (name, attached) = split_flag(subcommand, token);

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
            let value = take_value(&class, name, attached, &mut tokens, &mut raw)?;

            parsed.has_no_tests |= name == "--no-tests";
            parsed.apply(token, class, value, raw);
        }

        parsed.finish()
    }

    fn apply(&mut self, token: &str, class: Class, value: Option<String>, raw: Vec<String>) {
        let text = value.unwrap_or_default();

        match class {
            Class::Profile => self.named_profile = Some(text),
            Class::Release => self.release = true,
            Class::Package => self.select(raw, |s| &mut s.packages, text),
            Class::Exclude => self.select(raw, |s| &mut s.excludes, text),
            Class::Workspace => {
                self.selection.workspace = true;
                self.pass_selection(raw);
            }
            Class::SelectionValue | Class::SelectionBare => self.pass_selection(raw),
            Class::Filterset => {
                self.narrowed = true;
                self.has_filterset = true;
                self.cargo_args.extend(raw);
            }
            Class::NarrowValue | Class::NarrowBare => {
                self.narrowed = true;
                self.cargo_args.extend(raw);
            }
            Class::PassValue => self.cargo_args.extend(raw),
            Class::Other => {
                self.narrowed |= !token.starts_with('-');
                self.cargo_args.extend(raw);
            }
        }
    }

    fn select(
        &mut self,
        raw: Vec<String>,
        list: fn(&mut Selection) -> &mut Vec<String>,
        text: String,
    ) {
        list(&mut self.selection).push(text);
        self.pass_selection(raw);
    }

    fn pass_selection(&mut self, raw: Vec<String>) {
        self.selection.args.extend(raw.iter().cloned());
        self.cargo_args.extend(raw);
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

    /// Selects `package` as cargo does from inside its directory, unless the
    /// call already selects packages.
    pub(crate) fn default_package(&mut self, package: &str) {
        if !self.selection.packages.is_empty() || self.selection.workspace {
            return;
        }

        let flags = ["-p".to_owned(), package.to_owned()];
        self.selection.packages.push(package.to_owned());
        self.selection.args.extend(flags.iter().cloned());
        insert_before_separator(&mut self.cargo_args, &flags);
    }

    /// Fails when the arguments hold a filterset, which `--changed` would replace.
    ///
    /// # Errors
    ///
    /// Fails on `-E` or `--filterset`.
    pub(crate) fn reject_filterset(&self) -> Result<()> {
        if self.has_filterset {
            bail!("--changed cannot be combined with -E or --filterset");
        }

        Ok(())
    }

    /// Adds the nextest filterset of `--changed` to the cargo arguments. Unless
    /// the call sets `--no-tests`, it also adds `--no-tests=pass`, because the
    /// changed packages may have no tests, which native cargo accepts.
    pub(crate) fn add_filterset(&mut self, filterset: &str) {
        let mut added = vec!["-E".to_owned(), filterset.to_owned()];

        if !self.has_no_tests {
            added.push("--no-tests=pass".to_owned());
        }

        insert_before_separator(&mut self.cargo_args, &added);
        self.narrowed = true;
    }

    /// The arguments of the doctest run, or the reason the doctests are skipped.
    pub(crate) fn doctest_args(&self, members: &[Member]) -> Result<Vec<String>, &'static str> {
        if self.narrowed {
            return Err("the arguments narrow the run");
        }

        let selection = &self.selection;
        let mut selected = members.iter().filter(|member| {
            if selection.packages.is_empty() {
                !selection.excludes.contains(&member.name)
            } else {
                selection.packages.contains(&member.name)
            }
        });

        if !selected.any(|member| member.has_library) {
            return Err("no selected package has a library target");
        }

        Ok(selection.args.clone())
    }
}

fn insert_before_separator(args: &mut Vec<String>, items: &[String]) {
    let at = args
        .iter()
        .position(|arg| arg == "--")
        .unwrap_or(args.len());

    args.splice(at..at, items.iter().cloned());
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};
    use std::{env, fs};

    use super::{CLASSES, Class, Parsed, split_flag};
    use crate::request::Subcommand;
    use crate::workspace::Member;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|arg| (*arg).to_owned()).collect()
    }

    fn parse_for(subcommand: Subcommand, list: &[&str]) -> anyhow::Result<Parsed> {
        Parsed::parse(subcommand, &args(list))
    }

    fn parsed(list: &[&str]) -> Parsed {
        parse_for(Subcommand::Test, list).expect("arguments are accepted")
    }

    fn message(subcommand: Subcommand, list: &[&str]) -> String {
        parse_for(subcommand, list)
            .expect_err("rejected")
            .to_string()
    }

    #[test]
    fn only_short_flags_that_take_a_value_split_off_an_attached_one() {
        for flag in ["-p", "-F", "-E", "-j"] {
            assert_eq!(
                split_flag(Subcommand::Test, &format!("{flag}x")),
                (flag, Some("x"))
            );
            assert!(
                Class::from_flag(Subcommand::Test, flag)
                    .unwrap()
                    .takes_value()
            );
        }

        assert_eq!(split_flag(Subcommand::Test, "-rx"), ("-rx", None));
        assert_eq!(split_flag(Subcommand::Test, "-Zx"), ("-Z", Some("x")));
        assert_eq!(split_flag(Subcommand::Test, "-p=x"), ("-p", Some("x")));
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
        let result = parse_for(Subcommand::Build, &["--", "--rerun", "--base", "x"])
            .expect("tool arguments are not scanned");

        assert_eq!(result.cargo_args, ["--", "--rerun", "--base", "x"]);
    }

    #[test]
    fn own_flags_after_the_separator_belong_to_the_tool() {
        let result = parsed(&["-p", "x", "--", "--rerun", "-D", "warnings"]);

        assert_eq!(
            result.cargo_args,
            ["-p", "x", "--", "--rerun", "-D", "warnings"]
        );
    }

    #[test]
    fn a_leading_separator_is_kept() {
        let test = parsed(&["--", "--rerun"]);
        let clippy = parsed(&["--", "-D", "warnings"]);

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
        assert_eq!(parsed(&[]).profile, "dev");
        assert_eq!(parsed(&["--release", "-p", "x"]).cargo_args, ["-p", "x"]);
        assert_eq!(parsed(&["--release"]).profile, "release");
        assert_eq!(parsed(&["-r"]).profile, "release");
        assert_eq!(parsed(&["--profile", "bench"]).profile, "bench");
        assert_eq!(parsed(&["-p", "x", "--profile=ci"]).profile, "ci");
        assert!(parsed(&["--profile=ci"]).cargo_args.is_empty());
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
            "--locked",
            "--message-format",
            "--cargo-profile",
            "--target-dir",
            "--manifest-path",
            "--config",
            "--target",
            "-Z",
        ] {
            assert!(rejection(&["-p", "x", flag, "v"]).contains(flag), "{flag}");
            assert!(rejection(&[&format!("{flag}=v")]).contains(flag), "{flag}=");
        }

        assert!(rejection(&["-Zunstable-options"]).contains("-Z"));
    }

    #[test]
    fn rejected_flags_after_the_separator_pass() {
        let result = parsed(&["--", "--target", "x"]);

        assert_eq!(result.cargo_args, ["--", "--target", "x"]);
    }

    #[test]
    fn similar_flag_names_are_not_rejected() {
        let result = parsed(&["--cargo-message-format", "json"]);

        assert_eq!(result.cargo_args, ["--cargo-message-format", "json"]);
    }

    #[test]
    fn selection_flags_feed_the_doctest_arguments() {
        let members = [
            Member::fixture("a", "a", true),
            Member::fixture("b", "b", true),
        ];
        let all = [
            "-p",
            "a",
            "--package=b",
            "-Fx",
            "--features",
            "y",
            "--all-features",
            "--no-default-features",
        ];

        assert_eq!(parsed(&all).doctest_args(&members), Ok(args(&all)));
    }

    #[test]
    fn all_is_workspace() {
        let members = [Member::fixture("a", "a", true)];
        let mut result = parsed(&["--all"]);

        result.default_package("a");

        assert_eq!(result.cargo_args, ["--all"]);
        assert_eq!(result.doctest_args(&members), Ok(args(&["--all"])));
    }

    #[test]
    fn other_arguments_stay_out_of_the_doctest_arguments() {
        let members = [Member::fixture("a", "a", true)];
        let result = parsed(&[
            "--workspace",
            "--exclude",
            "z",
            "--no-fail-fast",
            "--",
            "--nocapture",
        ]);

        assert_eq!(
            result.doctest_args(&members),
            Ok(args(&["--workspace", "--exclude", "z"]))
        );
    }

    #[test]
    fn narrowing_arguments_skip_the_doctests() {
        let members = [Member::fixture("a", "a", true)];

        for list in [
            &["-E", "test(x)"][..],
            &["-Etest(x)"],
            &["--filterset=test(x)"],
            &["--lib"],
            &["--bin", "x"],
            &["--bins"],
            &["--test=t"],
            &["--tests"],
            &["--example", "e"],
            &["--examples"],
            &["--bench", "b"],
            &["--benches"],
            &["some_test"],
            &["-p", "a", "some_test"],
            &["--", "name"],
            &["--no-fail-fast", "--", "--nocapture", "name"],
        ] {
            assert!(parsed(list).doctest_args(&members).is_err(), "{list:?}");
        }
    }

    #[test]
    fn flags_after_the_separator_do_not_narrow() {
        let members = [Member::fixture("a", "a", true)];

        assert!(
            parsed(&["--", "--nocapture", "-q"])
                .doctest_args(&members)
                .is_ok()
        );
    }

    #[test]
    fn value_flags_pass_through_without_narrowing() {
        let members = [Member::fixture("a", "a", true)];

        for list in [
            &["-j", "2"][..],
            &["-j2"],
            &["--jobs", "2"],
            &["--jobs=2"],
            &["--build-jobs", "2"],
            &["--test-threads", "2"],
            &["--color", "never"],
            &["--retries=1"],
            &["--status-level", "all"],
            &["--final-status-level", "all"],
            &["--failure-output", "never"],
            &["--success-output", "never"],
            &["--partition", "count:1/2"],
            &["--run-ignored", "all"],
            &["--max-fail", "3"],
            &["--no-tests", "pass"],
            &["--stress-count", "5"],
            &["-P", "ci"],
            &["-Pci"],
            &["--", "--test-threads", "1"],
            &["--", "--test-threads=1", "-j", "2"],
        ] {
            let result = parsed(list);

            assert_eq!(result.cargo_args, list, "{list:?}");
            assert_eq!(result.doctest_args(&members), Ok(Vec::new()), "{list:?}");
        }
    }

    #[test]
    fn a_name_after_a_value_flag_behind_the_separator_narrows() {
        let members = [Member::fixture("a", "a", true)];

        assert!(
            parsed(&["--", "--test-threads", "1", "name"])
                .doctest_args(&members)
                .is_err()
        );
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

                (flag, takes_value == "true")
            })
            .collect();
        let classified = CLASSES.iter().flat_map(|(_, _, names)| names.iter());
        let flags: BTreeSet<&str> = routed.keys().chain(classified).copied().collect();
        let mismatched: Vec<&str> = flags
            .into_iter()
            .filter(|flag| match Class::from_flag(Subcommand::LlvmCov, flag) {
                // The profile and rejected flags never reach the routing.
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
    fn a_changed_filterset_skips_the_doctests() {
        let members = [Member::fixture("a", "a", true)];
        let mut result = parsed(&[]);

        result.add_filterset("rdeps(=a)");

        assert!(result.doctest_args(&members).is_err());
        assert_eq!(result.cargo_args, ["-E", "rdeps(=a)", "--no-tests=pass"]);
    }

    #[test]
    fn a_filterset_goes_before_the_separator() {
        let mut result = parsed(&["-p", "a", "--", "--nocapture"]);

        result.add_filterset("f");

        assert_eq!(
            result.cargo_args,
            ["-p", "a", "-E", "f", "--no-tests=pass", "--", "--nocapture"]
        );
    }

    #[test]
    fn a_changed_filterset_keeps_the_callers_no_tests() {
        for list in [&["--no-tests", "fail"][..], &["--no-tests=warn"]] {
            let mut result = parsed(list);
            let mut expected: Vec<&str> = list.to_vec();

            result.add_filterset("f");
            expected.extend(["-E", "f"]);

            assert_eq!(result.cargo_args, expected, "{list:?}");
        }
    }

    #[test]
    fn a_filterset_conflicts_with_changed() {
        for list in [&["-E", "x"][..], &["--filterset=x"]] {
            let message = parsed(list)
                .reject_filterset()
                .expect_err("conflict")
                .to_string();

            assert!(message.contains("--changed cannot be combined"), "{list:?}");
        }

        assert!(parsed(&["-p", "x"]).reject_filterset().is_ok());
    }

    #[test]
    fn no_library_in_the_selection_skips_the_doctests() {
        let members = [
            Member::fixture("bin", "bin", false),
            Member::fixture("lib", "lib", true),
        ];

        assert!(parsed(&["-p", "bin"]).doctest_args(&members).is_err());
        assert!(parsed(&["-p", "lib"]).doctest_args(&members).is_ok());
        assert!(parsed(&[]).doctest_args(&members).is_ok());
        assert!(
            parsed(&["--exclude", "lib"])
                .doctest_args(&members)
                .is_err()
        );
    }

    #[test]
    fn working_directory_member_is_selected_without_a_selection_flag() {
        let members = [Member::fixture("a", "a", true)];
        let mut result = parsed(&["--no-fail-fast", "--", "--nocapture"]);

        result.default_package("a");

        assert_eq!(
            result.cargo_args,
            ["--no-fail-fast", "-p", "a", "--", "--nocapture"]
        );
        assert_eq!(result.doctest_args(&members), Ok(args(&["-p", "a"])));
    }

    #[test]
    fn working_directory_member_yields_to_a_selection_flag() {
        for list in [&["-p", "b"][..], &["--workspace"], &["--package=b"]] {
            let mut result = parsed(list);
            let before = result.cargo_args.clone();

            result.default_package("a");

            assert_eq!(result.cargo_args, before, "{list:?}");
        }
    }

    #[test]
    fn doc_rejects_open_and_passes_no_deps_on() {
        assert_eq!(
            message(Subcommand::Doc, &["--open"]),
            "--open is not supported: the documentation is written to target/doc"
        );

        let result = parse_for(Subcommand::Doc, &["--no-deps", "--release", "--workspace"])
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
            let result = parse_for(Subcommand::LlvmCov, list).expect("accepted");

            assert_eq!(result.cargo_args, list, "{list:?} is not passed on");
        }
    }

    #[test]
    fn llvm_cov_report_flags_pass_after_the_separator() {
        let result = parse_for(Subcommand::LlvmCov, &["--", "--lcov", "--exclude", "x"])
            .expect("tool arguments are not scanned");

        assert_eq!(result.cargo_args, ["--", "--lcov", "--exclude", "x"]);
    }

    #[test]
    fn llvm_cov_keeps_a_leading_test_and_nextest() {
        let test = parse_for(Subcommand::LlvmCov, &["test", "--workspace"]).expect("accepted");
        let nextest =
            parse_for(Subcommand::LlvmCov, &["nextest", "--workspace"]).expect("accepted");
        let later = parse_for(Subcommand::LlvmCov, &["-p", "x", "test"]).expect("accepted");

        assert_eq!(test.cargo_args, ["test", "--workspace"]);
        assert_eq!(nextest.cargo_args, ["nextest", "--workspace"]);
        assert_eq!(later.cargo_args, ["-p", "x", "test"]);
    }

    #[test]
    fn llvm_cov_passes_a_word_after_a_leading_test_on_as_a_filter() {
        let result = parse_for(Subcommand::LlvmCov, &["test", "report"]).expect("accepted");

        assert_eq!(result.cargo_args, ["test", "report"]);
    }

    #[test]
    fn llvm_cov_leading_word_ignores_profile_flags() {
        for list in [
            &["--release", "test", "--workspace"][..],
            &["--profile", "x", "test", "--workspace"],
            &["--profile=x", "test", "--workspace"],
        ] {
            let result = parse_for(Subcommand::LlvmCov, list).expect("accepted");

            assert_eq!(result.cargo_args, ["test", "--workspace"], "{list:?}");
        }

        let nextest = parse_for(Subcommand::LlvmCov, &["--release", "nextest"]).expect("accepted");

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

        assert!(parse_for(Subcommand::LlvmCov, &["-p", "x", "run"]).is_ok());
        assert!(parse_for(Subcommand::Test, &["test"]).is_ok());
        assert!(parse_for(Subcommand::Test, &["run"]).is_ok());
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

        assert!(parse_for(Subcommand::Test, &["-o"]).is_ok());
    }

    #[test]
    fn tarpaulin_config_is_its_own_flag() {
        let result = parse_for(
            Subcommand::Tarpaulin,
            &["--config", "tarpaulin.toml", "--workspace"],
        )
        .expect("accepted");
        let attached = parse_for(Subcommand::Tarpaulin, &["--config=t.toml"]).expect("accepted");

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
            let mut release = parse_for(subcommand, &["--release"]).expect("accepted");
            let named = parse_for(subcommand, &["--profile", "ci"]).expect("accepted");

            release.default_package("a");

            assert_eq!(release.profile, "release");
            assert_eq!(release.cargo_args, ["-p", "a"]);
            assert_eq!(named.profile, "ci");
            assert!(named.cargo_args.is_empty());
        }
    }
}
