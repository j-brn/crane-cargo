//! The cargo workspace of a directory: its members and target directory.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use cargo_metadata::{MetadataCommand, PackageId};
use serde::{Deserialize, Serialize};

use crate::real_cargo;

/// A workspace member.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Member {
    pub(crate) id: PackageId,
    pub(crate) name: String,
    pub(crate) dir: PathBuf,
    pub(crate) has_library: bool,
}

impl Member {
    /// The member with package id `id` called `name` whose manifest sits in `dir`.
    pub(crate) fn new(id: PackageId, name: &str, dir: PathBuf, has_library: bool) -> Self {
        Self {
            id,
            name: name.to_owned(),
            dir,
            has_library,
        }
    }

    #[cfg(test)]
    pub(crate) fn fixture(name: &str, dir: impl Into<PathBuf>, has_library: bool) -> Self {
        Self::new(package_id(name), name, dir.into(), has_library)
    }
}

/// A package id whose text is `repr`.
#[cfg(test)]
pub(crate) fn package_id(repr: &str) -> PackageId {
    PackageId {
        repr: repr.to_owned(),
    }
}

/// What `cargo metadata` says about the workspace.
#[derive(Debug)]
pub(crate) struct Workspace {
    pub(crate) root: PathBuf,
    pub(crate) target_directory: PathBuf,
    pub(crate) members: Vec<Member>,
}

impl Workspace {
    /// Reads the workspace that contains `dir` with the real cargo's
    /// `cargo metadata --offline --no-deps`.
    ///
    /// # Errors
    ///
    /// Fails when the real cargo is unknown or `cargo metadata` fails.
    pub(crate) fn load(dir: &Path) -> Result<Self> {
        let metadata = MetadataCommand::new()
            .cargo_path(real_cargo::path()?)
            .no_deps()
            .other_options(["--offline".to_owned()])
            .current_dir(dir)
            .exec()
            .with_context(|| format!("cannot read the cargo workspace in {}", dir.display()))?;
        let members = metadata
            .workspace_packages()
            .into_iter()
            .map(|package| {
                let dir = package
                    .manifest_path
                    .parent()
                    .with_context(|| format!("{} has no manifest directory", package.name))?;
                let has_library = package.targets.iter().any(|target| {
                    target.doctest
                        && (target.is_lib() || target.is_proc_macro() || target.is_rlib())
                });

                Ok(Member::new(
                    package.id.clone(),
                    &package.name,
                    dir.as_std_path().to_path_buf(),
                    has_library,
                ))
            })
            .collect::<Result<Vec<_>>>()?;

        Ok(Self {
            root: metadata.workspace_root.into_std_path_buf(),
            target_directory: metadata.target_directory.into_std_path_buf(),
            members,
        })
    }

    /// The member whose directory holds `dir`, as cargo would select it from
    /// there. A package at the workspace root is selected only when the
    /// workspace has other members; alone, it is what an unselected run covers.
    pub(crate) fn member_at(&self, dir: &Path) -> Option<&Member> {
        longest_prefix(self.members.iter(), dir)
            .filter(|member| member.dir != self.root || self.members.len() > 1)
    }

    /// The members that live below the workspace root directory.
    pub(crate) fn nested_members(&self) -> Vec<&Member> {
        self.members
            .iter()
            .filter(|member| member.dir != self.root)
            .collect()
    }
}

/// The member with the longest directory that is a prefix of `path`.
pub(crate) fn longest_prefix<'a>(
    members: impl Iterator<Item = &'a Member>,
    path: &Path,
) -> Option<&'a Member> {
    members
        .filter(|member| path.starts_with(&member.dir))
        .max_by_key(|member| member.dir.components().count())
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::{Member, Workspace, longest_prefix};

    fn workspace(members: Vec<Member>) -> Workspace {
        Workspace {
            root: "/r".into(),
            target_directory: "/r/target".into(),
            members,
        }
    }

    #[test]
    fn longest_directory_wins() {
        let members = [
            Member::fixture("outer", "/r/a", true),
            Member::fixture("inner", "/r/a/b", true),
        ];

        let found = longest_prefix(members.iter(), Path::new("/r/a/b/src/lib.rs"));

        assert_eq!(found.map(|m| m.name.as_str()), Some("inner"));
    }

    #[test]
    fn prefix_is_by_component() {
        let members = [Member::fixture("a", "/r/a", true)];

        assert!(longest_prefix(members.iter(), Path::new("/r/ab/x.rs")).is_none());
    }

    #[test]
    fn root_package_is_selected_only_beside_other_members() {
        let alone = workspace(vec![Member::fixture("top", "/r", true)]);
        let beside = workspace(vec![
            Member::fixture("top", "/r", true),
            Member::fixture("sub", "/r/sub", true),
        ]);

        assert!(alone.member_at(Path::new("/r")).is_none());
        assert!(alone.member_at(Path::new("/r/src")).is_none());
        assert_eq!(
            beside.member_at(Path::new("/r")).map(|m| m.name.as_str()),
            Some("top")
        );
        assert_eq!(
            beside
                .member_at(Path::new("/r/sub/src"))
                .map(|m| m.name.as_str()),
            Some("sub")
        );
    }

    #[test]
    fn nested_members_leave_out_the_root_package() {
        let beside = workspace(vec![
            Member::fixture("top", "/r", true),
            Member::fixture("sub", "/r/sub", true),
        ]);

        let names: Vec<_> = beside
            .nested_members()
            .iter()
            .map(|m| m.name.as_str())
            .collect();

        assert_eq!(names, ["sub"]);
    }
}
