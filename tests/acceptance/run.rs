//! The `run` subcommand: the program's output, status, arguments and variables.

use std::fs;
use std::path::Path;
use std::process::Command;
use std::thread;

use crate::support::{
    BINARY, Outcome, REAL_CARGO, Repo, TEST_BUILD, call_as_cargo_in, call_in, git_dir_file,
    real_cargo, record_file, run_in,
};

const ARGUMENTS: &str = "arguments: [\"a\", \"b\"]";

fn variable(outcome: &Outcome, name: &str) -> String {
    let prefix = format!("{name}=");

    outcome
        .stdout()
        .lines()
        .find_map(|line| line.strip_prefix(&prefix))
        .unwrap_or_else(|| panic!("no {name} line in {}", outcome.stdout()))
        .to_owned()
}

fn workspace_version(repo: &Repo) -> String {
    let manifest = fs::read_to_string(repo.path("Cargo.toml")).expect("read the manifest");

    manifest
        .lines()
        .find_map(|line| line.strip_prefix("version = \""))
        .and_then(|rest| rest.strip_suffix('"'))
        .expect("the workspace manifest names a version")
        .to_owned()
}

fn built_something(outcome: &Outcome) -> bool {
    outcome.all().contains("building '")
}

#[test]
#[ignore = "needs a Nix daemon"]
fn run_starts_the_binary_with_its_arguments_and_variables() {
    let repo = Repo::new();

    repo.call(&["test"]).assert_success();

    for path in [
        record_file(&repo, TEST_BUILD),
        git_dir_file(&repo, TEST_BUILD),
    ] {
        if path.symlink_metadata().is_ok() {
            fs::remove_file(&path).expect("remove the recorded base");
        }
    }

    let outcome = repo.call(&["run", "-p", "app", "--", "a", "b"]);

    outcome.assert_success().assert_contains(ARGUMENTS);
    assert!(repo.path("target/debug/app").is_file());
    assert_eq!(variable(&outcome, "CARGO"), real_cargo().to_string_lossy());
    assert!(variable(&outcome, "CARGO_MANIFEST_DIR").ends_with("crates/app"));
    assert_eq!(variable(&outcome, "CARGO_PKG_NAME"), "app");
    assert_eq!(
        variable(&outcome, "CARGO_PKG_VERSION"),
        workspace_version(&repo)
    );
    assert_eq!(variable(&outcome, "CARGO_BIN_NAME"), "app");
    assert_eq!(outcome.stdout().lines().count(), 7, "{}", outcome.stdout());
    assert!(record_file(&repo, TEST_BUILD).is_file());
    assert!(git_dir_file(&repo, TEST_BUILD).exists());

    // The fixture does not ignore target/, so the copy from the first call is untracked.
    let again = repo.call(&["run", "-p", "app", "a", "b"]);

    again.assert_success().assert_contains(ARGUMENTS);
    assert!(!built_something(&again), "{}", again.all());
}

#[test]
#[ignore = "needs a Nix daemon"]
fn cargo_names_the_real_cargo_by_an_absolute_path() {
    let repo = Repo::new();

    let as_cargo = call_as_cargo_in(
        &repo.workspace(),
        &["run", "-p", "app", "x"],
        Some(&real_cargo()),
    );

    as_cargo
        .assert_success()
        .assert_contains("arguments: [\"x\"]");
    assert_eq!(variable(&as_cargo, "CARGO"), real_cargo().to_string_lossy());

    let without_variable = run_in(
        &repo.workspace(),
        Command::new(BINARY).env_remove(REAL_CARGO),
        &["run", "-p", "app"],
    );

    without_variable.assert_success();
    assert!(
        Path::new(&variable(&without_variable, "CARGO")).is_absolute(),
        "{}",
        without_variable.stdout()
    );
}

#[test]
#[ignore = "needs a Nix daemon"]
fn run_exits_with_the_status_of_the_program() {
    let repo = Repo::new();

    let outcome = repo.call(&["run", "-p", "app", "exit=3"]);

    assert_eq!(outcome.code(), Some(3));
    outcome.assert_contains("arguments: [\"exit=3\"]");
}

#[test]
#[ignore = "needs a Nix daemon"]
fn run_with_release_uses_the_release_directory() {
    let repo = Repo::new();

    repo.call(&["run", "--release", "-p", "app"])
        .assert_success()
        .assert_contains("arguments: []");

    assert!(repo.path("target/release/app").is_file());
}

#[test]
#[ignore = "needs a Nix daemon"]
fn the_alias_r_and_an_explicit_bin_run_the_binary() {
    let repo = Repo::new();

    repo.call(&["r", "-p", "app", "x"])
        .assert_success()
        .assert_contains("arguments: [\"x\"]");
    repo.call(&["run", "--bin", "app", "y"])
        .assert_success()
        .assert_contains("arguments: [\"y\"]");
}

#[test]
#[ignore = "needs a Nix daemon"]
fn run_in_a_member_directory_runs_its_binary_or_fails_without_one() {
    let repo = Repo::new();

    let leaf = call_in(&repo.path("crates/leaf"), &["run"]);

    leaf.assert_failure()
        .assert_contains("a bin target must be available for `cargo run`");
    assert!(!built_something(&leaf), "{}", leaf.all());

    call_in(&repo.path("crates/app"), &["run", "x"])
        .assert_success()
        .assert_contains("arguments: [\"x\"]");
}

#[test]
#[ignore = "needs a Nix daemon"]
fn concurrent_runs_in_one_repository_both_start_the_binary() {
    let repo = Repo::new();

    let outcomes: Vec<Outcome> = thread::scope(|scope| {
        let calls: Vec<_> = (0..2)
            .map(|_| scope.spawn(|| repo.call(&["run", "-p", "app", "--", "a", "b"])))
            .collect();

        calls
            .into_iter()
            .map(|call| call.join().expect("the call finishes"))
            .collect()
    });

    for outcome in &outcomes {
        outcome.assert_success().assert_contains(ARGUMENTS);
    }
}

#[test]
#[ignore = "needs a Nix daemon"]
fn a_rejected_flag_is_an_error_but_reaches_the_real_cargo_under_the_name_cargo() {
    let repo = Repo::new();

    repo.call(&["run", "--example", "x"])
        .assert_failure()
        .assert_contains("only binaries run outside the sandbox");

    call_as_cargo_in(
        &repo.workspace(),
        &["run", "--example", "x"],
        Some(&real_cargo()),
    )
    .assert_failure()
    .assert_contains("no example target named `x`");
}
