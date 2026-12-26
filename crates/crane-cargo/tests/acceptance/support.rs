//! The fixture repository the acceptance tests call `crane-cargo` in, and the
//! assertions on a call's outcome.

use std::env;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::iter;
use std::os::unix::fs as unix_fs;
use std::path::{Path, PathBuf};
use std::process::{self, Command, ExitStatus};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::Value;
use tempfile::TempDir;

const LIBRARY: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");
pub(crate) const BINARY: &str = env!("CARGO_BIN_EXE_crane-cargo");
/// The recorded base of `test` on the dev profile.
pub(crate) const TEST_BUILD: &str = "test-build-dev-base";
/// The recorded base of `build` and `run` on the dev profile.
pub(crate) const PACKAGE_BASE: &str = "package-dev-base";
/// The variable naming the real cargo.
pub(crate) const REAL_CARGO: &str = "CRANE_CARGO_REAL_CARGO";
const NO_GIT_CONFIG: [(&str, &str); 2] = [
    ("GIT_CONFIG_GLOBAL", "/dev/null"),
    ("GIT_CONFIG_SYSTEM", "/dev/null"),
];
// Inherited from a runner inside a git hook, these would point git at the
// developer's repository instead of the fixture.
const REPOSITORY_VARIABLES: [&str; 6] = [
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_INDEX_FILE",
    "GIT_COMMON_DIR",
    "GIT_OBJECT_DIRECTORY",
    "GIT_ALTERNATE_OBJECT_DIRECTORIES",
];
pub(crate) const PLANS: &str = "plans";
const CACHE: &str = "fixture-cache";

pub(crate) struct Repo {
    dir: Arc<TempDir>,
    root: PathBuf,
    _library: Option<TempDir>,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Outcome {
    status: ExitStatus,
    stdout: String,
    stderr: String,
}

impl Outcome {
    fn new(output: &process::Output) -> Self {
        Self {
            status: output.status,
            stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        }
    }

    pub(crate) fn stdout(&self) -> &str {
        &self.stdout
    }

    pub(crate) fn code(&self) -> Option<i32> {
        self.status.code()
    }

    pub(crate) fn all(&self) -> String {
        format!("{}\n{}", self.stdout, self.stderr)
    }

    /// The first line of standard error, and the outcome without it.
    pub(crate) fn split_first_stderr_line(&self) -> (&str, Self) {
        let (first, rest) = self.stderr.split_once('\n').unwrap_or((&self.stderr, ""));

        (
            first,
            Self {
                status: self.status,
                stdout: self.stdout.clone(),
                stderr: rest.to_owned(),
            },
        )
    }

    pub(crate) fn assert_success(&self) -> &Self {
        assert!(self.status.success(), "the command failed:\n{}", self.all());

        self
    }

    pub(crate) fn assert_failure(&self) -> &Self {
        assert!(
            !self.status.success(),
            "the command passed:\n{}",
            self.all()
        );

        self
    }

    pub(crate) fn assert_contains(&self, text: &str) -> &Self {
        assert!(
            self.all().contains(text),
            "output lacks {text:?}:\n{}",
            self.all()
        );

        self
    }

    pub(crate) fn assert_lacks(&self, text: &str) -> &Self {
        assert!(
            !self.all().contains(text),
            "output contains {text:?}:\n{}",
            self.all()
        );

        self
    }

    pub(crate) fn assert_used_the_base(&self) -> &Self {
        self.assert_lacks("the workspace base is unavailable")
    }

    pub(crate) fn assert_guarded(&self) -> &Self {
        self.assert_contains("crane-cargo guard: checked")
    }

    pub(crate) fn assert_unguarded(&self) -> &Self {
        self.assert_lacks("crane-cargo guard: checked")
    }

    pub(crate) fn assert_automatic_base(&self, revision: &str) -> &Self {
        self.assert_contains(&format!("the workspace base at {}", short(revision)))
    }

    /// Whether nix built a derivation whose name contains `name`. Only the output
    /// of a call with `-v` says so.
    pub(crate) fn built(&self, name: &str) -> bool {
        self.all()
            .lines()
            .any(|line| line.contains("building '") && line.contains(name))
    }

    /// The number of notes about the workspace base.
    pub(crate) fn base_notes(&self) -> usize {
        self.all()
            .lines()
            .filter(|line| line.starts_with("note:") && line.contains("workspace base"))
            .count()
    }
}

pub(crate) fn copy_tree(from: &Path, to: &Path) {
    fs::create_dir_all(to).expect("create directory");
    for entry in fs::read_dir(from).expect("read directory") {
        let entry = entry.expect("directory entry");
        let target = to.join(entry.file_name());
        let kind = entry.file_type().expect("file type");
        if kind.is_symlink() {
            let link = fs::read_link(entry.path()).expect("read link");
            unix_fs::symlink(link, target).expect("create link");
        } else if kind.is_dir() {
            copy_tree(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), target).expect("copy file");
        }
    }
}

fn copy_tracked_files(from: &Path, to: &Path) {
    for name in tool(from, "git", &["ls-files"]).lines() {
        let source = from.join(name);
        if !source.is_file() {
            continue;
        }

        let target = to.join(name);
        fs::create_dir_all(target.parent().expect("file has a parent")).expect("create directory");
        fs::copy(source, target).expect("copy file");
    }
}

/// The path of `name` in `crane-cargo/` under the git directory, where the links
/// are.
pub(crate) fn git_dir_file(repo: &Repo, name: &str) -> PathBuf {
    repo.git_dir().join("crane-cargo").join(name)
}

/// Plants a link to a store path that no longer exists at `name` under the
/// repository's git directory, in `crane-cargo/`, and returns its path.
pub(crate) fn plant_stale_link(repo: &Repo, name: &str) -> PathBuf {
    let link = git_dir_file(repo, name);

    fs::create_dir_all(link.parent().expect("a parent")).expect("create directory");
    unix_fs::symlink("/nix/store/stale", &link).expect("create link");

    link
}

/// The record directory of the repository in the cache directory `cache`.
pub(crate) fn record_dir_in(cache: &Path, repo: &Repo) -> PathBuf {
    let git_dir = repo.git_dir();
    let below = git_dir
        .strip_prefix("/")
        .expect("an absolute git directory");

    cache.join("crane-cargo/records").join(below)
}

/// The record file of the recorded base `name`, in the fixture's cache.
pub(crate) fn record_file(repo: &Repo, name: &str) -> PathBuf {
    record_dir_in(&repo.cache(), repo).join(format!("{name}.json"))
}

/// The record file `name` of the repository, read as JSON.
pub(crate) fn record_json(repo: &Repo, name: &str) -> Value {
    let file = record_file(repo, name);
    let text = fs::read_to_string(&file)
        .unwrap_or_else(|error| panic!("cannot read {}: {error}", file.display()));

    serde_json::from_str(&text).expect("the record is JSON")
}

/// The file that holds the recorded plans of the repository.
pub(crate) fn plans_file(repo: &Repo) -> PathBuf {
    record_file(repo, PLANS)
}

/// The recorded plans of the repository, read as JSON.
pub(crate) fn plans_json(repo: &Repo) -> Value {
    record_json(repo, PLANS)
}

pub(crate) fn short(revision: &str) -> &str {
    &revision[..7]
}

pub(crate) fn tool(directory: &Path, program: &str, args: &[&str]) -> String {
    let output = without_repository(&mut Command::new(program))
        .args(args)
        .current_dir(directory)
        .envs(NO_GIT_CONFIG)
        .output()
        .unwrap_or_else(|error| panic!("cannot start {program}: {error}"));
    assert!(
        output.status.success(),
        "{program} {args:?} failed:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );

    String::from_utf8_lossy(&output.stdout).into_owned()
}

/// The string that the Nix function `function` gives for `installable`.
pub(crate) fn derivation_path(repo: &Repo, installable: &str, function: &str) -> String {
    tool(
        repo.root(),
        "nix",
        &["eval", "--raw", installable, "--apply", function],
    )
}

/// The derivation path of the flake check `name`.
pub(crate) fn check(repo: &Repo, name: &str) -> String {
    let installable = format!(".#checks.{}.{name}", repo.system());

    derivation_path(repo, &installable, "check: check.drvPath")
}

pub(crate) fn git(directory: &Path, args: &[&str]) -> String {
    let identity = [
        "-c",
        "user.name=test",
        "-c",
        "user.email=test@example.invalid",
        "-c",
        "commit.gpgsign=false",
    ];
    let all: Vec<&str> = identity.iter().chain(args).copied().collect();

    tool(directory, "git", &all)
}

pub(crate) fn call_in(directory: &Path, args: &[&str]) -> Outcome {
    run_in(directory, &mut Command::new(BINARY), args)
}

/// Runs `command` with `args` in `directory`, without the user's git
/// configuration and, unless `command` sets `XDG_CACHE_HOME` itself, with the
/// cache directory of the fixture around `directory`.
pub(crate) fn run_in(directory: &Path, command: &mut Command, args: &[&str]) -> Outcome {
    if command.get_envs().all(|(set, _)| set != "XDG_CACHE_HOME") {
        command.env("XDG_CACHE_HOME", cache_around(directory));
    }

    command.env("NIX_CACHE_HOME", nix_cache());

    let output = without_repository(command)
        .args(args)
        .current_dir(directory)
        .envs(NO_GIT_CONFIG)
        .output()
        .unwrap_or_else(|error| panic!("cannot start {command:?}: {error}"));

    Outcome::new(&output)
}

fn cache_around(directory: &Path) -> PathBuf {
    directory
        .ancestors()
        .map(|ancestor| ancestor.join(CACHE))
        .find(|cache| cache.is_dir())
        .unwrap_or_else(|| Path::new(env!("CARGO_TARGET_TMPDIR")).join(CACHE))
}

// Where nix caches without the changed `XDG_CACHE_HOME`, so that it fetches
// and evaluates no more than it would.
fn nix_cache() -> PathBuf {
    let absolute = |name: &str| {
        env::var_os(name)
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
    };

    absolute("NIX_CACHE_HOME")
        .or_else(|| absolute("XDG_CACHE_HOME").map(|cache| cache.join("nix")))
        .or_else(|| absolute("HOME").map(|home| home.join(".cache/nix")))
        .expect("a cache directory for nix")
}

/// Removes the inherited variables that select a git repository, except those
/// `command` sets itself.
fn without_repository(command: &mut Command) -> &mut Command {
    for name in REPOSITORY_VARIABLES {
        if command.get_envs().all(|(set, _)| set != name) {
            command.env_remove(name);
        }
    }

    command
}

/// The real cargo the dev shell names in `CRANE_CARGO_REAL_CARGO`.
pub(crate) fn real_cargo() -> OsString {
    env::var_os(REAL_CARGO)
        .expect("CRANE_CARGO_REAL_CARGO names the real cargo, as in the dev shell")
}

/// The directories of the inherited `PATH`, without those that hold one of
/// `programs`.
pub(crate) fn path_without(programs: &[&str]) -> Vec<PathBuf> {
    let inherited = env::var_os("PATH").unwrap_or_default();

    env::split_paths(&inherited)
        .filter(|dir| !programs.iter().any(|program| dir.join(program).exists()))
        .collect()
}

/// Calls crane-cargo in `directory` under the name `cargo`: through a symlink
/// named `cargo` in a temporary directory that comes first on `PATH`, with
/// every other directory that holds a `cargo` left off `PATH`. `real_cargo`
/// becomes `CRANE_CARGO_REAL_CARGO`; without it the variable is unset.
pub(crate) fn call_as_cargo_in(
    directory: &Path,
    args: &[&str],
    real_cargo: Option<&OsStr>,
) -> Outcome {
    call_as_cargo_without_in(directory, args, real_cargo, &[])
}

/// Calls crane-cargo as [`call_as_cargo_in`] does, and also leaves every
/// directory that holds one of `programs` off `PATH`.
pub(crate) fn call_as_cargo_without_in(
    directory: &Path,
    args: &[&str],
    real_cargo: Option<&OsStr>,
    programs: &[&str],
) -> Outcome {
    let names = tempfile::tempdir().expect("temporary directory");
    let cargo = names.path().join("cargo");
    unix_fs::symlink(BINARY, &cargo).expect("create link");

    let left_off: Vec<&str> = iter::once("cargo")
        .chain(programs.iter().copied())
        .collect();
    let path =
        env::join_paths(iter::once(names.path().to_path_buf()).chain(path_without(&left_off)))
            .expect("PATH entries join");
    let mut command = Command::new(&cargo);
    command.env("PATH", path);

    match real_cargo {
        Some(real_cargo) => command.env(REAL_CARGO, real_cargo),
        None => command.env_remove(REAL_CARGO),
    };

    run_in(directory, &mut command, args)
}

impl Repo {
    /// The fixture whose flake offers the Cargo workspaces `tools` and
    /// `services/api` under `workspaces` and holds a third one, `unlisted`.
    pub(crate) fn with_workspaces() -> Self {
        let repo = Self::copied_from("tests/workspaces");
        repo.lock();

        repo
    }

    pub(crate) fn unlocked() -> Self {
        Self::copied_from("tests/fixture")
    }

    fn copied_from(fixture: &str) -> Self {
        let dir = tempfile::tempdir().expect("temporary directory");
        let root = dir.path().join("repository");

        fs::create_dir(dir.path().join(CACHE)).expect("create directory");
        copy_tree(&Path::new(LIBRARY).join(fixture), &root);

        let library = tempfile::tempdir().expect("temporary directory");
        copy_tracked_files(Path::new(LIBRARY), library.path());

        let url = format!("path:{}", library.path().display());
        let repo = Self {
            dir: Arc::new(dir),
            root,
            _library: Some(library),
        };
        repo.replace_in_flake("path:../..", &url);

        git(repo.root(), &["init", "--quiet"]);
        git(repo.root(), &["add", "--all"]);
        git(repo.root(), &["commit", "--quiet", "--message", "fixture"]);

        repo
    }

    pub(crate) fn new() -> Self {
        let repo = Self::unlocked();
        repo.lock();

        repo
    }

    /// A locked fixture whose `flake.lock` is untracked and ignored.
    pub(crate) fn with_ignored_lock() -> Self {
        let repo = Self::new();

        git(repo.root(), &["rm", "--cached", "--quiet", "flake.lock"]);
        fs::write(repo.root().join(".gitignore"), "flake.lock\n").expect("write .gitignore");
        git(repo.root(), &["add", ".gitignore"]);
        git(
            repo.root(),
            &["commit", "--quiet", "--message", "ignore the lock file"],
        );

        repo
    }

    /// A locked fixture whose flake has a `git+file:` input in a repository
    /// with an uncommitted edit, which Nix does not lock. The input
    /// repository lasts as long as the returned directory.
    pub(crate) fn with_dirty_input() -> (Self, TempDir) {
        let input = tempfile::tempdir().expect("temporary directory");
        let data = input.path().join("data");

        fs::write(&data, "committed\n").expect("write file");
        git(input.path(), &["init", "--quiet"]);
        git(input.path(), &["add", "data"]);
        git(input.path(), &["commit", "--quiet", "--message", "input"]);
        fs::write(&data, "edited\n").expect("write file");

        let repo = Self::new();
        repo.replace_in_flake(
            "  inputs = {\n",
            &format!(
                concat!(
                    "  inputs = {{\n",
                    "    dirty = {{\n",
                    "      url = \"git+file://{}\";\n",
                    "      flake = false;\n",
                    "    }};\n",
                ),
                input.path().display()
            ),
        );
        repo.commit_all("dirty input");

        (repo, input)
    }

    /// Replaces `from`, which the fixture's `flake.nix` has to contain, with
    /// `to`.
    pub(crate) fn replace_in_flake(&self, from: &str, to: &str) {
        let flake = self.root().join("flake.nix");
        let text = fs::read_to_string(&flake).expect("read flake");
        let replaced = text.replace(from, to);

        assert_ne!(replaced, text, "the fixture flake has no {from:?}");
        fs::write(flake, replaced).expect("write flake");
    }

    pub(crate) fn lock(&self) {
        tool(self.root(), "nix", &["flake", "lock"]);
        git(self.root(), &["add", "flake.lock"]);
        git(
            self.root(),
            &["commit", "--quiet", "--message", "lock file"],
        );
    }

    /// A new worktree of the repository on the new branch `branch` at `HEAD`,
    /// which shares the cache directory.
    pub(crate) fn worktree(&self, branch: &str) -> Self {
        let root = self.dir.path().join("worktrees").join(branch);
        let path = root.to_str().expect("the path is UTF-8");

        git(
            self.root(),
            &["worktree", "add", "--quiet", "-b", branch, path],
        );

        Self {
            dir: Arc::clone(&self.dir),
            root,
            _library: None,
        }
    }

    pub(crate) fn root(&self) -> &Path {
        &self.root
    }

    /// The `XDG_CACHE_HOME` of the calls in this repository.
    pub(crate) fn cache(&self) -> PathBuf {
        self.dir.path().join(CACHE)
    }

    /// The git directory of this worktree.
    pub(crate) fn git_dir(&self) -> PathBuf {
        PathBuf::from(git(self.root(), &["rev-parse", "--absolute-git-dir"]).trim_end())
    }

    pub(crate) fn workspace(&self) -> PathBuf {
        self.root().join("rust/workspace")
    }

    pub(crate) fn path(&self, relative: &str) -> PathBuf {
        self.workspace().join(relative)
    }

    pub(crate) fn call(&self, args: &[&str]) -> Outcome {
        call_in(&self.workspace(), args)
    }

    /// Calls crane-cargo in the workspace with `-v` after the subcommand.
    pub(crate) fn call_verbose(&self, args: &[&str]) -> Outcome {
        let (subcommand, rest) = args.split_first().expect("a subcommand");

        self.call(&[&[*subcommand, "-v"], rest].concat())
    }

    /// Calls crane-cargo in the workspace with `GIT_INDEX_FILE` set to `index`.
    pub(crate) fn call_with_index(&self, index: &Path, args: &[&str]) -> Outcome {
        run_in(
            &self.workspace(),
            Command::new(BINARY).env("GIT_INDEX_FILE", index),
            args,
        )
    }

    pub(crate) fn append(&self, relative: &str, text: &str) {
        let path = self.path(relative);
        let mut content = fs::read_to_string(&path).expect("read file");
        content.push_str(text);
        fs::write(path, content).expect("write file");
    }

    pub(crate) fn add_leaf_test(&self, name: &str, expected: u32) {
        self.append(
            "crates/leaf/src/lib.rs",
            &format!(
                "\n#[cfg(test)]\nmod edit {{\n    #[test]\n    fn {name}() {{\n        \
                 assert_eq!(super::increment(9), {expected});\n    }}\n}}\n"
            ),
        );
    }

    pub(crate) fn lcov_sources(&self) -> Vec<String> {
        let lcov =
            fs::read_to_string(self.path("target/llvm-cov/lcov.info")).expect("read lcov.info");

        lcov.lines()
            .filter_map(|line| line.strip_prefix("SF:"))
            .map(str::to_owned)
            .collect()
    }

    pub(crate) fn add_comment(&self, stamp: u128) {
        self.add_comment_to("crates/leaf/src/lib.rs", stamp);
    }

    /// Appends a comment to `relative`, a source file of any member.
    pub(crate) fn add_comment_to(&self, relative: &str, stamp: u128) {
        self.append(relative, &format!("\n// edit {stamp}\n"));
    }

    pub(crate) fn add_clippy_warning(&self) {
        self.append(
            "crates/leaf/src/lib.rs",
            "\npub fn doubled(value: u32) -> u32 {\n    return value * 2;\n}\n",
        );
    }

    pub(crate) fn head(&self) -> String {
        git(self.root(), &["rev-parse", "HEAD"]).trim().to_owned()
    }

    pub(crate) fn commit_all(&self, message: &str) {
        git(
            self.root(),
            &["commit", "--quiet", "--all", "--message", message],
        );
    }

    /// The Nix system the fixture flake's outputs are evaluated for.
    pub(crate) fn system(&self) -> String {
        tool(self.root(), "nix", &["config", "show", "system"])
            .trim()
            .to_owned()
    }
}

/// Commits an edit no other test makes and returns the new `HEAD`.
pub(crate) fn commit_an_edit(repo: &Repo) -> String {
    repo.add_comment(unique_stamp());
    repo.commit_all("edit");

    repo.head()
}

/// What the note on a workspace base from the store says.
pub(crate) fn using(revision: &str) -> String {
    format!("using the workspace base at {}", short(revision))
}

pub(crate) fn unique_stamp() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("the clock is after the epoch")
        .as_nanos()
}
