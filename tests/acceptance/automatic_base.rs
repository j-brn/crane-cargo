//! Calls without `--base`, which pick the workspace base themselves.

use std::fs;

use serde_json::Value;

use crate::support::{
    Repo, TEST_BUILD, call_in, git, git_dir_file, plant_stale_link, record_file, record_json,
    short, tool, unique_stamp,
};

const CLIPPY: &str = "clippy-dev-base";

fn derivation_path(repo: &Repo, installable: &str, function: &str) -> String {
    tool(
        repo.root(),
        "nix",
        &["eval", "--raw", installable, "--apply", function],
    )
}

fn check(repo: &Repo, name: &str) -> String {
    let installable = format!(".#checks.{}.{name}", repo.system());

    derivation_path(repo, &installable, "check: check.drvPath")
}

fn build_test_base(repo: &Repo, revision: &str) {
    let installable = format!(
        "git+file://{}?rev={revision}#lib.crane-cargo.{}.bases",
        repo.root().display(),
        repo.system()
    );
    let base = derivation_path(
        repo,
        &installable,
        "bases: (bases { subcommand = \"test\"; profile = \"dev\"; }).drvPath",
    );

    tool(
        repo.root(),
        "nix",
        &["build", "--no-link", &format!("{base}^*")],
    );
}

// Changes the lock file without a new package from a registry.
fn depend_on_leaf_in_generated(repo: &Repo) {
    repo.append(
        "crates/generated/Cargo.toml",
        "\n[dependencies]\nleaf = { path = \"../leaf\" }\n",
    );
    let lock = repo.path("Cargo.lock");
    let text = fs::read_to_string(&lock).expect("read the lock file");
    let entry = "name = \"generated\"\nversion = \"0.1.0\"\n";
    let edited = text.replace(entry, &format!("{entry}dependencies = [\n \"leaf\",\n]\n"));
    assert_ne!(edited, text, "the lock file has no entry for generated");
    fs::write(lock, edited).expect("write the lock file");
}

fn commit_an_edit(repo: &Repo) -> String {
    repo.add_comment(unique_stamp());
    repo.commit_all("edit");

    repo.head()
}

// A dirty call records the base at `HEAD`, and what it ran on is committed.
fn committed_after_a_dirty_call(repo: &Repo) -> (String, String) {
    let recorded = repo.head();
    repo.add_comment(unique_stamp());
    repo.call_verbose(&["test", "-p", "leaf"])
        .assert_success()
        .assert_automatic_base(&recorded);
    repo.commit_all("edit");

    (recorded, repo.head())
}

fn using(revision: &str) -> String {
    format!("using the workspace base at {}", short(revision))
}

#[test]
#[ignore = "needs a Nix daemon"]
fn a_clean_test_after_the_check_is_a_cached_pass_and_records_head() {
    let repo = Repo::new();
    let checks = format!(".#checks.{}", repo.system());
    tool(
        repo.root(),
        "nix",
        &[
            "build",
            "--no-link",
            &format!("{checks}.nextest"),
            &format!("{checks}.doctest"),
        ],
    );

    repo.call_verbose(&["test"])
        .assert_success()
        .assert_contains("cached pass")
        .assert_lacks("workspace base");

    assert_eq!(
        record_json(&repo, TEST_BUILD)["revision"],
        repo.head().as_str()
    );
    assert!(git_dir_file(&repo, TEST_BUILD).exists());
}

#[test]
#[ignore = "needs a Nix daemon"]
fn a_clean_build_after_a_clean_test_uses_the_base_at_head() {
    let repo = Repo::new();
    repo.add_comment(unique_stamp());
    repo.commit_all("edit");
    let head = repo.head();
    repo.call(&["test"]).assert_success();

    let outcome = repo.call_verbose(&["build"]);

    outcome
        .assert_success()
        .assert_contains(&using(&head))
        .assert_lacks("Compiling leaf");
    assert!(!outcome.built("-test-build"), "{}", outcome.all());
    assert!(repo.path("target/debug/app").is_file());
}

#[test]
#[ignore = "needs a Nix daemon"]
fn only_an_explicit_base_at_head_is_recorded_and_it_clears_the_failure() {
    let repo = Repo::new();
    repo.add_comment(unique_stamp());
    repo.commit_all("edit");
    let head = repo.head();
    let file = record_file(&repo, TEST_BUILD);
    let failed = format!("{{\"failed\":\"{head}\"}}");
    fs::create_dir_all(file.parent().expect("a parent")).expect("create directory");
    fs::write(&file, &failed).expect("write the record");
    repo.add_comment(unique_stamp());

    repo.call_verbose(&["test", "--base", "HEAD~1", "-p", "leaf"])
        .assert_success()
        .assert_used_the_base()
        .assert_guarded();

    assert_eq!(fs::read_to_string(&file).ok(), Some(failed));

    repo.call_verbose(&["test", "--base", "HEAD", "-p", "leaf"])
        .assert_success()
        .assert_used_the_base()
        .assert_guarded();

    let kept = record_json(&repo, TEST_BUILD);

    assert_eq!(kept["revision"], head.as_str());
    assert_eq!(kept["failed"], Value::Null);
}

#[test]
#[ignore = "needs a Nix daemon"]
fn an_edit_after_a_clean_call_uses_the_recorded_base() {
    let repo = Repo::new();
    repo.call(&["test"]).assert_success();
    let head = repo.head();
    repo.add_comment(unique_stamp());

    let outcome = repo.call_verbose(&["test"]);

    outcome
        .assert_success()
        .assert_contains(&using(&head))
        .assert_guarded();
    assert_eq!(outcome.base_notes(), 1, "{}", outcome.all());
    assert!(!outcome.built("-test-build"), "{}", outcome.all());
}

#[test]
#[ignore = "needs a Nix daemon"]
fn a_committed_edit_runs_the_checks_build_at_head() {
    let repo = Repo::new();
    let head = repo.head();
    repo.add_comment(unique_stamp());
    repo.call_verbose(&["test"])
        .assert_success()
        .assert_automatic_base(&head);
    repo.commit_all("edit");
    let run = check(&repo, "nextest");

    repo.call_verbose(&["test"])
        .assert_success()
        .assert_contains(&format!("building '{run}'"))
        .assert_lacks("workspace base");

    assert_eq!(
        record_json(&repo, TEST_BUILD)["revision"],
        repo.head().as_str()
    );
}

#[test]
#[ignore = "needs a Nix daemon"]
fn a_clean_call_with_a_rejected_or_unreadable_record_runs_the_plain_plan() {
    let repo = Repo::new();
    repo.call(&["test"]).assert_success();
    let file = record_file(&repo, TEST_BUILD);
    let mut rejected = record_json(&repo, TEST_BUILD);
    rejected["revision"] = git(repo.root(), &["rev-parse", "HEAD~1"]).trim().into();
    fs::write(&file, rejected.to_string()).expect("write the record");

    for record_text in [None, Some("not a record")] {
        if let Some(text) = record_text {
            fs::write(&file, text).expect("write the record");
        }
        repo.add_comment(unique_stamp());
        repo.commit_all("edit");

        let outcome = repo.call_verbose(&["test"]);

        outcome
            .assert_success()
            .assert_lacks("workspace base")
            .assert_lacks("crane-cargo guard: checked");
    }

    assert_eq!(
        record_json(&repo, TEST_BUILD)["revision"],
        repo.head().as_str()
    );

    fs::write(&file, rejected.to_string()).expect("write the record");
    commit_an_edit(&repo);

    repo.call_verbose(&["test", "-p", "leaf"])
        .assert_success()
        .assert_contains("no workspace base: ")
        .assert_lacks("crane-cargo guard: checked");
}

#[test]
#[ignore = "needs a Nix daemon"]
fn a_dirty_first_call_builds_the_base_at_head_and_records_it() {
    let repo = Repo::new();
    let head = repo.head();
    repo.add_comment(unique_stamp());

    let outcome = repo.call_verbose(&["test", "-p", "leaf"]);

    outcome
        .assert_success()
        .assert_automatic_base(&head)
        .assert_guarded();
    assert_eq!(outcome.base_notes(), 1, "{}", outcome.all());

    assert_eq!(record_json(&repo, TEST_BUILD)["revision"], head.as_str());
    assert!(git_dir_file(&repo, TEST_BUILD).exists());
}

#[test]
#[ignore = "needs a Nix daemon"]
fn base_none_leaves_the_record_and_the_link_alone() {
    let repo = Repo::new();
    repo.call(&["test"]).assert_success();
    let kept = fs::read(record_file(&repo, TEST_BUILD)).expect("read the record");
    let linked = fs::read_link(git_dir_file(&repo, TEST_BUILD)).expect("read the link");
    repo.add_comment(unique_stamp());
    repo.commit_all("edit");

    repo.call_verbose(&["test", "--base", "none"])
        .assert_success()
        .assert_lacks("workspace base")
        .assert_lacks("crane-cargo guard: checked");

    assert_eq!(fs::read(record_file(&repo, TEST_BUILD)).ok(), Some(kept));
    assert_eq!(
        fs::read_link(git_dir_file(&repo, TEST_BUILD)).ok(),
        Some(linked)
    );
}

#[test]
#[ignore = "needs a Nix daemon"]
fn a_base_that_failed_to_build_at_head_is_not_built_again() {
    let repo = Repo::new();
    repo.add_clippy_warning();
    repo.commit_all("warning");
    let head = repo.head();
    let base = tool(
        repo.root(),
        "nix",
        &[
            "eval",
            "--raw",
            &format!(".#lib.crane-cargo.{}.bases", repo.system()),
            "--apply",
            "bases: (bases { subcommand = \"clippy\"; profile = \"dev\"; }).drvPath",
        ],
    );
    let warning = format!(
        "warning: building the workspace base at {} failed; going on without one",
        short(&head)
    );
    repo.add_comment(unique_stamp());

    let failed = repo.call(&["clippy"]);

    failed.assert_failure();
    assert_eq!(failed.base_notes(), 0, "{}", failed.all());
    assert_eq!(
        failed.all().matches(&warning).count(),
        1,
        "{}",
        failed.all()
    );
    assert_eq!(record_json(&repo, CLIPPY)["failed"], head.as_str());

    let skipped = repo.call_verbose(&["clippy"]);

    skipped
        .assert_failure()
        .assert_contains("no workspace base:")
        .assert_lacks(&format!("building '{base}'"));
    assert_eq!(skipped.base_notes(), 1, "{}", skipped.all());
}

#[test]
#[ignore = "needs a Nix daemon"]
fn a_base_recorded_on_another_branch_is_not_used() {
    let repo = Repo::new();
    let head = repo.head();
    git(repo.root(), &["checkout", "--quiet", "-b", "side"]);
    repo.add_comment(unique_stamp());
    repo.commit_all("edit on the side branch");
    let side = repo.head();
    repo.call(&["test"]).assert_success();
    assert_eq!(record_json(&repo, TEST_BUILD)["revision"], side.as_str());
    git(repo.root(), &["checkout", "--quiet", "-"]);
    repo.add_comment(unique_stamp());

    repo.call_verbose(&["test", "-p", "leaf"])
        .assert_success()
        .assert_automatic_base(&head)
        .assert_lacks(&format!("the workspace base at {}", short(&side)))
        .assert_guarded();
}

#[test]
#[ignore = "needs a Nix daemon"]
fn an_edited_flake_runs_without_evaluating_a_workspace_base() {
    let repo = Repo::new();
    let head = repo.head();
    let flake = repo.root().join("flake.nix");
    let mut text = fs::read_to_string(&flake).expect("read the flake");
    text.push_str(&format!("# edit {}\n", unique_stamp()));
    fs::write(&flake, text).expect("write the flake");

    repo.call_verbose(&["test", "-p", "leaf"])
        .assert_success()
        .assert_contains(&format!(
            "no workspace base: flake.nix or flake.lock differ from {}",
            short(&head)
        ))
        .assert_lacks("the workspace base is unavailable")
        .assert_lacks("inherits the dependency base")
        .assert_lacks("crane-cargo guard: checked");
}

#[test]
#[ignore = "needs a Nix daemon"]
fn a_clean_tree_with_added_untracked_files_takes_the_dirty_path() {
    let repo = Repo::new();
    let head = repo.head();
    let file = repo.path("crates/leaf/src/unlisted.rs");
    fs::write(file, format!("// {}\n", unique_stamp())).expect("write file");

    repo.call_verbose(&["test", "--add-untracked", "-p", "leaf"])
        .assert_success()
        .assert_automatic_base(&head);
}

#[test]
#[ignore = "needs a Nix daemon"]
fn changed_without_base_compares_with_head() {
    let repo = Repo::new();
    repo.call(&["test"]).assert_success();
    repo.add_leaf_test("committed_before_the_change", 10);
    repo.commit_all("leaf test");
    repo.add_comment_to("crates/app/src/main.rs", unique_stamp());

    repo.call(&["test", "--changed"])
        .assert_success()
        .assert_contains("greeting_comes_from_outside_the_workspace")
        .assert_lacks("increments")
        .assert_lacks("committed_before_the_change");
}

#[test]
#[ignore = "needs a Nix daemon"]
fn a_base_on_other_dependencies_is_not_used() {
    let repo = Repo::new();
    depend_on_leaf_in_generated(&repo);

    repo.call_verbose(&["test", "-p", "leaf"])
        .assert_success()
        .assert_contains("no workspace base:")
        .assert_contains("other dependencies");
}

#[test]
#[ignore = "needs a Nix daemon"]
fn a_package_after_an_edit_to_another_member_reuses_the_workspace_build() {
    let repo = Repo::new();
    repo.call(&["test"]).assert_success();
    repo.add_comment_to("crates/generated/src/lib.rs", unique_stamp());

    repo.call_verbose(&["test", "-p", "leaf"])
        .assert_success()
        .assert_guarded()
        .assert_contains("increments")
        .assert_lacks("lists_data_files")
        .assert_contains("Compiling generated")
        .assert_lacks("Compiling leaf")
        .assert_lacks("units, 0 fresh");
}

#[test]
#[ignore = "needs a Nix daemon"]
fn changed_runs_the_dependents_and_narrows_to_the_member_directory() {
    let repo = Repo::new();
    repo.add_comment(unique_stamp());

    repo.call(&["test", "--changed"])
        .assert_success()
        .assert_contains("increments")
        .assert_contains("greeting_comes_from_outside_the_workspace")
        .assert_lacks("renders_lines_as_slice");
    call_in(&repo.path("crates/app"), &["test", "--changed"])
        .assert_success()
        .assert_contains("greeting_comes_from_outside_the_workspace")
        .assert_lacks("increments");
    call_in(&repo.path("crates/macros"), &["test", "--changed"])
        .assert_success()
        .assert_lacks("renders_lines_as_slice")
        .assert_lacks("greeting_comes_from_outside_the_workspace");
}

#[test]
#[ignore = "needs a Nix daemon"]
fn a_call_that_links_a_base_removes_the_stale_artifacts_link() {
    let repo = Repo::new();
    let head = repo.head();
    let link = plant_stale_link(&repo, "test-dev-artifacts");
    repo.add_comment(unique_stamp());

    repo.call_verbose(&["test", "-p", "leaf"])
        .assert_success()
        .assert_automatic_base(&head);

    assert!(link.symlink_metadata().is_err());

    let link = plant_stale_link(&repo, "test-dev-artifacts");

    repo.call_verbose(&["test", "--base", "HEAD", "-p", "leaf"])
        .assert_success()
        .assert_used_the_base();

    assert!(link.symlink_metadata().is_err());
}

#[test]
#[ignore = "needs a Nix daemon"]
fn a_dirty_call_prefers_a_built_base_at_head_to_the_recorded_one() {
    let repo = Repo::new();
    let (_, head) = committed_after_a_dirty_call(&repo);
    build_test_base(&repo, &head);
    repo.add_comment(unique_stamp());

    let outcome = repo.call_verbose(&["test", "-p", "leaf"]);

    outcome
        .assert_success()
        .assert_contains(&using(&head))
        .assert_guarded();
    assert!(!outcome.built("-test-build"), "{}", outcome.all());
}

#[test]
#[ignore = "needs a Nix daemon"]
fn a_dirty_call_does_not_build_a_base_at_head_over_the_recorded_one() {
    let repo = Repo::new();
    let (recorded, head) = committed_after_a_dirty_call(&repo);
    repo.add_comment(unique_stamp());

    let outcome = repo.call_verbose(&["test", "-p", "leaf"]);

    outcome.assert_success().assert_contains(&using(&recorded));
    assert!(!outcome.built("-test-build"), "{}", outcome.all());

    build_test_base(&repo, &head);
    repo.add_comment(unique_stamp());

    repo.call_verbose(&["test", "-p", "leaf"])
        .assert_success()
        .assert_contains(&using(&head));
}

#[test]
#[ignore = "needs a Nix daemon"]
fn a_new_worktree_uses_the_base_of_another_and_a_clean_test_runs_the_check() {
    let repo = Repo::new();
    let recorded = commit_an_edit(&repo);
    repo.call(&["test"]).assert_success();
    let worktree = repo.worktree("side");
    commit_an_edit(&worktree);
    worktree.add_comment(unique_stamp());

    let outcome = worktree.call_verbose(&["test", "-p", "leaf"]);

    outcome
        .assert_success()
        .assert_contains(&using(&recorded))
        .assert_guarded();
    assert!(!outcome.built("-test-build"), "{}", outcome.all());

    let worktree = repo.worktree("clean");
    commit_an_edit(&worktree);
    let run = check(&worktree, "nextest");

    worktree
        .call_verbose(&["test"])
        .assert_success()
        .assert_contains(&format!("building '{run}'"))
        .assert_lacks("workspace base");
}

#[test]
#[ignore = "needs a Nix daemon"]
fn a_worktree_keeps_its_own_record_and_the_main_one_finds_its_base() {
    let repo = Repo::new();
    let worktree = repo.worktree("side");
    let recorded = commit_an_edit(&worktree);

    worktree.call(&["test"]).assert_success();

    assert!(!record_file(&repo, TEST_BUILD).exists());
    assert_eq!(
        record_json(&worktree, TEST_BUILD)["revision"],
        recorded.as_str()
    );

    git(repo.root(), &["merge", "--quiet", "--ff-only", "side"]);
    commit_an_edit(&repo);
    repo.add_comment(unique_stamp());

    repo.call_verbose(&["test", "-p", "leaf"])
        .assert_success()
        .assert_contains(&using(&recorded));
    assert_eq!(
        record_json(&worktree, TEST_BUILD)["revision"],
        recorded.as_str()
    );
    assert!(record_file(&repo, TEST_BUILD).is_file());
}

#[test]
#[ignore = "needs a Nix daemon"]
fn a_nearer_base_on_another_lock_file_does_not_hide_a_farther_one() {
    let repo = Repo::new();
    let recorded = commit_an_edit(&repo);
    repo.call(&["test"]).assert_success();
    let other = repo.worktree("other-dependencies");
    depend_on_leaf_in_generated(&other);
    other.commit_all("other dependencies");
    other.call(&["test"]).assert_success();
    let worktree = other.worktree("reverted");
    git(worktree.root(), &["revert", "--no-edit", "HEAD"]);
    worktree.add_comment(unique_stamp());

    let outcome = worktree.call_verbose(&["test", "-p", "leaf"]);

    outcome.assert_success().assert_contains(&using(&recorded));
    assert!(!outcome.built("-test-build"), "{}", outcome.all());
}

#[test]
#[ignore = "needs a Nix daemon"]
fn a_base_another_worktree_recorded_on_another_branch_is_not_used() {
    let repo = Repo::new();
    let worktree = repo.worktree("side");
    let side = commit_an_edit(&worktree);
    worktree.call(&["test"]).assert_success();
    let head = commit_an_edit(&repo);
    repo.add_comment(unique_stamp());

    repo.call_verbose(&["test", "-p", "leaf"])
        .assert_success()
        .assert_automatic_base(&head)
        .assert_lacks(&format!("the workspace base at {}", short(&side)));
}

#[test]
#[ignore = "needs a Nix daemon"]
fn a_base_at_head_that_failed_and_is_built_now_is_used() {
    let repo = Repo::new();
    let head = commit_an_edit(&repo);
    repo.call(&["test", "-p", "leaf"]).assert_success();
    let file = record_file(&repo, TEST_BUILD);
    fs::create_dir_all(file.parent().expect("a parent")).expect("create directory");
    fs::write(&file, format!("{{\"failed\":\"{head}\"}}")).expect("write the record");
    build_test_base(&repo, &head);
    repo.add_comment(unique_stamp());

    repo.call_verbose(&["test", "-p", "leaf"])
        .assert_success()
        .assert_contains(&using(&head));
}

#[test]
#[ignore = "needs a Nix daemon"]
fn only_a_clean_call_with_arguments_keeps_the_older_base_after_a_commit() {
    let repo = Repo::new();
    let recorded = commit_an_edit(&repo);
    repo.call(&["test"]).assert_success();
    repo.call(&["clippy"]).assert_success();
    let head = commit_an_edit(&repo);

    repo.call_verbose(&["test", "-p", "leaf"])
        .assert_success()
        .assert_contains(&using(&recorded));

    for (subcommand, check_name, base) in [
        ("test", "nextest", TEST_BUILD),
        ("clippy", "clippy", CLIPPY),
    ] {
        let run = check(&repo, check_name);

        repo.call_verbose(&[subcommand])
            .assert_success()
            .assert_contains(&format!("building '{run}'"))
            .assert_lacks("workspace base");

        assert_eq!(record_json(&repo, base)["revision"], head.as_str());
    }
}
