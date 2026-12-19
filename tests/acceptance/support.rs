//! The fixture repository the acceptance tests call `crane-cargo` in, and the
//! assertions on a call's outcome.

use std::fs;
use std::os::unix::fs as unix_fs;
use std::path::{Path, PathBuf};
use std::process::{self, Command};
use std::time::{SystemTime, UNIX_EPOCH};

use tempfile::TempDir;

const LIBRARY: &str = env!("CARGO_MANIFEST_DIR");
const BINARY: &str = env!("CARGO_BIN_EXE_crane-cargo");
const NO_GIT_CONFIG: [(&str, &str); 2] = [
    ("GIT_CONFIG_GLOBAL", "/dev/null"),
    ("GIT_CONFIG_SYSTEM", "/dev/null"),
];

pub(crate) struct Repo {
    dir: TempDir,
    _library: TempDir,
}

pub(crate) struct Outcome {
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

    pub(crate) fn all(&self) -> String {
        format!("{}\n{}", self.stdout, self.stderr)
    }

    pub(crate) fn assert_success(&self) -> &Self {
        assert!(self.success, "the command failed:\n{}", self.all());

        self
    }

    pub(crate) fn assert_failure(&self) -> &Self {
        assert!(!self.success, "the command passed:\n{}", self.all());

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

    pub(crate) fn assert_automatic_base(&self, revision: &str) -> &Self {
        self.assert_contains(&format!("the workspace base at {}", short(revision)))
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

pub(crate) fn short(revision: &str) -> &str {
    &revision[..7]
}

pub(crate) fn tool(directory: &Path, program: &str, args: &[&str]) -> String {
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
    let output = Command::new(BINARY)
        .args(args)
        .current_dir(directory)
        .envs(NO_GIT_CONFIG)
        .output()
        .expect("start crane-cargo");

    Outcome::new(&output)
}

impl Repo {
    pub(crate) fn unlocked() -> Self {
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

    pub(crate) fn new() -> Self {
        let repo = Self::unlocked();
        repo.lock();

        repo
    }

    pub(crate) fn lock(&self) {
        tool(self.dir.path(), "nix", &["flake", "lock"]);
        git(self.dir.path(), &["add", "flake.lock"]);
        git(
            self.dir.path(),
            &["commit", "--quiet", "--message", "lock file"],
        );
    }

    pub(crate) fn root(&self) -> &Path {
        self.dir.path()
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
        self.append("crates/leaf/src/lib.rs", &format!("\n// edit {stamp}\n"));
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
}

pub(crate) fn unique_stamp() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("the clock is after the epoch")
        .as_nanos()
}
