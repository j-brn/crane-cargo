//! The cache directories of the user. The preferred one holds the records of
//! each git directory; a lock file is in the runtime directory or else in one of
//! these.

use std::env;
use std::ffi::OsString;
use std::path::{Component, Path, PathBuf};

use anyhow::{Context, Result, bail};

/// The directory of crane-cargo in a cache or runtime directory.
pub(crate) const DIR_NAME: &str = "crane-cargo";

/// The directory the environment variable `name` holds, when it is absolute.
pub(crate) fn absolute_variable(
    name: &str,
    variable: &dyn Fn(&str) -> Option<OsString>,
) -> Option<PathBuf> {
    variable(name)
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
}

/// The cache directories of the user, the preferred one first: `$XDG_CACHE_HOME`
/// and `$HOME/.cache`, each only when its variable is absolute.
pub(crate) fn cache_dirs(
    variable: &dyn Fn(&str) -> Option<OsString>,
) -> impl Iterator<Item = PathBuf> {
    [
        absolute_variable("XDG_CACHE_HOME", variable),
        absolute_variable("HOME", variable).map(|home| home.join(".cache")),
    ]
    .into_iter()
    .flatten()
}

/// The directory the record directories are in: in the cache directory, outside
/// the repository, so that a record planted there is never used.
pub(crate) struct RecordRoot {
    root: Option<PathBuf>,
    part: PathBuf,
}

impl RecordRoot {
    /// The record root in the preferred cache directory of the user, in which a
    /// record directory ends in `part`, a relative path, empty for none.
    pub(crate) fn of_user(part: &Path) -> Self {
        Self::of(&|name| env::var_os(name), part)
    }

    fn of(variable: &dyn Fn(&str) -> Option<OsString>, part: &Path) -> Self {
        Self {
            root: cache_dirs(variable)
                .next()
                .map(|cache| cache.join(DIR_NAME).join("records")),
            part: part.to_owned(),
        }
    }

    /// The record directory of `git_dir`, which repeats its path and ends in
    /// the part of this root, whether or not it exists.
    ///
    /// # Errors
    ///
    /// Fails without a cache directory, and when `git_dir` is not an absolute
    /// path or it or the part has a `..`.
    pub(crate) fn dir(&self, git_dir: &Path) -> Result<PathBuf> {
        let root = self
            .root
            .as_ref()
            .context("XDG_CACHE_HOME and HOME name no absolute directory")?;
        let dir = git_dir.join(&self.part);
        let mut components = dir.components();
        let absolute = components.next() == Some(Component::RootDir);
        let below = components.as_path();

        // The repository chooses this path, which must not lead out of `root`.
        if !absolute || !components.all(|part| matches!(part, Component::Normal(_))) {
            bail!(
                "the git directory {} is not an absolute path without `..`",
                dir.display()
            );
        }

        Ok(root.join(below))
    }
}

#[cfg(test)]
mod tests {
    use std::ffi::OsString;
    use std::path::{Path, PathBuf};

    use super::{RecordRoot, cache_dirs};

    fn variables<'a>(
        cache: Option<&'a str>,
        home: Option<&'a str>,
    ) -> impl Fn(&str) -> Option<OsString> + 'a {
        move |name| {
            match name {
                "XDG_CACHE_HOME" => cache,
                "HOME" => home,
                _ => None,
            }
            .map(OsString::from)
        }
    }

    #[test]
    fn only_absolute_cache_variables_name_a_directory_the_cache_one_first() {
        let dirs = |cache, home| cache_dirs(&variables(cache, home)).collect::<Vec<_>>();

        assert_eq!(
            dirs(Some("/cache"), Some("/home")),
            ["/cache", "/home/.cache"].map(PathBuf::from)
        );
        assert_eq!(
            dirs(Some("cache"), Some("/home")),
            [PathBuf::from("/home/.cache")]
        );
        assert!(dirs(Some(""), Some("home")).is_empty());
        assert!(dirs(None, None).is_empty());
    }

    #[test]
    fn a_record_directory_repeats_the_git_directory_below_the_records() {
        let root = RecordRoot::of(&variables(Some("/cache"), None), Path::new(""));

        assert_eq!(
            root.dir(Path::new("/work/.git")).ok(),
            Some(PathBuf::from("/cache/crane-cargo/records/work/.git"))
        );
    }

    #[test]
    fn a_record_directory_ends_in_the_part_of_its_root() {
        let dir = |part| {
            RecordRoot::of(&variables(Some("/cache"), None), Path::new(part))
                .dir(Path::new("/work/.git/worktrees/side"))
                .ok()
        };

        assert_eq!(
            dir("workspaces/services/api"),
            Some(PathBuf::from(
                "/cache/crane-cargo/records/work/.git/worktrees/side/workspaces/services/api"
            ))
        );
        assert_eq!(dir("workspaces/../../side"), None);
    }

    #[test]
    fn there_is_no_record_directory_for_a_path_that_could_lead_elsewhere() {
        let root = RecordRoot::of(&variables(Some("/cache"), None), Path::new(""));

        for git_dir in ["/work/../../etc", "/..", "work/.git", "../.git", ""] {
            assert!(root.dir(Path::new(git_dir)).is_err(), "{git_dir}");
        }

        let none = RecordRoot::of(&variables(Some("cache"), None), Path::new(""));

        assert!(none.dir(Path::new("/work/.git")).is_err());
    }
}
