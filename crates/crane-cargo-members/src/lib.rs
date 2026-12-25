//! What the crane-cargo command and its guard share: the members of a cargo
//! workspace as `cargo metadata` lists them, and the prefix of the guard's lines.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use cargo_metadata::{Metadata, MetadataCommand, PackageId};
use serde::{Deserialize, Serialize};

/// The start of every line of the guard, by which the command finds them in a
/// build log.
pub const GUARD_REPORT_PREFIX: &str = "crane-cargo guard: ";

/// A workspace member.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Member {
    /// The package id as cargo reports it.
    pub id: PackageId,
    /// The package name.
    pub name: String,
    /// The directory of the manifest.
    pub dir: PathBuf,
    /// Whether the package has a library whose doctests cargo runs.
    pub has_library: bool,
}

impl Member {
    /// The member with package id `id` called `name` whose manifest sits in `dir`.
    pub fn new(id: PackageId, name: &str, dir: PathBuf, has_library: bool) -> Self {
        Self {
            id,
            name: name.to_owned(),
            dir,
            has_library,
        }
    }

    /// A member for tests, whose package id is `name`. It is not `cfg(test)`,
    /// since the tests of the crates that depend on this one use it.
    pub fn fixture(name: &str, dir: impl Into<PathBuf>, has_library: bool) -> Self {
        let id = PackageId {
            repr: name.to_owned(),
        };

        Self::new(id, name, dir.into(), has_library)
    }
}

/// The member with the longest directory that is a prefix of `path`.
pub fn longest_prefix<'a>(
    members: impl Iterator<Item = &'a Member>,
    path: &Path,
) -> Option<&'a Member> {
    members
        .filter(|member| path.starts_with(&member.dir))
        .max_by_key(|member| member.dir.components().count())
}

/// Reads the workspace that contains `dir` with
/// `cargo metadata --offline --no-deps`, run by the program `cargo`.
///
/// # Errors
///
/// Fails when `cargo metadata` fails.
pub fn metadata(dir: &Path, cargo: &Path) -> Result<Metadata> {
    MetadataCommand::new()
        .cargo_path(cargo)
        .no_deps()
        .other_options(["--offline".to_owned()])
        .current_dir(dir)
        .exec()
        .with_context(|| format!("cannot read the cargo workspace in {}", dir.display()))
}

/// The members of the workspace, in the order of
/// [`Metadata::workspace_packages`].
///
/// # Errors
///
/// Fails when the manifest path of a member has no directory.
pub fn members(metadata: &Metadata) -> Result<Vec<Member>> {
    metadata
        .workspace_packages()
        .into_iter()
        .map(|package| {
            let dir = package
                .manifest_path
                .parent()
                .with_context(|| format!("{} has no manifest directory", package.name))?;
            let has_library = package.targets.iter().any(|target| {
                target.doctest && (target.is_lib() || target.is_proc_macro() || target.is_rlib())
            });

            Ok(Member::new(
                package.id.clone(),
                &package.name,
                dir.as_std_path().to_path_buf(),
                has_library,
            ))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::{Member, longest_prefix};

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
}
