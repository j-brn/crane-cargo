//! The nextest filterset of a `test` call: its selection, the user's
//! filtersets and the packages that changed files belong to.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use crane_cargo_members::Member;

/// The packages a change selects.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Changed {
    /// A changed file belongs to no member, so the whole workspace is selected.
    Workspace,
    /// A nextest filterset over the packages and everything that depends on them.
    Filterset(String),
}

impl Changed {
    /// Maps the changed files, relative to `root`, to `members` and builds the
    /// filterset. `members` leaves out a package that sits at the workspace root.
    pub(crate) fn from_files(members: &[&Member], root: &Path, files: &[PathBuf]) -> Self {
        let mut names = BTreeSet::new();

        for file in files {
            match crane_cargo_members::longest_prefix(members.iter().copied(), &root.join(file)) {
                Some(member) => {
                    names.insert(member.name.as_str());
                }
                None => return Self::Workspace,
            }
        }

        let terms: Vec<String> = names.iter().map(|name| format!("rdeps(={name})")).collect();

        Self::Filterset(terms.join(" | "))
    }
}

/// The part of a `test` call's filterset that its selection gives.
pub(crate) enum SelectionPart<'a> {
    /// Only these packages.
    Packages(&'a [String]),
    /// Every package except these.
    AllBut(&'a [String]),
}

/// The one filterset of a `test` call: the intersection of `selection`, the
/// union of the user's filtersets `user` and `changed_filterset`, the filterset
/// of `--changed`. `None` when there is no part.
pub(crate) fn compose(
    selection: Option<SelectionPart<'_>>,
    user: &[String],
    changed_filterset: Option<&str>,
) -> Option<String> {
    let selection = selection.map(|part| match part {
        SelectionPart::Packages(names) => any_package(names),
        SelectionPart::AllBut(names) => format!("not ({})", any_package(names)),
    });
    let parts: Vec<String> = [
        selection,
        combine(user, " | "),
        changed_filterset.map(str::to_owned),
    ]
    .into_iter()
    .flatten()
    .collect();

    combine(&parts, " & ")
}

fn any_package(names: &[String]) -> String {
    let terms: Vec<String> = names
        .iter()
        .map(|name| format!("package(={name})"))
        .collect();

    terms.join(" | ")
}

fn combine(parts: &[String], operator: &str) -> Option<String> {
    match parts {
        [] => None,
        [one] => Some(one.clone()),
        several => {
            let wrapped: Vec<String> = several.iter().map(|part| format!("({part})")).collect();

            Some(wrapped.join(operator))
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use crane_cargo_members::Member;

    use super::{Changed, SelectionPart, compose};

    fn members(dirs: &[&str]) -> Vec<Member> {
        dirs.iter()
            .map(|dir| Member::fixture(&dir.replace('/', "-"), Path::new("/r").join(dir), true))
            .collect()
    }

    fn run(members: &[Member], paths: &[&str]) -> Changed {
        let refs: Vec<&Member> = members.iter().collect();
        let files: Vec<PathBuf> = paths.iter().map(PathBuf::from).collect();

        Changed::from_files(&refs, Path::new("/r"), &files)
    }

    #[test]
    fn maps_files_to_the_deepest_member_and_joins_with_or() {
        let members = members(&["a", "a/b", "c"]);

        let result = run(&members, &["a/b/src/x.rs", "c/y.rs", "c/z.rs"]);

        assert_eq!(result, Changed::Filterset("rdeps(=a-b) | rdeps(=c)".into()));
    }

    #[test]
    fn a_file_in_the_outer_member_maps_to_it() {
        let members = members(&["a", "a/b"]);

        let result = run(&members, &["a/Cargo.toml"]);

        assert_eq!(result, Changed::Filterset("rdeps(=a)".into()));
    }

    #[test]
    fn a_file_outside_every_member_selects_the_workspace() {
        let members = members(&["a", "c"]);

        assert_eq!(run(&members, &["c/y.rs", "flake.nix"]), Changed::Workspace);
    }

    #[test]
    fn the_root_package_is_not_a_member_for_the_mapping() {
        let all = [
            Member::fixture("top", "/r", true),
            Member::fixture("sub", "/r/sub", true),
        ];
        let nested: Vec<&Member> = all.iter().filter(|m| m.dir != Path::new("/r")).collect();

        let lock = Changed::from_files(
            &nested,
            Path::new("/r"),
            &["sub/x.rs", "Cargo.lock"].map(PathBuf::from),
        );
        let inside =
            Changed::from_files(&nested, Path::new("/r"), &["sub/x.rs"].map(PathBuf::from));

        assert_eq!(lock, Changed::Workspace);
        assert_eq!(inside, Changed::Filterset("rdeps(=sub)".into()));
    }

    #[test]
    fn one_package_is_one_term() {
        let packages = ["a"].map(String::from);

        assert_eq!(
            compose(Some(SelectionPart::Packages(&packages)), &[], None).as_deref(),
            Some("package(=a)")
        );
    }

    #[test]
    fn two_packages_are_a_union() {
        let packages = ["a", "b"].map(String::from);

        assert_eq!(
            compose(Some(SelectionPart::Packages(&packages)), &[], None).as_deref(),
            Some("package(=a) | package(=b)")
        );
    }

    #[test]
    fn excluded_packages_are_negated() {
        let excluded = ["y", "z"].map(String::from);

        assert_eq!(
            compose(Some(SelectionPart::AllBut(&excluded)), &[], None).as_deref(),
            Some("not (package(=y) | package(=z))")
        );
    }

    #[test]
    fn a_package_and_a_user_filterset_intersect() {
        let packages = ["a"].map(String::from);
        let user = ["test(x)"].map(String::from);

        assert_eq!(
            compose(Some(SelectionPart::Packages(&packages)), &user, None).as_deref(),
            Some("(package(=a)) & (test(x))")
        );
    }

    #[test]
    fn a_lone_user_filterset_is_kept_and_several_are_a_union() {
        let one = ["test(x) | test(y)"].map(String::from);
        let two = ["test(x)", "kind(lib)"].map(String::from);

        assert_eq!(
            compose(None, &one, None).as_deref(),
            Some("test(x) | test(y)")
        );
        assert_eq!(
            compose(None, &two, None).as_deref(),
            Some("(test(x)) | (kind(lib))")
        );
    }

    #[test]
    fn changed_intersects_with_the_other_parts() {
        let packages = ["a"].map(String::from);
        let user = ["test(x)"].map(String::from);
        let changed = Some("rdeps(=b) | rdeps(=c)");

        assert_eq!(
            compose(None, &[], changed).as_deref(),
            Some("rdeps(=b) | rdeps(=c)")
        );
        assert_eq!(
            compose(Some(SelectionPart::Packages(&packages)), &[], changed).as_deref(),
            Some("(package(=a)) & (rdeps(=b) | rdeps(=c))")
        );
        assert_eq!(
            compose(None, &user, changed).as_deref(),
            Some("(test(x)) & (rdeps(=b) | rdeps(=c))")
        );
        assert_eq!(
            compose(Some(SelectionPart::Packages(&packages)), &user, changed).as_deref(),
            Some("(package(=a)) & (test(x)) & (rdeps(=b) | rdeps(=c))")
        );
    }

    #[test]
    fn no_part_gives_no_filterset() {
        assert_eq!(compose(None, &[], None), None);
    }
}
