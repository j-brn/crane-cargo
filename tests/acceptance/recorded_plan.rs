//! Calls that reuse the plan an earlier call recorded for the same content.

use std::fs;
use std::process::Command;

use serde_json::Value;

use crate::support::{
    BINARY, PLANS, Repo, TEST_BUILD, git, git_dir_file, plans_file, plans_json, record_dir_in,
    record_json, run_in, short, tool, unique_stamp,
};

const MARKER: &str = "marked by the test";
const USED: &str = "note: marked by the test";

fn change_recorded_plans(repo: &Repo, change: impl Fn(&mut Value)) {
    let mut record = plans_json(repo);

    for entry in record["plans"].as_array_mut().expect("a list of plans") {
        change(&mut entry["plan"]);
    }

    fs::write(plans_file(repo), record.to_string()).expect("write the recorded plans");
}

/// Adds `marker` to the notes of every recorded plan, so a call that prints
/// `note: <marker>` used a recorded plan.
fn mark_recorded_plans(repo: &Repo, marker: &str) {
    change_recorded_plans(repo, |plan| {
        plan["notes"]
            .as_array_mut()
            .expect("a list of notes")
            .push(marker.into());
    });
}

fn checked_and_marked() -> Repo {
    let repo = Repo::new();

    repo.call(&["check"]).assert_success();
    mark_recorded_plans(&repo, MARKER);

    repo
}

#[test]
#[ignore = "needs a Nix daemon"]
fn a_second_call_on_an_unchanged_tree_uses_the_recorded_plan_and_writes_nothing() {
    let repo = checked_and_marked();
    let written = fs::read(plans_file(&repo)).expect("read the recorded plans");

    repo.call_verbose(&["check"])
        .assert_success()
        .assert_contains(USED)
        .assert_contains("cached pass");

    assert_eq!(fs::read(plans_file(&repo)).ok(), Some(written));
}

#[test]
#[ignore = "needs a Nix daemon"]
fn an_edit_evaluates_again_and_the_restored_tree_is_recorded_again() {
    let repo = checked_and_marked();
    let file = repo.path("crates/leaf/src/lib.rs");
    let original = fs::read_to_string(&file).expect("read file");
    let content = plans_json(&repo)["plans"][0]["content"].clone();

    repo.add_comment(unique_stamp());
    repo.call_verbose(&["check"])
        .assert_success()
        .assert_lacks(USED);
    fs::write(&file, original).expect("restore file");
    repo.call_verbose(&["check"])
        .assert_success()
        .assert_lacks(USED);

    assert_eq!(plans_json(&repo)["plans"][0]["content"], content);

    mark_recorded_plans(&repo, MARKER);

    repo.call_verbose(&["check"])
        .assert_success()
        .assert_contains(USED);
}

#[test]
#[ignore = "needs a Nix daemon"]
fn a_recorded_plan_naming_a_missing_derivation_is_evaluated_again() {
    let repo = checked_and_marked();
    let missing = format!("/nix/store/{}-missing.drv", "0".repeat(32));

    change_recorded_plans(&repo, |plan| plan["runs"][0] = missing.as_str().into());

    repo.call_verbose(&["check"])
        .assert_success()
        .assert_lacks(USED);

    let text = plans_json(&repo).to_string();

    assert!(!text.contains(&missing), "{text}");
}

#[test]
#[ignore = "needs a Nix daemon"]
fn evaluate_replaces_the_recorded_plan_and_rerun_alone_uses_it() {
    let repo = checked_and_marked();

    repo.call_verbose(&["check", "--rerun"])
        .assert_success()
        .assert_contains(USED);
    repo.call_verbose(&["check", "--evaluate"])
        .assert_success()
        .assert_lacks(USED);

    let record = plans_json(&repo);

    assert!(!record.to_string().contains(MARKER), "{record}");
    assert_eq!(record["plans"].as_array().map(Vec::len), Some(1));
}

#[test]
#[ignore = "needs a Nix daemon"]
fn an_untracked_source_file_is_refused_after_a_recorded_call() {
    let repo = checked_and_marked();

    fs::write(repo.path("crates/leaf/src/unlisted.rs"), "// new\n").expect("write file");

    repo.call(&["check"])
        .assert_failure()
        .assert_contains("untracked files")
        .assert_contains("crates/leaf/src/unlisted.rs");

    assert!(plans_json(&repo).to_string().contains(MARKER));

    repo.call_verbose(&["check", "--add-untracked"])
        .assert_success()
        .assert_lacks(USED);
}

#[test]
#[ignore = "needs a Nix daemon"]
fn a_second_call_on_a_dirty_tree_uses_the_recorded_plan_with_one_base_note() {
    let repo = Repo::new();
    let head = repo.head();

    repo.add_comment(unique_stamp());
    repo.call(&["test", "-p", "leaf"]).assert_success();
    mark_recorded_plans(&repo, MARKER);

    let outcome = repo.call_verbose(&["test", "-p", "leaf"]);

    outcome
        .assert_success()
        .assert_contains(USED)
        .assert_automatic_base(&head);
    assert_eq!(outcome.base_notes(), 1, "{}", outcome.all());
}

#[test]
#[ignore = "needs a Nix daemon"]
fn a_garbled_file_or_one_with_another_header_is_replaced() {
    let repo = checked_and_marked();
    let file = plans_file(&repo);
    let header = plans_json(&repo)["nixConfig"].clone();
    let mut foreign = plans_json(&repo);

    foreign["nixConfig"] = "0000000000000000".into();

    for text in [foreign.to_string(), "not a record".to_owned()] {
        fs::write(&file, text).expect("write the recorded plans");

        repo.call_verbose(&["check"])
            .assert_success()
            .assert_lacks(USED);

        let replaced = plans_json(&repo);

        assert_eq!(replaced["nixConfig"], header);
        assert_eq!(replaced["plans"].as_array().map(Vec::len), Some(1));
    }
}

#[test]
#[ignore = "needs a Nix daemon"]
fn an_untracked_and_ignored_lock_file_records_no_plan() {
    let repo = Repo::with_ignored_lock();

    repo.call(&["check"]).assert_success();

    assert!(!plans_file(&repo).exists());
}

#[test]
#[ignore = "needs a Nix daemon"]
fn an_input_from_a_dirty_git_tree_records_no_plan() {
    let (repo, _input) = Repo::with_dirty_input();
    let metadata = tool(
        repo.root(),
        "nix",
        &["flake", "metadata", "--json", "--no-write-lock-file"],
    );

    assert!(metadata.contains("\"dirtyRev\""), "{metadata}");

    repo.call(&["check"]).assert_success();

    assert_eq!(
        git(
            repo.root(),
            &["status", "--porcelain", "--untracked-files=no"]
        ),
        ""
    );
    assert!(!plans_file(&repo).exists());
}

#[test]
#[ignore = "needs a Nix daemon"]
fn git_index_file_naming_the_default_index_uses_the_recorded_plan() {
    let repo = checked_and_marked();
    let index = repo.root().join(".git/index");
    let other = repo.root().join(".git/other-index");

    repo.call_with_index(&index, &["check", "-v"])
        .assert_success()
        .assert_contains(USED);

    fs::copy(&index, &other).expect("copy the index");

    repo.call_with_index(&other, &["check", "-v"])
        .assert_success()
        .assert_lacks(USED);
}

/// Writes `record` as `name` into the git directory and removes every record
/// in the cache.
fn plant(repo: &Repo, name: &str, record: &Value) {
    let records = plans_file(repo)
        .parent()
        .expect("a record directory")
        .to_owned();

    fs::remove_dir_all(records).expect("remove the records");
    let planted = git_dir_file(repo, &format!("{name}.json"));

    fs::create_dir_all(planted.parent().expect("a parent")).expect("create directory");
    fs::write(planted, record.to_string()).expect("plant the record");
}

#[test]
#[ignore = "needs a Nix daemon"]
fn a_plan_planted_in_the_git_directory_is_ignored() {
    let repo = Repo::new();

    repo.call(&["check"]).assert_success();
    let recorded = plans_json(&repo);
    let clippy = format!(".#checks.{}.clippy.drvPath", repo.system());
    let other = tool(repo.root(), "nix", &["eval", "--raw", &clippy]);
    let mut planted = recorded.clone();
    let plan = &mut planted["plans"][0]["plan"];

    assert_ne!(plan["runs"], Value::from(vec![other.clone()]));
    plan["runs"] = vec![other].into();
    plan["notes"] = vec![MARKER].into();
    plant(&repo, PLANS, &planted);

    repo.call_verbose(&["check"])
        .assert_success()
        .assert_lacks(USED);

    assert_eq!(
        plans_json(&repo)["plans"][0]["plan"],
        recorded["plans"][0]["plan"]
    );
}

#[test]
#[ignore = "needs a Nix daemon"]
fn a_base_record_planted_in_the_git_directory_is_ignored() {
    let repo = Repo::new();
    let older = repo.head();

    repo.call(&["test"]).assert_success();
    let mut planted = record_json(&repo, TEST_BUILD);
    let other = plans_json(&repo)["plans"][0]["plan"]["runs"][0].clone();

    assert_ne!(planted["derivation"], other);
    planted["derivation"] = other;
    repo.add_comment(unique_stamp());
    repo.commit_all("edit");
    let head = repo.head();

    repo.add_comment(unique_stamp());
    plant(&repo, TEST_BUILD, &planted);

    repo.call_verbose(&["test", "-p", "leaf"])
        .assert_success()
        .assert_automatic_base(&head)
        .assert_lacks(&format!("the workspace base at {}", short(&older)));

    assert_eq!(record_json(&repo, TEST_BUILD)["revision"], head.as_str());
}

#[test]
#[ignore = "needs a Nix daemon"]
fn a_relative_cache_variable_falls_back_to_the_home_directory() {
    let repo = Repo::new();
    let home = tempfile::tempdir().expect("temporary directory");
    let mut command = Command::new(BINARY);

    command
        .env("XDG_CACHE_HOME", "relative")
        .env("HOME", home.path());

    run_in(&repo.workspace(), &mut command, &["check"]).assert_success();

    let records = record_dir_in(&home.path().join(".cache"), &repo);

    assert!(records.join(format!("{PLANS}.json")).is_file());
    assert!(!plans_file(&repo).exists());
    assert!(!repo.workspace().join("relative").exists());
}

#[test]
#[ignore = "needs a Nix daemon"]
fn without_a_cache_directory_a_call_warns_once_and_records_nothing() {
    let repo = Repo::new();
    let mut command = Command::new(BINARY);

    command.env("XDG_CACHE_HOME", "relative").env_remove("HOME");

    let outcome = run_in(&repo.workspace(), &mut command, &["test"]);

    outcome.assert_success();
    assert_eq!(
        outcome.all().matches("running without records").count(),
        1,
        "{}",
        outcome.all()
    );
    assert!(!git_dir_file(&repo, &format!("{PLANS}.json")).exists());
    assert!(!git_dir_file(&repo, &format!("{TEST_BUILD}.json")).exists());
    assert!(!repo.workspace().join("relative").exists());
}
