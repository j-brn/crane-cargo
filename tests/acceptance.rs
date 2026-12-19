//! End-to-end tests of the `crane-cargo` binary on the fixture workspace.
//!
//! Every test is ignored by default. Run them with `cargo nextest run
//! --run-ignored all` inside the dev shell. They need a running Nix daemon with
//! flakes enabled, and `nix flake lock` needs network access or a warm store for
//! the fixture's inputs. The fixture refers to this repository through a copy
//! that holds git-tracked files only, so a new file must be `git add`ed before
//! the tests see it.

use std::fs;
use std::os::unix::fs as unix_fs;
use std::path::{Path, PathBuf};
use std::process::{self, Command};
use std::thread;
use std::time::{SystemTime, UNIX_EPOCH};

use tempfile::TempDir;

const LIBRARY: &str = env!("CARGO_MANIFEST_DIR");
const BINARY: &str = env!("CARGO_BIN_EXE_crane-cargo");
const NO_GIT_CONFIG: [(&str, &str); 2] = [
    ("GIT_CONFIG_GLOBAL", "/dev/null"),
    ("GIT_CONFIG_SYSTEM", "/dev/null"),
];

struct Repo {
    dir: TempDir,
    _library: TempDir,
}

struct Outcome {
    success: bool,
    stdout: String,
    stderr: String,
}

impl Outcome {
    fn new(output: &process::Output) -> Self {
        Self {
            success: output.status.success(),
            stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        }
    }

    fn all(&self) -> String {
        format!("{}\n{}", self.stdout, self.stderr)
    }

    fn assert_success(&self) -> &Self {
        assert!(self.success, "the command failed:\n{}", self.all());

        self
    }

    fn assert_failure(&self) -> &Self {
        assert!(!self.success, "the command passed:\n{}", self.all());

        self
    }

    fn assert_contains(&self, text: &str) -> &Self {
        assert!(
            self.all().contains(text),
            "output lacks {text:?}:\n{}",
            self.all()
        );

        self
    }

    fn assert_lacks(&self, text: &str) -> &Self {
        assert!(
            !self.all().contains(text),
            "output contains {text:?}:\n{}",
            self.all()
        );

        self
    }

    fn assert_used_the_base(&self) -> &Self {
        self.assert_lacks("the workspace base is unavailable")
    }

    fn assert_guarded(&self) -> &Self {
        self.assert_contains("crane-cargo guard: checked")
    }
}

fn copy_tree(from: &Path, to: &Path) {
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

fn tool(directory: &Path, program: &str, args: &[&str]) -> String {
    let output = Command::new(program)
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

fn git(directory: &Path, args: &[&str]) -> String {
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

fn call_in(directory: &Path, args: &[&str]) -> Outcome {
    let output = Command::new(BINARY)
        .args(args)
        .current_dir(directory)
        .envs(NO_GIT_CONFIG)
        .output()
        .expect("start crane-cargo");

    Outcome::new(&output)
}

impl Repo {
    fn unlocked() -> Self {
        let dir = tempfile::tempdir().expect("temporary directory");
        copy_tree(&Path::new(LIBRARY).join("tests/fixture"), dir.path());

        let flake = dir.path().join("flake.nix");
        let text = fs::read_to_string(&flake).expect("read flake");
        let library = tempfile::tempdir().expect("temporary directory");
        copy_tracked_files(Path::new(LIBRARY), library.path());

        let url = format!("path:{}", library.path().display());
        let replaced = text.replace("path:../..", &url);
        assert_ne!(
            replaced, text,
            "the fixture flake no longer refers to the library as path:../.."
        );
        fs::write(&flake, replaced).expect("write flake");

        git(dir.path(), &["init", "--quiet"]);
        git(dir.path(), &["add", "--all"]);
        git(dir.path(), &["commit", "--quiet", "--message", "fixture"]);

        Self {
            dir,
            _library: library,
        }
    }

    fn new() -> Self {
        let repo = Self::unlocked();
        repo.lock();

        repo
    }

    fn lock(&self) {
        tool(self.dir.path(), "nix", &["flake", "lock"]);
        git(self.dir.path(), &["add", "flake.lock"]);
        git(
            self.dir.path(),
            &["commit", "--quiet", "--message", "lock file"],
        );
    }

    fn root(&self) -> &Path {
        self.dir.path()
    }

    fn workspace(&self) -> PathBuf {
        self.root().join("rust/workspace")
    }

    fn path(&self, relative: &str) -> PathBuf {
        self.workspace().join(relative)
    }

    fn call(&self, args: &[&str]) -> Outcome {
        call_in(&self.workspace(), args)
    }

    fn append(&self, relative: &str, text: &str) {
        let path = self.path(relative);
        let mut content = fs::read_to_string(&path).expect("read file");
        content.push_str(text);
        fs::write(path, content).expect("write file");
    }

    fn add_leaf_test(&self, name: &str, expected: u32) {
        self.append(
            "crates/leaf/src/lib.rs",
            &format!(
                "\n#[cfg(test)]\nmod edit {{\n    #[test]\n    fn {name}() {{\n        \
                 assert_eq!(super::increment(9), {expected});\n    }}\n}}\n"
            ),
        );
    }

    fn lcov_sources(&self) -> Vec<String> {
        let lcov =
            fs::read_to_string(self.path("target/llvm-cov/lcov.info")).expect("read lcov.info");

        lcov.lines()
            .filter_map(|line| line.strip_prefix("SF:"))
            .map(str::to_owned)
            .collect()
    }

    fn add_comment(&self, stamp: u128) {
        self.append("crates/leaf/src/lib.rs", &format!("\n// edit {stamp}\n"));
    }
}

fn unique_stamp() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("the clock is after the epoch")
        .as_nanos()
}

#[test]
#[ignore = "needs a Nix daemon"]
fn test_passes_and_is_cached() {
    let repo = Repo::new();

    repo.call(&["test"]).assert_success();
    repo.call(&["test"])
        .assert_success()
        .assert_contains("cached pass");
}

#[test]
#[ignore = "needs a Nix daemon"]
fn test_selects_a_member() {
    let repo = Repo::new();

    repo.call(&["test", "--rerun", "-p", "leaf"])
        .assert_success()
        .assert_contains("increments")
        .assert_lacks("greeting_comes_from_outside_the_workspace");
}

#[test]
#[ignore = "needs a Nix daemon"]
fn concurrent_calls_for_one_run_build_it_once() {
    let stamp = unique_stamp();
    let repos = [Repo::new(), Repo::new()];

    for repo in &repos {
        repo.add_comment(stamp);
    }

    let outcomes: Vec<Outcome> = thread::scope(|scope| {
        let calls: Vec<_> = repos
            .iter()
            .map(|repo| scope.spawn(|| repo.call(&["test", "-p", "leaf"])))
            .collect();

        calls
            .into_iter()
            .map(|call| call.join().expect("the call finishes"))
            .collect()
    });
    let mut tested_and_cached: Vec<(bool, bool)> = outcomes
        .iter()
        .map(|outcome| {
            let text = outcome.assert_success().all();

            (text.contains("increments"), text.contains("cached pass"))
        })
        .collect();

    tested_and_cached.sort_unstable();

    assert_eq!(
        tested_and_cached,
        [(false, true), (true, false)],
        "{}\n---\n{}",
        outcomes[0].all(),
        outcomes[1].all()
    );
}

#[test]
#[ignore = "needs a Nix daemon"]
fn test_runs_from_inside_a_member_directory() {
    let repo = Repo::new();

    call_in(&repo.path("crates/leaf"), &["test", "--rerun"])
        .assert_success()
        .assert_contains("increments")
        .assert_lacks("greeting_comes_from_outside_the_workspace");
}

#[test]
#[ignore = "needs a Nix daemon"]
fn clippy_passes() {
    let repo = Repo::new();

    repo.call(&["clippy"]).assert_success();
}

#[test]
#[ignore = "needs a Nix daemon"]
fn clippy_fails_on_a_warning() {
    let repo = Repo::new();
    repo.append(
        "crates/leaf/src/lib.rs",
        "\npub fn doubled(value: u32) -> u32 {\n    return value * 2;\n}\n",
    );

    repo.call(&["clippy"])
        .assert_failure()
        .assert_contains("unneeded `return` statement");
}

#[test]
#[ignore = "needs a Nix daemon"]
fn build_leaves_the_binary_in_the_debug_directory() {
    let repo = Repo::new();

    repo.call(&["build"]).assert_success();

    assert!(repo.path("target/debug/app").is_file());
    assert!(!repo.path("target/release/app").exists());
}

#[test]
#[ignore = "needs a Nix daemon"]
fn build_release_leaves_the_binary_in_the_release_directory() {
    let repo = Repo::new();

    repo.call(&["build", "--release"]).assert_success();

    assert!(repo.path("target/release/app").is_file());
}

#[test]
#[ignore = "needs a Nix daemon"]
fn untracked_source_file_is_refused_until_added() {
    let repo = Repo::new();
    fs::write(repo.path("crates/leaf/src/unlisted.rs"), "// new\n").expect("write file");

    repo.call(&["test", "-p", "leaf"])
        .assert_failure()
        .assert_contains("untracked files")
        .assert_contains("crates/leaf/src/unlisted.rs");

    repo.call(&["test", "--add-untracked", "-p", "leaf"])
        .assert_success();

    let status = git(repo.root(), &["status", "--porcelain"]);
    assert!(
        status.contains("rust/workspace/crates/leaf/src/unlisted.rs"),
        "the file is not marked as added:\n{status}"
    );
    assert!(
        !status.contains("??"),
        "a file is still untracked:\n{status}"
    );
}

#[test]
#[ignore = "needs a Nix daemon"]
fn changed_test_runs_the_new_test_on_the_workspace_base() {
    let repo = Repo::new();
    repo.add_leaf_test("added_by_the_edit", 10);

    repo.call(&["test", "--base", "HEAD", "--changed", "--rerun"])
        .assert_success()
        .assert_used_the_base()
        .assert_contains("added_by_the_edit")
        .assert_guarded();
}

#[test]
#[ignore = "needs a Nix daemon"]
fn changed_test_fails_when_the_new_test_fails() {
    let repo = Repo::new();
    repo.add_leaf_test("fails_on_purpose", 11);

    repo.call(&["test", "--base", "HEAD", "--changed"])
        .assert_failure()
        .assert_used_the_base()
        .assert_contains("fails_on_purpose");
}

#[test]
#[ignore = "needs a Nix daemon"]
fn clippy_runs_on_the_workspace_base_after_an_edit() {
    let repo = Repo::new();
    repo.add_leaf_test("added_for_clippy", 10);

    repo.call(&["clippy", "--base", "HEAD", "--rerun"])
        .assert_success()
        .assert_used_the_base()
        .assert_guarded();
}

#[test]
#[ignore = "needs a Nix daemon"]
fn build_runs_on_the_workspace_base_after_an_edit() {
    let repo = Repo::new();
    repo.add_leaf_test("added_for_build", 10);
    repo.add_comment(unique_stamp());

    repo.call(&["build", "--base", "HEAD"])
        .assert_success()
        .assert_used_the_base()
        .assert_guarded();

    assert!(repo.path("target/debug/app").is_file());
}

#[test]
#[ignore = "needs a Nix daemon"]
fn unavailable_base_falls_back_to_the_dependency_base() {
    let repo = Repo::unlocked();
    repo.lock();

    repo.call(&["test", "--base", "HEAD~1", "-p", "leaf"])
        .assert_success()
        .assert_contains("the workspace base is unavailable")
        .assert_contains("using the dependency base");
}

#[test]
#[ignore = "needs a Nix daemon"]
fn changed_on_a_clean_tree_is_an_error() {
    let repo = Repo::unlocked();

    repo.call(&["test", "--changed"])
        .assert_failure()
        .assert_contains("no files changed since HEAD");
}

#[test]
#[ignore = "needs a Nix daemon"]
fn changed_cannot_be_combined_with_a_filterset() {
    let repo = Repo::unlocked();

    repo.call(&["test", "--changed", "-E", "all()"])
        .assert_failure()
        .assert_contains("--changed cannot be combined with -E or --filterset");
}

#[test]
#[ignore = "needs a Nix daemon"]
fn an_own_flag_after_a_cargo_argument_is_an_error() {
    let repo = Repo::unlocked();

    repo.call(&["test", "-p", "leaf", "--rerun"])
        .assert_failure()
        .assert_contains("--rerun must come before the first cargo argument");
}

#[test]
#[ignore = "needs a Nix daemon"]
fn doc_writes_the_documentation_into_the_target_directory() {
    let repo = Repo::new();

    repo.call(&["doc"])
        .assert_success()
        .assert_contains("installed ");

    assert!(repo.path("target/doc/leaf/index.html").is_file());
}

#[test]
#[ignore = "needs a Nix daemon"]
fn llvm_cov_writes_the_reports_and_prints_the_summary() {
    let repo = Repo::new();

    repo.call(&["llvm-cov"])
        .assert_success()
        .assert_contains("installed ")
        .assert_contains("TOTAL");

    assert!(repo.path("target/llvm-cov/lcov.info").is_file());
    assert!(repo.path("target/llvm-cov/html/index.html").is_file());
    assert!(repo.path("target/llvm-cov/summary.txt").is_file());

    let sources = repo.lcov_sources();

    assert!(
        sources
            .iter()
            .any(|source| source == "crates/leaf/src/lib.rs"),
        "lcov.info names no source file relative to the workspace root: {sources:?}"
    );

    repo.call(&["llvm-cov", "--add-untracked"])
        .assert_success()
        .assert_lacks("Compiling")
        .assert_contains("TOTAL");
}

#[test]
#[ignore = "needs a Nix daemon"]
fn llvm_cov_routes_the_exclude_and_report_flags() {
    let repo = Repo::new();

    repo.call(&[
        "llvm-cov",
        "--workspace",
        "--exclude",
        "app",
        "--ignore-filename-regex",
        "matches-no-file",
        "--fail-under-lines",
        "0",
        "--show-missing-lines",
    ])
    .assert_success()
    .assert_contains("TOTAL");

    assert!(repo.path("target/llvm-cov/html/index.html").is_file());

    let sources = repo.lcov_sources();

    assert!(
        sources
            .iter()
            .any(|source| source.starts_with("crates/leaf/")),
        "{sources:?}"
    );
    assert!(
        !sources
            .iter()
            .any(|source| source.starts_with("crates/app/")),
        "{sources:?}"
    );
}

#[test]
#[ignore = "needs a Nix daemon"]
fn llvm_cov_reports_only_the_selected_package() {
    let repo = Repo::new();

    repo.call(&["llvm-cov", "-p", "leaf"]).assert_success();

    let sources = repo.lcov_sources();

    assert!(!sources.is_empty());
    assert!(
        sources
            .iter()
            .all(|source| source.starts_with("crates/leaf/")),
        "{sources:?}"
    );
}

#[test]
#[ignore = "needs a Nix daemon"]
fn llvm_cov_fails_on_a_missed_threshold_and_installs_nothing() {
    let repo = Repo::new();

    repo.call(&["llvm-cov", "--fail-under-lines", "100"])
        .assert_failure()
        .assert_contains("TOTAL");

    assert!(!repo.path("target/llvm-cov").exists());
}

#[test]
#[ignore = "needs a Nix daemon"]
fn tarpaulin_writes_the_reports_into_the_target_directory() {
    if !cfg!(all(target_arch = "x86_64", target_os = "linux")) {
        return;
    }

    let repo = Repo::new();

    repo.call(&["tarpaulin"])
        .assert_success()
        .assert_contains("installed ");

    assert!(repo.path("target/tarpaulin/cobertura.xml").is_file());
}
