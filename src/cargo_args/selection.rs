//! The packages a call selects, how a `test` call turns them into one
//! nextest filterset on the whole workspace, and the binary a `run` call builds.

use std::mem;
use std::ops::Range;

use super::parsed::Parsed;
use crate::filter::{self, SelectionPart};
use crate::request::Subcommand;
use crate::workspace::{Binary, Member};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Selection {
    args: Vec<String>,
    packages: Vec<String>,
    excludes: Vec<String>,
    workspace: bool,
    features: bool,
    cargo_arg_positions: Vec<usize>,
}

impl Selection {
    pub(super) fn add_package(
        &mut self,
        cargo_args: &mut Vec<String>,
        flag: Vec<String>,
        name: String,
    ) {
        self.packages.push(name);
        self.add_removable(cargo_args, flag);
    }

    pub(super) fn add_exclude(
        &mut self,
        cargo_args: &mut Vec<String>,
        flag: Vec<String>,
        name: String,
    ) {
        self.excludes.push(name);
        self.add_removable(cargo_args, flag);
    }

    pub(super) fn add_workspace(&mut self, cargo_args: &mut Vec<String>, flag: Vec<String>) {
        self.workspace = true;
        self.add_removable(cargo_args, flag);
    }

    pub(super) fn add_feature_flag(&mut self, cargo_args: &mut Vec<String>, flag: Vec<String>) {
        self.features = true;
        self.args.extend(flag.iter().cloned());
        cargo_args.extend(flag);
    }

    fn add_removable(&mut self, cargo_args: &mut Vec<String>, flag: Vec<String>) {
        self.args.extend(flag.iter().cloned());
        self.cargo_arg_positions
            .extend(insert_before_separator(cargo_args, flag));
    }

    // Feature flags resolve features per selected package, and a value that is
    // not a member name, such as `name@version`, has no filterset.
    fn keeps_flags(&self, members: &[Member]) -> bool {
        let is_member = |name: &String| members.iter().any(|member| member.name == *name);

        self.features
            || !self.packages.iter().all(is_member)
            || !self.excludes.iter().all(is_member)
            || (!self.excludes.is_empty() && !self.workspace)
    }

    // Cargo ignores `-p` beside `--workspace` and takes `--exclude` only with it.
    fn filterset_part(&self) -> Option<SelectionPart<'_>> {
        match (
            self.workspace,
            self.packages.is_empty(),
            self.excludes.is_empty(),
        ) {
            (true, _, false) => Some(SelectionPart::AllBut(&self.excludes)),
            (false, false, _) => Some(SelectionPart::Packages(&self.packages)),
            (true, _, true) | (false, true, _) => None,
        }
    }
}

impl Parsed {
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

    /// The packages the call names with `-p`.
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "unused until the command has a run subcommand")
    )]
    pub(crate) fn packages(&self) -> &[String] {
        &self.selection.packages
    }

    /// Completes the arguments of `run` so that cargo builds `binary`: with
    /// `--bin` when the call names no binary, and with `-p` and its package
    /// when the call names no package.
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "unused until the command has a run subcommand")
    )]
    pub(crate) fn select_binary(&mut self, binary: &Binary) {
        if self.bins().is_empty() {
            self.cargo_args
                .extend(["--bin".to_owned(), binary.name.clone()]);
        }

        self.default_package(&binary.package);
    }

    /// Rewrites the cargo arguments of `test` to build the whole workspace and
    /// narrow the run with one nextest filterset of the selection, the user's
    /// filtersets and `changed_filterset`. `changed_filterset` also adds
    /// `--no-tests=pass` unless the call sets `--no-tests`, because a changed
    /// package may have no tests.
    pub(crate) fn with_filterset(
        mut self,
        members: &[Member],
        changed_filterset: Option<&str>,
    ) -> Self {
        if self.subcommand != Subcommand::Test
            || (self.cargo_args.is_empty() && changed_filterset.is_none())
        {
            return self;
        }

        let keeps_flags = self.selection.keeps_flags(members);
        let part = if keeps_flags {
            None
        } else {
            self.selection.filterset_part()
        };
        let filterset = filter::compose(part, &self.filtersets, changed_filterset);
        let mut removed = mem::take(&mut self.filterset_arg_positions);
        let selection_positions = mem::take(&mut self.selection.cargo_arg_positions);
        let workspace = (!keeps_flags).then(|| "--workspace".to_owned());

        if !keeps_flags {
            removed.extend(selection_positions);
        }

        let kept = mem::take(&mut self.cargo_args)
            .into_iter()
            .enumerate()
            .filter_map(|(position, arg)| (!removed.contains(&position)).then_some(arg));
        let mut added: Vec<String> = filterset
            .into_iter()
            .flat_map(|filterset| ["-E".to_owned(), filterset])
            .collect();

        self.cargo_args = workspace.into_iter().chain(kept).collect();

        if changed_filterset.is_some() {
            self.narrowed = true;

            if !self.has_no_tests {
                added.push("--no-tests=pass".to_owned());
            }
        }

        insert_before_separator(&mut self.cargo_args, added);

        self
    }

    /// The arguments of the doctest run, or the reason the doctests are skipped.
    /// They run only when the call is not narrowed and selects the whole
    /// workspace.
    pub(crate) fn doctest_args(&self, members: &[Member]) -> Result<Vec<String>, &'static str> {
        if self.narrowed {
            return Err("the arguments narrow the run");
        }

        if self.selection.filterset_part().is_some() {
            return Err("the call selects packages");
        }

        if !members.iter().any(|member| member.has_library) {
            return Err("no package has a library target");
        }

        Ok(self.selection.args.clone())
    }
}

pub(super) fn insert_before_separator(args: &mut Vec<String>, tokens: Vec<String>) -> Range<usize> {
    let at = args
        .iter()
        .position(|arg| arg == "--")
        .unwrap_or(args.len());
    let positions = at..at + tokens.len();

    args.splice(at..at, tokens);

    positions
}

#[cfg(test)]
mod tests {
    use super::Parsed;
    use crate::request::Subcommand;
    use crate::workspace::{Binary, Member};

    fn members() -> [Member; 2] {
        [
            Member::fixture("a", "a", true),
            Member::fixture("b", "b", true),
        ]
    }

    fn filtered(list: &[&str], changed_filterset: Option<&str>) -> Parsed {
        Parsed::test_call(list).with_filterset(&members(), changed_filterset)
    }

    #[test]
    fn selection_flags_feed_the_doctest_arguments() {
        let all = [
            "-p",
            "a",
            "--workspace",
            "-Fx",
            "--features",
            "y",
            "--all-features",
            "--no-default-features",
        ];
        let result = filtered(&all, None);

        assert_eq!(result.cargo_args, all);
        assert_eq!(
            result.doctest_args(&members()),
            Ok(all.map(String::from).to_vec())
        );
    }

    #[test]
    fn all_is_workspace() {
        let mut result = Parsed::test_call(&["--all"]);

        result.default_package("a");

        assert_eq!(result.cargo_args, ["--all"]);

        let result = result.with_filterset(&members(), None);

        assert_eq!(result.cargo_args, ["--workspace"]);
        assert_eq!(
            result.doctest_args(&members()),
            Ok(vec!["--all".to_owned()])
        );
    }

    #[test]
    fn other_arguments_stay_out_of_the_doctest_arguments() {
        let result = filtered(
            &["--workspace", "--no-fail-fast", "--", "--nocapture"],
            None,
        );

        assert_eq!(
            result.doctest_args(&members()),
            Ok(vec!["--workspace".to_owned()])
        );
    }

    #[test]
    fn narrowing_arguments_skip_the_doctests() {
        let members = [Member::fixture("a", "a", true)];

        for list in [
            &["-E", "test(x)"][..],
            &["-Etest(x)"],
            &["--filterset=test(x)"],
            &["--filter-expr", "test(x)"],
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
            assert_eq!(
                Parsed::test_call(list).doctest_args(&members),
                Err("the arguments narrow the run"),
                "{list:?}"
            );
        }
    }

    #[test]
    fn flags_after_the_separator_do_not_narrow() {
        let members = [Member::fixture("a", "a", true)];

        assert!(
            Parsed::test_call(&["--", "--nocapture", "-q"])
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
            let result = Parsed::test_call(list);

            assert_eq!(result.cargo_args, list, "{list:?}");
            assert_eq!(result.doctest_args(&members), Ok(Vec::new()), "{list:?}");
        }
    }

    #[test]
    fn a_name_after_a_value_flag_behind_the_separator_narrows() {
        let members = [Member::fixture("a", "a", true)];

        assert!(
            Parsed::test_call(&["--", "--test-threads", "1", "name"])
                .doctest_args(&members)
                .is_err()
        );
    }

    #[test]
    fn test_arguments_get_one_filterset_on_the_workspace() {
        let a_and_x = &["--workspace", "-E", "(package(=a)) & (x)"][..];
        let only_a = &["--workspace", "-E", "package(=a)"][..];

        for (list, expected) in [
            (&["-p", "a"][..], only_a),
            (&["-pa"], only_a),
            (&["-p=a"], only_a),
            (&["--package=a"], only_a),
            (
                &["--package=a", "-p", "b"],
                &["--workspace", "-E", "package(=a) | package(=b)"],
            ),
            (
                &["--workspace", "--exclude", "a"],
                &["--workspace", "-E", "not (package(=a))"],
            ),
            (
                &["--workspace", "--exclude", "a", "--exclude=b"],
                &["--workspace", "-E", "not (package(=a) | package(=b))"],
            ),
            (&["-p", "a", "-Ex"], a_and_x),
            (&["-p", "a", "--filter-expr", "x"], a_and_x),
            (&["-p", "a", "--workspace"], &["--workspace"]),
            (
                &["-p", "a", "-j", "2", "--", "-q", "x"],
                &[
                    "--workspace",
                    "-j",
                    "2",
                    "-E",
                    "package(=a)",
                    "--",
                    "-q",
                    "x",
                ],
            ),
            (&[], &[]),
            (&["--release"], &[]),
            (&["--workspace"], &["--workspace"]),
            (&["--lib"], &["--workspace", "--lib"]),
            (&["--", "foo"], &["--workspace", "--", "foo"]),
        ] {
            assert_eq!(filtered(list, None).cargo_args, expected, "{list:?}");
        }
    }

    #[test]
    fn changed_joins_the_filterset_and_lets_a_run_without_tests_pass() {
        for (list, expected) in [
            (&[][..], &["--workspace", "-E", "f", "--no-tests=pass"][..]),
            (
                &["-p", "a", "--", "-q"],
                &[
                    "--workspace",
                    "-E",
                    "(package(=a)) & (f)",
                    "--no-tests=pass",
                    "--",
                    "-q",
                ],
            ),
            (
                &["--no-tests", "fail"],
                &["--workspace", "--no-tests", "fail", "-E", "f"],
            ),
            (
                &["--no-tests=warn"],
                &["--workspace", "--no-tests=warn", "-E", "f"],
            ),
            (
                &["-E", "x", "-j1", "--filterset=y"],
                &[
                    "--workspace",
                    "-j1",
                    "-E",
                    "((x) | (y)) & (f)",
                    "--no-tests=pass",
                ],
            ),
        ] {
            assert_eq!(filtered(list, Some("f")).cargo_args, expected, "{list:?}");
        }
    }

    #[test]
    fn a_selection_passes_through_with_features_or_a_value_that_is_no_member() {
        for list in [
            &["-p", "a", "--features", "f"][..],
            &["-p", "a", "-Ff"],
            &["-p", "a", "--all-features"],
            &["-p", "a", "--no-default-features"],
            &["-p", "a@1.0"],
            &["-p", "a*"],
            &["-p", "not-a-member"],
            &["--exclude", "a"],
            &["--workspace", "--exclude", "not-a-member"],
        ] {
            assert_eq!(filtered(list, None).cargo_args, list, "{list:?}");
        }

        assert_eq!(
            filtered(&["-p", "not-a-member", "-E", "x"], Some("f")).cargo_args,
            ["-p", "not-a-member", "-E", "(x) & (f)", "--no-tests=pass"]
        );
    }

    #[test]
    fn other_subcommands_keep_their_selection_and_filterset() {
        for (subcommand, list) in [
            (Subcommand::Build, &["-p", "a"][..]),
            (Subcommand::LlvmCov, &["nextest", "-p", "a", "-E", "x"]),
        ] {
            let result = Parsed::of(subcommand, list)
                .expect("accepted")
                .with_filterset(&members(), Some("f"));

            assert_eq!(result.cargo_args, list, "{list:?}");
        }
    }

    #[test]
    fn a_changed_filterset_skips_the_doctests() {
        assert_eq!(
            filtered(&[], Some("f")).doctest_args(&members()),
            Err("the arguments narrow the run")
        );
    }

    #[test]
    fn a_call_that_selects_packages_skips_the_doctests() {
        let members = members();
        let mut in_member = Parsed::test_call(&[]);

        in_member.default_package("a");

        for result in [
            filtered(&["-p", "a"], None),
            filtered(&["-p", "a", "--features", "f"], None),
            filtered(&["--workspace", "--exclude", "a"], None),
            in_member.with_filterset(&members, None),
        ] {
            assert_eq!(
                result.doctest_args(&members),
                Err("the call selects packages"),
                "{:?}",
                result.cargo_args
            );
        }

        assert!(filtered(&[], None).doctest_args(&members).is_ok());
        assert!(
            filtered(&["--workspace"], None)
                .doctest_args(&members)
                .is_ok()
        );
    }

    #[test]
    fn no_library_in_the_workspace_skips_the_doctests() {
        let members = [
            Member::fixture("bin", "bin", false),
            Member::fixture("tool", "tool", false),
        ];

        assert_eq!(
            Parsed::test_call(&[]).doctest_args(&members),
            Err("no package has a library target")
        );
    }

    #[test]
    fn a_selection_or_a_narrowing_argument_is_the_reason_before_a_missing_library() {
        let members = [Member::fixture("bin", "bin", false)];

        assert_eq!(
            Parsed::test_call(&["-p", "bin"]).doctest_args(&members),
            Err("the call selects packages")
        );
        assert_eq!(
            Parsed::test_call(&["-p", "bin", "--lib"]).doctest_args(&members),
            Err("the arguments narrow the run")
        );
    }

    #[test]
    fn working_directory_member_is_selected_without_a_selection_flag() {
        let mut result = Parsed::test_call(&["--no-fail-fast", "--", "--nocapture"]);

        result.default_package("a");

        assert_eq!(
            result.cargo_args,
            ["--no-fail-fast", "-p", "a", "--", "--nocapture"]
        );
        assert_eq!(
            result.with_filterset(&members(), None).cargo_args,
            [
                "--workspace",
                "--no-fail-fast",
                "-E",
                "package(=a)",
                "--",
                "--nocapture"
            ]
        );
    }

    #[test]
    fn working_directory_member_narrows_changed() {
        let mut rewritten = Parsed::test_call(&[]);
        let mut passed = Parsed::test_call(&["--features", "x"]);

        rewritten.default_package("a");
        passed.default_package("a");

        assert_eq!(
            rewritten
                .with_filterset(&members(), Some("rdeps(=b)"))
                .cargo_args,
            [
                "--workspace",
                "-E",
                "(package(=a)) & (rdeps(=b))",
                "--no-tests=pass"
            ]
        );
        assert_eq!(
            passed
                .with_filterset(&members(), Some("rdeps(=b)"))
                .cargo_args,
            [
                "--features",
                "x",
                "-p",
                "a",
                "-E",
                "rdeps(=b)",
                "--no-tests=pass"
            ]
        );
    }

    #[test]
    fn working_directory_member_yields_to_a_selection_flag() {
        for list in [&["-p", "b"][..], &["--workspace"], &["--package=b"]] {
            let mut result = Parsed::test_call(list);
            let before = result.cargo_args.clone();

            result.default_package("a");

            assert_eq!(result.cargo_args, before, "{list:?}");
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
            let mut parsed = Parsed::run_call(list).expect("accepted");
            let program_args = parsed.program_args.clone();

            parsed.select_binary(&binary);

            assert_eq!(parsed.cargo_args, completed, "{list:?}");
            assert_eq!(parsed.program_args, program_args, "{list:?}");
        }
    }
}
