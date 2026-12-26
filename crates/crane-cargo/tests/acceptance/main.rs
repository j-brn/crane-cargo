//! End-to-end tests of the `crane-cargo` binary on the fixture workspaces.
//!
//! Every test is ignored by default. Run them with `cargo nextest run
//! --run-ignored all` inside the dev shell. They need a running Nix daemon with
//! flakes enabled, and `nix flake lock` needs network access or a warm store for
//! the fixture's inputs. The fixture refers to this repository through a copy
//! that holds git-tracked files only, so a new file must be `git add`ed before
//! the tests see it.

mod as_cargo;
mod automatic_base;
mod check;
mod output;
mod package_base;
mod recorded_plan;
mod run;
mod support;
mod workspaces;

use std::fs;
use std::process::Command;
use std::thread;

use support::{BINARY, Outcome, Repo, call_in, git, run_in, unique_stamp};

#[test]
#[ignore = "needs a Nix daemon"]
fn test_passes_and_is_cached() {
    let repo = Repo::new();

    repo.call(&["test"]).assert_success();
    repo.call_verbose(&["test"])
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
    let runtime = tempfile::tempdir().expect("temporary directory");

    for repo in &repos {
        repo.add_comment(stamp);
    }

    let outcomes: Vec<Outcome> = thread::scope(|scope| {
        let calls: Vec<_> = repos
            .iter()
            .map(|repo| {
                scope.spawn(|| {
                    run_in(
                        &repo.workspace(),
                        Command::new(BINARY).env("XDG_RUNTIME_DIR", runtime.path()),
                        &["test", "-v", "-p", "leaf"],
                    )
                })
            })
            .collect();

        calls
            .into_iter()
            .map(|call| call.join().expect("the call finishes"))
            .collect()
    });
    let mut built_and_cached: Vec<(bool, bool)> = outcomes
        .iter()
        .map(|outcome| {
            let text = outcome.assert_success().assert_contains("increments").all();

            (outcome.built("-nextest"), text.contains("cached pass"))
        })
        .collect();

    built_and_cached.sort_unstable();

    assert_eq!(
        built_and_cached,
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
    repo.add_clippy_warning();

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

    repo.call_verbose(&["test", "--base", "HEAD", "--changed", "--rerun"])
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

    repo.call_verbose(&["test", "--base", "HEAD", "--changed"])
        .assert_failure()
        .assert_used_the_base()
        .assert_contains("fails_on_purpose");
}

#[test]
#[ignore = "needs a Nix daemon"]
fn clippy_runs_on_the_workspace_base_after_an_edit() {
    let repo = Repo::new();
    repo.add_leaf_test("added_for_clippy", 10);

    repo.call_verbose(&["clippy", "--base", "HEAD", "--rerun"])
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

    repo.call_verbose(&["build", "--base", "HEAD"])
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
        .assert_contains("warning: the workspace base is unavailable")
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
fn changed_narrows_with_a_filterset() {
    let repo = Repo::new();
    repo.add_comment(unique_stamp());

    repo.call(&[
        "test",
        "--changed",
        "-E",
        "test(greeting_comes_from_outside_the_workspace)",
    ])
    .assert_success()
    .assert_contains("greeting_comes_from_outside_the_workspace")
    .assert_lacks("increments")
    .assert_lacks("words_come_from_the_macro");
}

#[test]
#[ignore = "needs a Nix daemon"]
fn a_package_with_features_passes_through_and_a_wrong_name_fails() {
    let repo = Repo::new();

    repo.call_verbose(&[
        "test",
        "--rerun",
        "-p",
        "leaf",
        "--features",
        "enabled-by-app",
    ])
    .assert_success()
    .assert_contains("-p leaf --features enabled-by-app")
    .assert_contains("increments")
    .assert_lacks("greeting_comes_from_outside_the_workspace");
    repo.call(&["test", "-p", "leaf", "no_such_test"])
        .assert_failure()
        .assert_contains("no tests to run");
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
