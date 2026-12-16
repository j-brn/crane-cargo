//! Cargo's argument list: own flags, profile flags, rejected flags and the
//! arguments that decide whether the doctests run.

use std::slice::Iter;

use anyhow::{Context, Result, bail};

use crate::request::{self, Subcommand};
use crate::workspace::Member;

/// The flags that belong to `crane-cargo` itself.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct OwnFlags {
    pub(crate) base: Option<String>,
    pub(crate) changed: bool,
    pub(crate) rerun: bool,
    pub(crate) add_untracked: bool,
}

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
    pub(crate) own: OwnFlags,
    pub(crate) profile: String,
    pub(crate) cargo_args: Vec<String>,
    selection: Selection,
    release: bool,
    named_profile: Option<String>,
    narrowed: bool,
    has_filterset: bool,
    has_no_tests: bool,
}

enum OwnFlag {
    Base,
    Changed,
    Rerun,
    AddUntracked,
}

enum Class {
    Own(OwnFlag),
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
            Self::Own(OwnFlag::Base)
                | Self::Profile
                | Self::Package
                | Self::Exclude
                | Self::SelectionValue
                | Self::Filterset
                | Self::NarrowValue
                | Self::PassValue
        )
    }

    fn from_flag(name: &str) -> Result<Self> {
        let class = match name {
            "--base" => Self::Own(OwnFlag::Base),
            "--changed" => Self::Own(OwnFlag::Changed),
            "--rerun" => Self::Own(OwnFlag::Rerun),
            "--add-untracked" => Self::Own(OwnFlag::AddUntracked),
            "--release" | "-r" => Self::Release,
            "--profile" => Self::Profile,
            "-p" | "--package" => Self::Package,
            "--exclude" => Self::Exclude,
            "--workspace" | "--all" => Self::Workspace,
            "--features" | "-F" => Self::SelectionValue,
            "--all-features" | "--no-default-features" => Self::SelectionBare,
            "-E" | "--filterset" => Self::Filterset,
            "--bin" | "--test" | "--example" | "--bench" => Self::NarrowValue,
            "--lib" | "--bins" | "--tests" | "--examples" | "--benches" => Self::NarrowBare,
            "-j"
            | "--jobs"
            | "--build-jobs"
            | "--test-threads"
            | "--color"
            | "--retries"
            | "--status-level"
            | "--final-status-level"
            | "--failure-output"
            | "--success-output"
            | "--partition"
            | "--run-ignored"
            | "--max-fail"
            | "--no-tests" => Self::PassValue,
            _ => match rejection(name) {
                Some(reason) => bail!("{name} is not supported: {reason}"),
                None => Self::Other,
            },
        };

        Ok(class)
    }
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

fn split_flag(token: &str) -> (&str, Option<&str>) {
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
                && match Class::from_flag(short) {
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

impl Parsed {
    /// Sorts the arguments after the subcommand. Own flags count anywhere before a
    /// literal `--`; everything from it on belongs to the cargo tool.
    ///
    /// # Errors
    ///
    /// Fails on a rejected flag, an own flag the subcommand does not have, a flag
    /// without its value or with one it does not take, and an invalid profile.
    pub(crate) fn parse(subcommand: Subcommand, args: &[String]) -> Result<Self> {
        let mut parsed = Self {
            own: OwnFlags::default(),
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
                parsed.narrowed |= rest.iter().any(|arg| !arg.starts_with('-'));
                parsed.cargo_args.push(token.clone());
                parsed.cargo_args.extend_from_slice(rest);
                break;
            }

            let (name, attached) = split_flag(token);
            let class = Class::from_flag(name)?;

            if attached.is_some() && !class.takes_value() && !matches!(class, Class::Other) {
                bail!("{name} does not take a value");
            }

            let mut raw = vec![token.clone()];
            let value = take_value(&class, name, attached, &mut tokens, &mut raw)?;

            parsed.has_no_tests |= name == "--no-tests";
            parsed.apply(subcommand, token, class, value, raw)?;
        }

        parsed.finish()
    }

    fn apply(
        &mut self,
        subcommand: Subcommand,
        token: &str,
        class: Class,
        value: Option<String>,
        raw: Vec<String>,
    ) -> Result<()> {
        let text = value.unwrap_or_default();

        match class {
            Class::Own(own) => return self.set_own(subcommand, &own, token, text),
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

        Ok(())
    }

    fn set_own(
        &mut self,
        subcommand: Subcommand,
        own: &OwnFlag,
        token: &str,
        text: String,
    ) -> Result<()> {
        let allowed = match own {
            OwnFlag::Base | OwnFlag::AddUntracked => true,
            OwnFlag::Changed => subcommand == Subcommand::Test,
            OwnFlag::Rerun => subcommand != Subcommand::Build,
        };

        if !allowed {
            let name = token.split('=').next().unwrap_or(token);

            bail!("{} does not take {name}", subcommand.name());
        }

        match own {
            OwnFlag::Base if text.starts_with('-') => {
                bail!("--base needs a revision, not {text:?}")
            }
            OwnFlag::Base => self.own.base = Some(text),
            OwnFlag::Changed => self.own.changed = true,
            OwnFlag::Rerun => self.own.rerun = true,
            OwnFlag::AddUntracked => self.own.add_untracked = true,
        }

        Ok(())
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

        if self.own.changed && self.has_filterset {
            bail!("--changed cannot be combined with -E or --filterset");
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
    use super::{Class, OwnFlags, Parsed, split_flag};
    use crate::request::Subcommand;
    use crate::workspace::Member;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|arg| (*arg).to_owned()).collect()
    }

    fn parsed(subcommand: Subcommand, list: &[&str]) -> Parsed {
        Parsed::parse(subcommand, &args(list)).expect("arguments are accepted")
    }

    #[test]
    fn only_short_flags_that_take_a_value_split_off_an_attached_one() {
        for flag in ["-p", "-F", "-E", "-j"] {
            assert_eq!(split_flag(&format!("{flag}x")), (flag, Some("x")));
            assert!(Class::from_flag(flag).unwrap().takes_value());
        }

        assert_eq!(split_flag("-rx"), ("-rx", None));
        assert_eq!(split_flag("-Zx"), ("-Z", Some("x")));
        assert_eq!(split_flag("-p=x"), ("-p", Some("x")));
    }

    fn rejection(list: &[&str]) -> String {
        Parsed::parse(Subcommand::Test, &args(list))
            .expect_err("rejected")
            .to_string()
    }

    #[test]
    fn own_flags_after_the_first_cargo_argument() {
        let result = parsed(Subcommand::Test, &["-p", "x", "--rerun", "--base", "HEAD"]);

        assert_eq!(
            result.own,
            OwnFlags {
                base: Some("HEAD".into()),
                rerun: true,
                ..OwnFlags::default()
            }
        );
        assert_eq!(result.cargo_args, ["-p", "x"]);
    }

    #[test]
    fn own_flag_equals_form_and_all_flags() {
        let result = parsed(
            Subcommand::Test,
            &["--base=abc", "--changed", "--add-untracked"],
        );

        assert_eq!(result.own.base.as_deref(), Some("abc"));
        assert!(result.own.changed && result.own.add_untracked);
        assert!(result.cargo_args.is_empty());
    }

    #[test]
    fn own_flags_after_the_separator_belong_to_the_tool() {
        let result = parsed(
            Subcommand::Clippy,
            &["-p", "x", "--", "--rerun", "-D", "warnings"],
        );

        assert!(!result.own.rerun);
        assert_eq!(
            result.cargo_args,
            ["-p", "x", "--", "--rerun", "-D", "warnings"]
        );
    }

    #[test]
    fn a_leading_separator_is_kept() {
        let test = parsed(Subcommand::Test, &["--", "--rerun"]);
        let clippy = parsed(Subcommand::Clippy, &["--", "-D", "warnings"]);

        assert!(!test.own.rerun);
        assert_eq!(test.cargo_args, ["--", "--rerun"]);
        assert_eq!(clippy.cargo_args, ["--", "-D", "warnings"]);
    }

    #[test]
    fn own_flag_missing_its_value_fails() {
        assert!(rejection(&["--base"]).contains("--base needs a value"));
    }

    #[test]
    fn base_value_must_not_look_like_a_flag() {
        assert!(rejection(&["--base", "--rerun"]).contains("--base needs a revision"));
        assert!(rejection(&["--base=-x"]).contains("--base needs a revision"));
    }

    #[test]
    fn flags_without_a_value_reject_one() {
        for flag in [
            "--rerun",
            "--changed",
            "--add-untracked",
            "--release",
            "--workspace",
            "--lib",
            "--all-features",
        ] {
            assert!(
                rejection(&[&format!("{flag}=false")]).contains("does not take a value"),
                "{flag}"
            );
        }
    }

    #[test]
    fn flags_a_subcommand_does_not_have_fail() {
        let build =
            Parsed::parse(Subcommand::Build, &args(&["--rerun"])).expect_err("no rerun for build");
        let clippy = Parsed::parse(Subcommand::Clippy, &args(&["--changed"]))
            .expect_err("no changed for clippy");

        assert!(build.to_string().contains("build does not take --rerun"));
        assert!(
            clippy
                .to_string()
                .contains("clippy does not take --changed")
        );
    }

    #[test]
    fn profile_flags_leave_the_cargo_arguments() {
        assert_eq!(parsed(Subcommand::Build, &[]).profile, "dev");
        assert_eq!(
            parsed(Subcommand::Build, &["--release", "-p", "x"]).cargo_args,
            ["-p", "x"]
        );
        assert_eq!(parsed(Subcommand::Build, &["--release"]).profile, "release");
        assert_eq!(parsed(Subcommand::Build, &["-r"]).profile, "release");
        assert_eq!(
            parsed(Subcommand::Build, &["--profile", "bench"]).profile,
            "bench"
        );
        assert_eq!(
            parsed(Subcommand::Build, &["-p", "x", "--profile=ci"]).profile,
            "ci"
        );
        assert!(
            parsed(Subcommand::Build, &["--profile=ci"])
                .cargo_args
                .is_empty()
        );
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
        let result = parsed(Subcommand::Test, &["--", "--target", "x"]);

        assert_eq!(result.cargo_args, ["--", "--target", "x"]);
    }

    #[test]
    fn similar_flag_names_are_not_rejected() {
        let result = parsed(Subcommand::Test, &["--cargo-message-format", "json"]);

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

        assert_eq!(
            parsed(Subcommand::Test, &all).doctest_args(&members),
            Ok(args(&all))
        );
    }

    #[test]
    fn all_is_workspace() {
        let members = [Member::fixture("a", "a", true)];
        let mut result = parsed(Subcommand::Test, &["--all"]);

        result.default_package("a");

        assert_eq!(result.cargo_args, ["--all"]);
        assert_eq!(result.doctest_args(&members), Ok(args(&["--all"])));
    }

    #[test]
    fn other_arguments_stay_out_of_the_doctest_arguments() {
        let members = [Member::fixture("a", "a", true)];
        let result = parsed(
            Subcommand::Test,
            &[
                "--workspace",
                "--exclude",
                "z",
                "--no-fail-fast",
                "--",
                "--nocapture",
            ],
        );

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
            assert!(
                parsed(Subcommand::Test, list)
                    .doctest_args(&members)
                    .is_err(),
                "{list:?}"
            );
        }
    }

    #[test]
    fn flags_after_the_separator_do_not_narrow() {
        let members = [Member::fixture("a", "a", true)];

        assert!(
            parsed(Subcommand::Test, &["--", "--nocapture", "-q"])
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
        ] {
            let result = parsed(Subcommand::Test, list);

            assert_eq!(result.cargo_args, list, "{list:?}");
            assert_eq!(result.doctest_args(&members), Ok(Vec::new()), "{list:?}");
        }
    }

    #[test]
    fn a_changed_filterset_skips_the_doctests() {
        let members = [Member::fixture("a", "a", true)];
        let mut result = parsed(Subcommand::Test, &["--changed"]);

        result.add_filterset("rdeps(=a)");

        assert!(result.doctest_args(&members).is_err());
        assert_eq!(result.cargo_args, ["-E", "rdeps(=a)", "--no-tests=pass"]);
    }

    #[test]
    fn a_filterset_goes_before_the_separator() {
        let mut result = parsed(Subcommand::Test, &["-p", "a", "--", "--nocapture"]);

        result.add_filterset("f");

        assert_eq!(
            result.cargo_args,
            ["-p", "a", "-E", "f", "--no-tests=pass", "--", "--nocapture"]
        );
    }

    #[test]
    fn a_changed_filterset_keeps_the_callers_no_tests() {
        for list in [
            &["--changed", "--no-tests", "fail"][..],
            &["--changed", "--no-tests=warn"],
        ] {
            let mut result = parsed(Subcommand::Test, list);
            let mut expected: Vec<&str> = list[1..].to_vec();

            result.add_filterset("f");
            expected.extend(["-E", "f"]);

            assert_eq!(result.cargo_args, expected, "{list:?}");
        }
    }

    #[test]
    fn changed_and_a_filterset_conflict() {
        assert!(rejection(&["--changed", "-E", "x"]).contains("--changed cannot be combined"));
        assert!(rejection(&["--filterset=x", "--changed"]).contains("--changed cannot be"));
    }

    #[test]
    fn no_library_in_the_selection_skips_the_doctests() {
        let members = [
            Member::fixture("bin", "bin", false),
            Member::fixture("lib", "lib", true),
        ];

        assert!(
            parsed(Subcommand::Test, &["-p", "bin"])
                .doctest_args(&members)
                .is_err()
        );
        assert!(
            parsed(Subcommand::Test, &["-p", "lib"])
                .doctest_args(&members)
                .is_ok()
        );
        assert!(parsed(Subcommand::Test, &[]).doctest_args(&members).is_ok());
        assert!(
            parsed(Subcommand::Test, &["--exclude", "lib"])
                .doctest_args(&members)
                .is_err()
        );
    }

    #[test]
    fn working_directory_member_is_selected_without_a_selection_flag() {
        let members = [Member::fixture("a", "a", true)];
        let mut result = parsed(Subcommand::Test, &["--no-fail-fast", "--", "--nocapture"]);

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
            let mut result = parsed(Subcommand::Test, list);
            let before = result.cargo_args.clone();

            result.default_package("a");

            assert_eq!(result.cargo_args, before, "{list:?}");
        }
    }
}
