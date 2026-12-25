//! The git repository of the working directory.

use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::{fs, iter};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

use crate::process;

// git's exit code for a fatal error, which covers both no work tree and one
// git refuses, such as a repository of another owner.
const GIT_FATAL: i32 = 128;
// Nix finds the repository from the working directory and ignores these. A
// hook in a linked worktree exports `GIT_DIR` alone, so git would take the
// working directory for the top level, even in a subdirectory.
const REPOSITORY_VARIABLES: [&str; 3] = ["GIT_DIR", "GIT_WORK_TREE", "GIT_COMMON_DIR"];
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
    pub(super) root: PathBuf,
}

/// The directory of the flake nix finds from a directory of a working tree,
/// with the flake's files.
#[derive(Debug)]
pub(crate) struct FlakeDir {
    path: PathBuf,
    relative: PathBuf,
    files: [PathBuf; 2],
}

impl FlakeDir {
    /// The directory itself, which holds the `flake.nix`.
    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    /// The directory relative to the root of the working tree, empty at the
    /// root.
    pub(crate) fn relative(&self) -> &Path {
        &self.relative
    }

    /// The `flake.nix` and `flake.lock`, relative to the root of the working
    /// tree.
    pub(crate) fn files(&self) -> &[PathBuf] {
        &self.files
    }

    /// The `flake.lock`, relative to the root of the working tree.
    pub(crate) fn lock(&self) -> &Path {
        &self.files[1]
    }
}

impl WorkingTree {
    /// Opens the working tree that contains the working directory, or `None`
    /// when git finds none there or finds one it refuses, such as a repository
    /// of another owner.
    ///
    /// # Errors
    ///
    /// Fails when git cannot start or fails for another reason.
    pub(crate) fn open() -> Result<Option<Self>> {
        Self::open_from(Command::new("git"))
    }

    fn open_from(mut git: Command) -> Result<Option<Self>> {
        let output =
            process::output(as_nix_reads(&mut git).args(["rev-parse", "--show-toplevel"]))?;

        match output.status.code() {
            Some(0) => Ok(Some(Self {
                root: path_line(&output.stdout),
            })),
            Some(GIT_FATAL) => Ok(None),
            _ => bail!(
                "cannot find the git working tree: {}",
                process::text(&output.stderr)
            ),
        }
    }

    /// The top directory of the working tree.
    pub(crate) fn root(&self) -> &Path {
        &self.root
    }

    pub(super) fn command<I, S>(&self, args: I) -> Command
    where
        I: IntoIterator<Item = S>,
        S: AsRef<OsStr>,
    {
        let mut command = Command::new("git");
        as_nix_reads(&mut command)
            .arg("-C")
            .arg(&self.root)
            .args(args);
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
        process::output(&mut self.command(args))
    }

    /// The untracked files that git does not ignore, relative to the top
    /// directory, except those under the absolute path `directory`.
    pub(crate) fn untracked_outside(&self, directory: &Path) -> Result<Vec<PathBuf>> {
        let output = self.git(["ls-files", "--others", "--exclude-standard", "-z"])?;

        Ok(split_nul(&output)
            .into_iter()
            .filter(|path| !self.root.join(path).starts_with(directory))
            .collect())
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

    /// The number of commits `HEAD` has on top of `revision`, or `None` when
    /// `revision` is not `HEAD` or one of its ancestors.
    pub(crate) fn commits_since(&self, revision: &Commit) -> Result<Option<u64>> {
        let range = format!("{}...HEAD", revision.as_str());
        let output = self.git(["rev-list", "--left-right", "--count", &range])?;
        let counts = process::text(&output);
        let (only_revision, only_head) = counts
            .split_once('\t')
            .context("git rev-list did not print two counts")?;

        if only_revision != "0" {
            return Ok(None);
        }

        only_head
            .parse()
            .map(Some)
            .context("git rev-list did not print a count")
    }

    /// The hash of the tree of `HEAD`.
    pub(crate) fn head_tree(&self) -> Result<String> {
        let output = self.git(["rev-parse", "--verify", "HEAD^{tree}"])?;

        Ok(process::text(&output))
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

    /// The directory of the flake nix finds from `dir`: the nearest one from
    /// `dir` up to the root that holds a `flake.nix`, or `None` when none does.
    pub(crate) fn flake_dir(&self, dir: &Path) -> Option<FlakeDir> {
        let path = dir
            .ancestors()
            .take_while(|ancestor| ancestor.starts_with(&self.root))
            .find(|ancestor| ancestor.join("flake.nix").exists())?;
        let relative = path.strip_prefix(&self.root).ok()?;

        Some(FlakeDir {
            path: path.to_owned(),
            relative: relative.to_owned(),
            files: ["flake.nix", "flake.lock"].map(|name| relative.join(name)),
        })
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

    /// Whether git tracks `path`, relative to the top directory; an
    /// intent-to-add file counts.
    pub(crate) fn tracks(&self, path: &Path) -> Result<bool> {
        let head = ["--no-optional-locks", "--literal-pathspecs"].map(OsStr::new);
        let tail = ["ls-files", "--error-unmatch", "--"].map(OsStr::new);
        let output = self.output(head.into_iter().chain(tail).chain([path.as_os_str()]))?;

        yes_or_no(&output, "cannot ask whether git tracks a file")
    }

    /// The git directory of this working tree.
    pub(crate) fn git_dir(&self) -> Result<PathBuf> {
        let output = self.git(["rev-parse", "--absolute-git-dir"])?;

        Ok(path_line(&output))
    }

    /// The git directory of each worktree of the repository, this one included.
    pub(crate) fn worktree_git_dirs(&self) -> Result<Vec<PathBuf>> {
        let output = self.git(["rev-parse", "--path-format=absolute", "--git-common-dir"])?;
        let common = path_line(&output);
        let linked = fs::read_dir(common.join("worktrees"))
            .into_iter()
            .flatten()
            .flatten()
            .map(|entry| entry.path());

        Ok(iter::once(common).chain(linked).collect())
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

// Makes git see the repository as nix does. A replace ref, a graft file or a
// commit-graph could also fake which commits `HEAD` descends from.
fn as_nix_reads(command: &mut Command) -> &mut Command {
    for name in REPOSITORY_VARIABLES {
        command.env_remove(name);
    }

    command
        .env("GIT_NO_REPLACE_OBJECTS", "1")
        .env("GIT_GRAFT_FILE", "/dev/null")
        .args(["-c", "core.commitGraph=false"])
        // Git prints this hint for any graft file it opens, `/dev/null` too.
        .args(["-c", "advice.graftFileDeprecated=false"])
}

fn yes_or_no(output: &Output, failure: &str) -> Result<bool> {
    match output.status.code() {
        Some(0) => Ok(true),
        Some(1) => Ok(false),
        _ => bail!("{failure}: {}", process::text(&output.stderr)),
    }
}

// The one path git printed, byte for byte: a name need not be UTF-8 and may end
// in a space.
fn path_line(output: &[u8]) -> PathBuf {
    PathBuf::from(OsStr::from_bytes(
        output.strip_suffix(b"\n").unwrap_or(output),
    ))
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
    use std::path::{Path, PathBuf};
    use std::process::Command;

    use super::super::fixture::{commit, git, initialised, tracked_file};
    use super::{Commit, WorkingTree, seen_by_build, split_nul};

    #[test]
    fn a_git_dir_from_the_environment_does_not_move_the_root() {
        let (dir, _tree) = tracked_file();
        let sub = dir.path().join("sub");
        let mut git = Command::new("git");

        fs::create_dir(&sub).expect("create a directory");
        git.current_dir(&sub)
            .env("GIT_DIR", dir.path().join(".git"));

        let opened = WorkingTree::open_from(git)
            .expect("open the working tree")
            .expect("a working tree");

        assert_eq!(
            opened.root(),
            fs::canonicalize(dir.path()).expect("resolve the directory")
        );
        assert!(
            opened
                .command(["status"])
                .get_envs()
                .any(|(name, value)| name == "GIT_DIR" && value.is_none())
        );
    }

    #[test]
    fn a_repository_without_commits_has_no_head() {
        let (_dir, tree) = initialised();

        assert_eq!(tree.head().expect("read HEAD"), None);

        let first = commit(&tree, "first");

        assert_eq!(tree.head().expect("read HEAD"), Some(first));
    }

    #[test]
    fn head_counts_its_commits_since_itself_and_its_ancestors_only() {
        let (_dir, tree) = initialised();
        let [first, sibling, second] = forked(&tree);
        let head = commit(&tree, "third");
        let since = |revision| tree.commits_since(revision).expect("count");

        assert_eq!(since(&first), Some(2));
        assert_eq!(since(&second), Some(1));
        assert_eq!(since(&head), Some(0));
        assert_eq!(since(&sibling), None);
        assert!(tree.commits_since(&Commit::repeating('1')).is_err());
    }

    #[test]
    fn a_replace_ref_does_not_make_a_commit_an_ancestor() {
        let (_dir, tree) = initialised();
        let [first, sibling, head] = forked(&tree);
        let parents = [head.as_str(), first.as_str(), sibling.as_str()];

        git(&tree, &[&["replace", "--graft"][..], &parents].concat());

        assert_eq!(tree.commits_since(&sibling).expect("count"), None);
    }

    #[test]
    fn a_graft_file_does_not_make_a_commit_an_ancestor() {
        let (dir, tree) = initialised();
        let [first, sibling, head] = forked(&tree);
        let graft = [head.as_str(), first.as_str(), sibling.as_str()].join(" ");

        fs::write(dir.path().join(".git/info/grafts"), graft + "\n").expect("write a file");

        assert_eq!(tree.commits_since(&sibling).expect("count"), None);
    }

    // Returns a first commit, one on a side branch and `HEAD`, which does not
    // descend from the side branch.
    fn forked(tree: &WorkingTree) -> [Commit; 3] {
        let first = commit(tree, "first");

        git(tree, &["checkout", "--quiet", "-b", "side"]);
        let sibling = commit(tree, "on the side branch");

        git(tree, &["checkout", "--quiet", "-"]);
        let head = commit(tree, "second");

        [first, sibling, head]
    }

    #[test]
    fn a_git_directory_keeps_the_exact_bytes_of_its_path() {
        let dir = tempfile::tempdir().expect("temporary directory");
        let base = fs::canonicalize(dir.path()).expect("resolve the directory");
        let tree = WorkingTree {
            root: base.join(OsStr::from_bytes(b"work\xff")),
        };
        let git_dir = base.join(OsStr::from_bytes(b"git\xff "));

        fs::create_dir(&tree.root).expect("create a directory");
        let separate = [OsStr::new("init"), OsStr::new("--separate-git-dir")];
        let status = tree
            .command(separate.into_iter().chain([git_dir.as_os_str()]))
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_SYSTEM", "/dev/null")
            .output()
            .expect("start git")
            .status;

        assert!(status.success(), "git init");
        assert_eq!(tree.git_dir().expect("a directory"), git_dir);
        assert_eq!(tree.worktree_git_dirs().expect("list them"), [git_dir]);
    }

    #[test]
    fn every_worktree_has_its_git_directory_listed() {
        let (dir, main) = tracked_file();

        git(&main, &["worktree", "add", "--quiet", "linked"]);

        let linked = WorkingTree {
            root: dir.path().join("linked"),
        };
        let own = |tree: &WorkingTree| tree.git_dir().expect("a directory");

        for tree in [&main, &linked] {
            let dirs = tree.worktree_git_dirs().expect("list them");

            assert_eq!(dirs, [own(&main), own(&linked)]);
        }
    }

    #[test]
    fn only_the_named_paths_are_compared_with_a_revision() {
        let (dir, tree) = initialised();
        fs::create_dir(dir.path().join("sub")).expect("create a directory");
        fs::write(dir.path().join("sub/flake.nix"), "{ }").expect("write a file");
        let head = commit(&tree, "flake");
        let flake_dir = tree.flake_dir(&dir.path().join("sub")).expect("a flake");

        fs::write(dir.path().join("other.rs"), "").expect("write a file");
        git(&tree, &["add", "other.rs"]);

        assert!(!tree.differs(&head, flake_dir.files()).expect("compare"));

        fs::write(dir.path().join("sub/flake.lock"), "{ }").expect("write a file");
        git(&tree, &["add", "sub/flake.lock"]);

        assert!(tree.differs(&head, flake_dir.files()).expect("compare"));
    }

    #[test]
    fn the_flake_dir_is_the_nearest_one_up_to_the_root() {
        let (dir, tree) = initialised();
        let deeper = dir.path().join("sub/deeper");
        fs::create_dir_all(&deeper).expect("create a directory");

        assert!(tree.flake_dir(&deeper).is_none());

        fs::write(dir.path().join("flake.nix"), "{ }").expect("write a file");

        let top = tree.flake_dir(&deeper).expect("a flake");

        assert_eq!(top.path(), dir.path());
        assert_eq!(top.relative(), Path::new(""));
        assert_eq!(top.files(), ["flake.nix", "flake.lock"].map(PathBuf::from));

        fs::write(dir.path().join("sub/flake.nix"), "{ }").expect("write a file");

        let sub = tree.flake_dir(&deeper).expect("a flake");

        assert_eq!(sub.path(), dir.path().join("sub"));
        assert_eq!(sub.relative(), Path::new("sub"));
        assert_eq!(
            sub.files(),
            ["sub/flake.nix", "sub/flake.lock"].map(PathBuf::from)
        );
    }

    #[test]
    fn a_flake_above_the_root_is_not_found() {
        let outer = tempfile::tempdir().expect("temporary directory");
        let root = outer.path().join("repository");
        fs::create_dir(&root).expect("create a directory");
        fs::write(outer.path().join("flake.nix"), "{ }").expect("write a file");
        let tree = WorkingTree { root };

        assert!(tree.flake_dir(tree.root()).is_none());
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
    fn untracked_files_under_the_given_directory_are_left_out() {
        let (dir, tree) = initialised();
        let target = dir.path().join("target");

        fs::create_dir_all(target.join("debug")).expect("create directory");
        fs::write(target.join("debug/app"), "").expect("write a file");
        fs::write(dir.path().join("new.rs"), "").expect("write a file");

        assert_eq!(
            tree.untracked_outside(&target).expect("list the files"),
            [PathBuf::from("new.rs")]
        );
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

    #[test]
    fn a_file_is_tracked_when_it_is_in_the_index() {
        let (dir, tree) = tracked_file();

        fs::write(dir.path().join(".gitignore"), "ignored.rs\n").expect("write a file");
        fs::write(dir.path().join("ignored.rs"), "").expect("write a file");
        fs::write(dir.path().join("new.rs"), "").expect("write a file");

        let tracks = |path: &str| tree.tracks(Path::new(path)).expect("ask git");

        assert!(tracks("a.rs"));
        assert!(!tracks("new.rs"));
        assert!(!tracks("ignored.rs"));
        assert!(!tracks("absent.rs"));

        git(&tree, &["add", "-N", "new.rs"]);

        assert!(tracks("new.rs"));
    }
}
