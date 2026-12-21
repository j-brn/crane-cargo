//! Test helpers that create a git repository in a temporary directory.

use std::fs;
use std::process::Command;

use super::Commit;
use super::tree::WorkingTree;

pub(super) fn git(tree: &WorkingTree, args: &[&str]) {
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

pub(super) fn initialised() -> (tempfile::TempDir, WorkingTree) {
    let dir = tempfile::tempdir().expect("temporary directory");
    let tree = WorkingTree {
        root: dir.path().to_owned(),
    };

    git(&tree, &["init", "--quiet"]);

    (dir, tree)
}

pub(super) fn commit(tree: &WorkingTree, message: &str) -> Commit {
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

/// A repository with one commit that tracks `a.rs`.
pub(super) fn tracked_file() -> (tempfile::TempDir, WorkingTree) {
    let (dir, tree) = initialised();

    fs::write(dir.path().join("a.rs"), "one").expect("write a file");
    commit(&tree, "first");

    (dir, tree)
}

/// The output of `git count-objects -v`.
pub(super) fn object_count(tree: &WorkingTree) -> Vec<u8> {
    let output = Command::new("git")
        .arg("-C")
        .arg(tree.root())
        .args(["count-objects", "-v"])
        .output()
        .expect("start git");

    assert!(output.status.success(), "git count-objects");

    output.stdout
}
