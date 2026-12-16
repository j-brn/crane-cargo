//! The nextest filterset for the packages that changed files belong to.

use std::collections::BTreeSet;
use std::path::Path;

use crate::workspace::{self, Member};

/// The packages a change selects.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Changed {
    /// A changed file belongs to no member, so the whole workspace is selected.
    Workspace,
    /// A nextest filterset over the packages and everything that depends on them.
    Filterset(String),
}

/// Maps the changed files, relative to `root`, to `members` and builds the
/// filterset. `members` leaves out a package that sits at the workspace root.
pub(crate) fn changed(members: &[&Member], root: &Path, files: &[String]) -> Changed {
    let mut names = BTreeSet::new();

    for file in files {
        match workspace::longest_prefix(members.iter().copied(), &root.join(file)) {
            Some(member) => {
                names.insert(member.name.as_str());
            }
            None => return Changed::Workspace,
        }
    }

    let terms: Vec<String> = names.iter().map(|name| format!("rdeps(={name})")).collect();

    Changed::Filterset(terms.join(" | "))
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use cargo_metadata::PackageId;

    use super::{Changed, changed};
    use crate::workspace::Member;

    fn member(name: &str, dir: PathBuf) -> Member {
        let id = PackageId {
            repr: name.to_owned(),
        };

        Member::new(id, name, dir, true)
    }

    fn members(dirs: &[&str]) -> Vec<Member> {
        dirs.iter()
            .map(|dir| member(&dir.replace('/', "-"), Path::new("/r").join(dir)))
            .collect()
    }

    fn files(paths: &[&str]) -> Vec<String> {
        paths.iter().map(|p| (*p).to_owned()).collect()
    }

    fn run(members: &[Member], paths: &[&str]) -> Changed {
        let refs: Vec<&Member> = members.iter().collect();

        changed(&refs, Path::new("/r"), &files(paths))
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
            member("top", PathBuf::from("/r")),
            member("sub", PathBuf::from("/r/sub")),
        ];
        let nested: Vec<&Member> = all.iter().filter(|m| m.dir != Path::new("/r")).collect();

        let lock = changed(
            &nested,
            Path::new("/r"),
            &files(&["sub/x.rs", "Cargo.lock"]),
        );
        let inside = changed(&nested, Path::new("/r"), &files(&["sub/x.rs"]));

        assert_eq!(lock, Changed::Workspace);
        assert_eq!(inside, Changed::Filterset("rdeps(=sub)".into()));
    }
}
