//! The git repository of the working directory.

use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

use crate::process;

const BUILD_FILES: [&str; 5] = [
    "Cargo.toml",
    "Cargo.lock",
    "build.rs",
    "rust-toolchain",
    "rust-toolchain.toml",
];

/// The full hash of a commit: 40 or 64 lowercase hexadecimal digits.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String")]
pub(crate) struct Commit(String);

impl Commit {
    /// The hash as text.
    pub(crate) fn as_str(&self) -> &str {
        &self.0
    }

    /// The first seven digits.
    pub(crate) fn short(&self) -> &str {
        &self.0[..7]
    }
}

impl TryFrom<String> for Commit {
    type Error = anyhow::Error;

    fn try_from(text: String) -> Result<Self> {
        let hex = text
            .chars()
            .all(|c| c.is_ascii_digit() || matches!(c, 'a'..='f'));

        if !hex || !matches!(text.len(), 40 | 64) {
            bail!("not a full commit hash: {text:?}");
        }

        Ok(Self(text))
    }
}

#[cfg(test)]
impl Commit {
    /// A commit whose hash repeats `digit`.
    pub(crate) fn repeating(digit: char) -> Self {
        Self(digit.to_string().repeat(40))
    }
}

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

    fn command<I, S>(&self, args: I) -> Command
    where
        I: IntoIterator<Item = S>,
        S: AsRef<OsStr>,
    {
        let mut command = Command::new("git");
        command.arg("-C").arg(&self.root).args(args);
        command
    }

    fn git<I, S>(&self, args: I) -> Result<Vec<u8>>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<OsStr>,
    {
        process::stdout(&mut self.command(args))
    }

    fn output<I, S>(&self, args: I) -> Result<Output>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<OsStr>,
    {
        self.command(args).output().context("cannot run git")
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

    /// The commit `revision` names.
    pub(crate) fn resolve(&self, revision: &str) -> Result<Commit> {
        let spec = format!("{revision}^{{commit}}");
        let output = self
            .git(["rev-parse", "--verify", "--end-of-options", &spec])
            .with_context(|| format!("cannot resolve revision {revision:?}"))?;

        Commit::try_from(process::text(&output))
    }

    /// The files that differ between `revision` and the working tree.
    pub(crate) fn changed_since(&self, revision: &str) -> Result<Vec<PathBuf>> {
        let output = self.git(["diff", "--name-only", "--no-renames", "-z", revision, "--"])?;

        Ok(split_nul(&output))
    }

    /// The commit `HEAD` names, or `None` in a repository without commits.
    pub(crate) fn head(&self) -> Result<Option<Commit>> {
        let output = self.output(["rev-parse", "--verify", "--quiet", "HEAD^{commit}"])?;

        if yes_or_no(&output, "cannot read HEAD")? {
            Commit::try_from(process::text(&output.stdout)).map(Some)
        } else {
            Ok(None)
        }
    }

    /// Whether `revision` is `HEAD` or one of its ancestors.
    pub(crate) fn is_ancestor(&self, revision: &Commit) -> Result<bool> {
        let output = self.output(["merge-base", "--is-ancestor", revision.as_str(), "HEAD"])?;

        yes_or_no(&output, "cannot compare a revision with HEAD")
    }

    /// Whether one of `paths` differs between `revision` and the working tree.
    pub(crate) fn differs(&self, revision: &Commit, paths: &[PathBuf]) -> Result<bool> {
        let head = [
            "--no-optional-locks",
            "--literal-pathspecs",
            "diff",
            "--quiet",
            revision.as_str(),
            "--",
        ]
        .map(OsStr::new);
        let output = self.output(
            head.into_iter()
                .chain(paths.iter().map(|path| path.as_os_str())),
        )?;

        yes_or_no(&output, "cannot compare a revision with the working tree").map(|same| !same)
    }

    /// The `flake.nix` and `flake.lock` of the flake nix finds from `dir`: in
    /// the nearest directory from `dir` up to the root that holds a
    /// `flake.nix`.
    pub(crate) fn flake_files(&self, dir: &Path) -> [PathBuf; 2] {
        let flake_dir = dir
            .ancestors()
            .take_while(|ancestor| ancestor.starts_with(&self.root))
            .find(|ancestor| ancestor.join("flake.nix").exists())
            .and_then(|ancestor| ancestor.strip_prefix(&self.root).ok())
            .unwrap_or(Path::new(""));

        ["flake.nix", "flake.lock"].map(|name| flake_dir.join(name))
    }

    /// Whether the tracked files, the index included, match `HEAD`. Untracked
    /// files do not count; intent-to-add files do.
    pub(crate) fn is_clean(&self) -> Result<bool> {
        let output = self.git([
            "--no-optional-locks",
            "status",
            "--porcelain",
            "--untracked-files=no",
        ])?;

        Ok(output.is_empty())
    }

    /// The directory under the git directory that holds the links and records
    /// of `crane-cargo`.
    pub(crate) fn crane_cargo_dir(&self) -> Result<PathBuf> {
        let output = self.git(["rev-parse", "--absolute-git-dir"])?;

        Ok(PathBuf::from(process::text(&output)).join("crane-cargo"))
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

fn yes_or_no(output: &Output, failure: &str) -> Result<bool> {
    match output.status.code() {
        Some(0) => Ok(true),
        Some(1) => Ok(false),
        _ => bail!("{failure}: {}", process::text(&output.stderr)),
    }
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
    use std::fs;
    use std::os::unix::ffi::OsStrExt;
    use std::path::PathBuf;
    use std::process::Command;

    use super::{Commit, WorkingTree, seen_by_build, split_nul};

    fn git(tree: &WorkingTree, args: &[&str]) {
        let status = Command::new("git")
            .arg("-C")
            .arg(tree.root())
            .args(args)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_SYSTEM", "/dev/null")
            .status()
            .expect("start git");

        assert!(status.success(), "git {args:?}");
    }

    fn initialised() -> (tempfile::TempDir, WorkingTree) {
        let dir = tempfile::tempdir().expect("temporary directory");
        let tree = WorkingTree {
            root: dir.path().to_owned(),
        };

        git(&tree, &["init", "--quiet"]);

        (dir, tree)
    }

    fn commit(tree: &WorkingTree, message: &str) -> Commit {
        git(tree, &["add", "--all"]);
        git(
            tree,
            &[
                "-c",
                "user.name=test",
                "-c",
                "user.email=test@example.invalid",
                "commit",
                "--quiet",
                "--allow-empty",
                "--message",
                message,
            ],
        );

        tree.head().expect("read HEAD").expect("a commit")
    }

    #[test]
    fn a_repository_without_commits_has_no_head() {
        let (_dir, tree) = initialised();

        assert_eq!(tree.head().expect("read HEAD"), None);

        let first = commit(&tree, "first");

        assert_eq!(tree.head().expect("read HEAD"), Some(first));
    }

    #[test]
    fn an_ancestor_is_an_earlier_commit_of_head_or_head_itself() {
        let (_dir, tree) = initialised();
        let first = commit(&tree, "first");
        git(&tree, &["checkout", "--quiet", "-b", "side"]);
        let sibling = commit(&tree, "on the side branch");
        git(&tree, &["checkout", "--quiet", "-"]);
        let head = commit(&tree, "second");

        assert!(tree.is_ancestor(&first).expect("compare"));
        assert!(tree.is_ancestor(&head).expect("compare"));
        assert!(!tree.is_ancestor(&sibling).expect("compare"));
        assert!(tree.is_ancestor(&Commit::repeating('1')).is_err());
    }

    #[test]
    fn only_the_named_paths_are_compared_with_a_revision() {
        let (dir, tree) = initialised();
        fs::create_dir(dir.path().join("sub")).expect("create a directory");
        fs::write(dir.path().join("sub/flake.nix"), "{ }").expect("write a file");
        let head = commit(&tree, "flake");
        let flake = tree.flake_files(&dir.path().join("sub"));

        fs::write(dir.path().join("other.rs"), "").expect("write a file");
        git(&tree, &["add", "other.rs"]);

        assert!(!tree.differs(&head, &flake).expect("compare"));

        fs::write(dir.path().join("sub/flake.lock"), "{ }").expect("write a file");
        git(&tree, &["add", "sub/flake.lock"]);

        assert!(tree.differs(&head, &flake).expect("compare"));
    }

    #[test]
    fn the_flake_is_the_nearest_one_up_to_the_root() {
        let (dir, tree) = initialised();
        let deeper = dir.path().join("sub/deeper");
        fs::create_dir_all(&deeper).expect("create a directory");

        assert_eq!(
            tree.flake_files(&deeper),
            ["flake.nix", "flake.lock"].map(PathBuf::from)
        );

        fs::write(dir.path().join("flake.nix"), "{ }").expect("write a file");
        fs::write(dir.path().join("sub/flake.nix"), "{ }").expect("write a file");

        assert_eq!(
            tree.flake_files(&deeper),
            ["sub/flake.nix", "sub/flake.lock"].map(PathBuf::from)
        );
        assert_eq!(
            tree.flake_files(dir.path()),
            ["flake.nix", "flake.lock"].map(PathBuf::from)
        );
    }

    #[test]
    fn intent_to_add_files_count_as_changes_and_untracked_files_do_not() {
        let (dir, tree) = initialised();

        fs::write(dir.path().join("new.rs"), "").expect("write a file");

        assert!(tree.is_clean().expect("read the status"));

        git(&tree, &["add", "-N", "new.rs"]);

        assert!(!tree.is_clean().expect("read the status"));
    }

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
