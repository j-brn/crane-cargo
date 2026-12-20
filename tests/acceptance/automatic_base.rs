//! Calls without `--base`, which pick the workspace base themselves.

use std::fs;

use serde_json::Value;

use crate::support::{
    Outcome, Repo, TEST_BUILD, base_link, call_in, git, plant_stale_link, record_file, short, tool,
    unique_stamp,
};

const CLIPPY: &str = "clippy-dev-base";

fn record(repo: &Repo, name: &str) -> Value {
    let file = record_file(repo, name);
    let text = fs::read_to_string(&file)
        .unwrap_or_else(|error| panic!("cannot read {}: {error}", file.display()));

    serde_json::from_str(&text).expect("the record is JSON")
}

fn using(revision: &str) -> String {
    format!("using the workspace base at {}", short(revision))
}

fn built_a_test_build(outcome: &Outcome) -> bool {
    outcome
        .all()
        .lines()
        .any(|line| line.contains("building '") && line.contains("-test-build"))
}

fn base_notes(outcome: &Outcome) -> usize {
    outcome
        .all()
        .lines()
        .filter(|line| line.starts_with("note:") && line.contains("workspace base"))
        .count()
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

    repo.call(&["test"])
        .assert_success()
        .assert_contains("cached pass")
        .assert_lacks("workspace base");

    assert_eq!(record(&repo, TEST_BUILD)["revision"], repo.head().as_str());
    assert!(base_link(&repo, TEST_BUILD).exists());
}

#[test]
#[ignore = "needs a Nix daemon"]
fn a_clean_build_after_a_clean_test_uses_the_base_at_head() {
    let repo = Repo::new();
    repo.add_comment(unique_stamp());
    repo.commit_all("edit");
    let head = repo.head();
    repo.call(&["test"]).assert_success();

    let outcome = repo.call(&["build"]);

    outcome
        .assert_success()
        .assert_contains(&using(&head))
        .assert_lacks("Compiling leaf");
    assert!(!built_a_test_build(&outcome), "{}", outcome.all());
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

    repo.call(&["test", "--base", "HEAD~1", "-p", "leaf"])
        .assert_success()
        .assert_used_the_base()
        .assert_guarded();

    assert_eq!(fs::read_to_string(&file).ok(), Some(failed));

    repo.call(&["test", "--base", "HEAD", "-p", "leaf"])
        .assert_success()
        .assert_used_the_base()
        .assert_guarded();

    let kept = record(&repo, TEST_BUILD);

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

    let outcome = repo.call(&["test"]);

    outcome
        .assert_success()
        .assert_contains(&using(&head))
        .assert_guarded();
    assert_eq!(base_notes(&outcome), 1, "{}", outcome.all());
    assert!(!built_a_test_build(&outcome), "{}", outcome.all());
}

#[test]
#[ignore = "needs a Nix daemon"]
fn a_committed_edit_is_a_cached_pass_on_the_recorded_base() {
    let repo = Repo::new();
    let head = repo.head();
    repo.add_comment(unique_stamp());
    repo.call(&["test"])
        .assert_success()
        .assert_automatic_base(&head);
    repo.commit_all("edit");

    repo.call(&["test"])
        .assert_success()
        .assert_contains("cached pass")
        .assert_contains(&using(&head))
        .assert_lacks("Compiling");
}

#[test]
#[ignore = "needs a Nix daemon"]
fn a_clean_call_with_a_rejected_or_unreadable_record_runs_the_plain_plan() {
    let repo = Repo::new();
    repo.call(&["test"]).assert_success();
    let file = record_file(&repo, TEST_BUILD);
    let mut rejected = record(&repo, TEST_BUILD);
    rejected["revision"] = git(repo.root(), &["rev-parse", "HEAD~1"]).trim().into();
    fs::write(&file, rejected.to_string()).expect("write the record");

    for record_text in [None, Some("not a record")] {
        if let Some(text) = record_text {
            fs::write(&file, text).expect("write the record");
        }
        repo.add_comment(unique_stamp());
        repo.commit_all("edit");

        let outcome = repo.call(&["test"]);

        outcome
            .assert_success()
            .assert_lacks("the workspace base at")
            .assert_lacks("crane-cargo guard: checked");

        if record_text.is_some() {
            outcome.assert_lacks("workspace base");
        } else {
            outcome.assert_contains("no workspace base: ");
        }
    }

    assert_eq!(record(&repo, TEST_BUILD)["revision"], repo.head().as_str());
}

#[test]
#[ignore = "needs a Nix daemon"]
fn a_dirty_first_call_builds_the_base_at_head_and_records_it() {
    let repo = Repo::new();
    let head = repo.head();
    repo.add_comment(unique_stamp());

    let outcome = repo.call(&["test", "-p", "leaf"]);

    outcome
        .assert_success()
        .assert_automatic_base(&head)
        .assert_guarded();
    assert_eq!(base_notes(&outcome), 1, "{}", outcome.all());

    assert_eq!(record(&repo, TEST_BUILD)["revision"], head.as_str());
    assert!(base_link(&repo, TEST_BUILD).exists());
}

#[test]
#[ignore = "needs a Nix daemon"]
fn base_none_leaves_the_record_and_the_link_alone() {
    let repo = Repo::new();
    repo.call(&["test"]).assert_success();
    let kept = fs::read(record_file(&repo, TEST_BUILD)).expect("read the record");
    let linked = fs::read_link(base_link(&repo, TEST_BUILD)).expect("read the link");
    repo.add_comment(unique_stamp());
    repo.commit_all("edit");

    repo.call(&["test", "--base", "none"])
        .assert_success()
        .assert_lacks("workspace base")
        .assert_lacks("crane-cargo guard: checked");

    assert_eq!(fs::read(record_file(&repo, TEST_BUILD)).ok(), Some(kept));
    assert_eq!(
        fs::read_link(base_link(&repo, TEST_BUILD)).ok(),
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
    let building_the_base = format!("building '{base}'");
    repo.add_comment(unique_stamp());

    let failed = repo.call(&["clippy"]);

    failed
        .assert_failure()
        .assert_contains(&format!(
            "no workspace base: building it at {} failed",
            short(&head)
        ))
        .assert_contains(&building_the_base);
    assert_eq!(base_notes(&failed), 1, "{}", failed.all());
    assert_eq!(record(&repo, CLIPPY)["failed"], head.as_str());

    let skipped = repo.call(&["clippy"]);

    skipped
        .assert_failure()
        .assert_contains("no workspace base:")
        .assert_lacks(&building_the_base);
    assert_eq!(base_notes(&skipped), 1, "{}", skipped.all());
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
    assert_eq!(record(&repo, TEST_BUILD)["revision"], side.as_str());
    git(repo.root(), &["checkout", "--quiet", "-"]);
    repo.add_comment(unique_stamp());

    repo.call(&["test", "-p", "leaf"])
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

    repo.call(&["test", "-p", "leaf"])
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

    repo.call(&["test", "--add-untracked", "-p", "leaf"])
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

    repo.call(&["test", "-p", "leaf"])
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

    repo.call(&["test", "-p", "leaf"])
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

    repo.call(&["test", "-p", "leaf"])
        .assert_success()
        .assert_automatic_base(&head);

    assert!(link.symlink_metadata().is_err());

    let link = plant_stale_link(&repo, "test-dev-artifacts");

    repo.call(&["test", "--base", "HEAD", "-p", "leaf"])
        .assert_success()
        .assert_used_the_base();

    assert!(link.symlink_metadata().is_err());
}
