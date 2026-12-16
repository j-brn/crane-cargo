//! The git repository of the working directory.

use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result};

use crate::process;

const BUILD_FILES: [&str; 5] = [
    "Cargo.toml",
    "Cargo.lock",
    "build.rs",
    "rust-toolchain",
    "rust-toolchain.toml",
];

/// A git working tree. Every path it takes or returns is relative to its root.
#[derive(Debug)]
pub(crate) struct WorkingTree {
    root: PathBuf,
}

impl WorkingTree {
    /// Opens the working tree that contains the working directory.
    ///
    /// # Errors
    ///
    /// Fails outside a git repository.
    pub(crate) fn open() -> Result<Self> {
        let output = process::stdout(Command::new("git").args(["rev-parse", "--show-toplevel"]))
            .context("crane-cargo needs a git repository")?;

        Ok(Self {
            root: PathBuf::from(process::text(&output)),
        })
    }

    /// The top directory of the working tree.
    pub(crate) fn root(&self) -> &Path {
        &self.root
    }

    fn git<I, S>(&self, args: I) -> Result<Vec<u8>>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<OsStr>,
    {
        process::stdout(Command::new("git").arg("-C").arg(&self.root).args(args))
    }

    /// The untracked files that git does not ignore.
    pub(crate) fn untracked(&self) -> Result<Vec<PathBuf>> {
        let output = self.git(["ls-files", "--others", "--exclude-standard", "-z"])?;

        Ok(split_nul(&output))
    }

    /// Marks `paths` as intent-to-add.
    pub(crate) fn add_intent(&self, paths: &[PathBuf]) -> Result<()> {
        let head = ["--literal-pathspecs", "add", "-N", "--"].map(OsStr::new);

        self.git(
            head.into_iter()
                .chain(paths.iter().map(|path| path.as_os_str())),
        )
        .map(drop)
    }

    /// The full hash of the commit `revision` names.
    pub(crate) fn resolve(&self, revision: &str) -> Result<String> {
        let spec = format!("{revision}^{{commit}}");
        let output = self
            .git(["rev-parse", "--verify", "--end-of-options", &spec])
            .with_context(|| format!("cannot resolve revision {revision:?}"))?;

        Ok(process::text(&output))
    }

    /// The files that differ between `revision` and the working tree.
    pub(crate) fn changed_since(&self, revision: &str) -> Result<Vec<PathBuf>> {
        let output = self.git(["diff", "--name-only", "--no-renames", "-z", revision, "--"])?;

        Ok(split_nul(&output))
    }

    /// The absolute path of the git directory.
    pub(crate) fn git_dir(&self) -> Result<PathBuf> {
        let output = self.git(["rev-parse", "--absolute-git-dir"])?;

        Ok(PathBuf::from(process::text(&output)))
    }
}

/// The untracked `paths` the build may see: those in or equal to one of
/// `entries`, cargo's manifests, lock files, build scripts and toolchain files
/// wherever they are, and anything under a `.cargo` directory.
pub(crate) fn seen_by_build(paths: &[PathBuf], entries: &[PathBuf]) -> Vec<PathBuf> {
    paths
        .iter()
        .filter(|path| {
            entries.iter().any(|entry| path.starts_with(entry))
                || path
                    .file_name()
                    .is_some_and(|name| BUILD_FILES.iter().any(|file| name == *file))
                || path.components().any(|part| part.as_os_str() == ".cargo")
        })
        .cloned()
        .collect()
}

fn split_nul(output: &[u8]) -> Vec<PathBuf> {
    output
        .split(|byte| *byte == 0)
        .filter(|part| !part.is_empty())
        .map(|part| PathBuf::from(OsStr::from_bytes(part)))
        .collect()
}

#[cfg(test)]
mod tests {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;
    use std::path::PathBuf;

    use super::{seen_by_build, split_nul};

    #[test]
    fn nul_separated_output_keeps_spaces_and_drops_the_trailing_empty_part() {
        assert_eq!(split_nul(b"a b\0c\0"), ["a b", "c"].map(PathBuf::from));
        assert!(split_nul(b"").is_empty());
    }

    #[test]
    fn nul_separated_output_keeps_non_utf8_names() {
        let paths = split_nul(b"a\xffb\0c\0");

        assert_eq!(paths.len(), 2);
        assert_eq!(paths[0], PathBuf::from(OsStr::from_bytes(b"a\xffb")));
    }

    #[test]
    fn untracked_scope_is_by_path_component() {
        let untracked = [
            "src/new.rs",
            "srcs/x.rs",
            "Cargo.toml",
            "docs/a.png",
            "sub/src/y.rs",
        ]
        .map(PathBuf::from);
        let entries = ["src", "Cargo.toml"].map(PathBuf::from);

        assert_eq!(
            seen_by_build(&untracked, &entries),
            ["src/new.rs", "Cargo.toml"].map(PathBuf::from)
        );
    }

    #[test]
    fn cargo_inputs_count_wherever_they_are() {
        let untracked = [
            "other/Cargo.toml",
            "other/Cargo.lock",
            "x/build.rs",
            "rust-toolchain",
            "y/rust-toolchain.toml",
            "z/.cargo/config.toml",
            ".cargo/config.toml",
            "docs/Cargo.toml.bak",
            "notes/build.rs.txt",
            "a/cargo/x",
        ]
        .map(PathBuf::from);

        assert_eq!(
            seen_by_build(&untracked, &[]),
            [
                "other/Cargo.toml",
                "other/Cargo.lock",
                "x/build.rs",
                "rust-toolchain",
                "y/rust-toolchain.toml",
                "z/.cargo/config.toml",
                ".cargo/config.toml",
            ]
            .map(PathBuf::from)
        );
    }
}
