//! Calls in a flake that offers several Cargo workspaces under `workspaces`.

use std::fs;
use std::path::Path;

use serde_json::Value;

use crate::support::{
    Outcome, PLANS, Repo, TEST_BUILD, call_as_cargo_in, call_in, copy_tree, git, git_dir_file,
    plans_file, real_cargo, record_dir_in, record_file, record_json, unique_stamp, using,
};

const HAMMER: &str = "tools/crates/hammer/src/lib.rs";
const API: &str = "services/api/src/lib.rs";
const TOOLS_PLANS: &str = "workspaces/tools/plans";
const REAL_CARGO_PASSED: &str = "test tests::unlisted_has_no_entry ... ok";
const REJECTED: [&str; 2] = ["build", "--message-format=json"];

fn call(repo: &Repo, directory: &str, args: &[&str]) -> Outcome {
    call_in(&repo.root().join(directory), args)
}

fn edit(repo: &Repo, file: &str) {
    let path = repo.root().join(file);
    let text = fs::read_to_string(&path).expect("read file");

    fs::write(path, format!("{text}\n// edit {}\n", unique_stamp())).expect("write file");
}

fn commit_edit(repo: &Repo, file: &str) -> String {
    edit(repo, file);
    repo.commit_all("edit");

    repo.head()
}

fn assert_unlisted_goes_to_the_real_cargo(repo: &Repo) {
    let unlisted = repo.root().join("unlisted");

    for (args, printed) in [
        (&["test"][..], REAL_CARGO_PASSED),
        (&REJECTED, "\"reason\":\"build-finished\""),
    ] {
        for outcome in [
            call_in(&unlisted, args),
            call_as_cargo_in(&unlisted, args, Some(&real_cargo())),
        ] {
            outcome.assert_success().assert_contains(printed);
        }
    }
}

/// The names in `directory`, or none when it does not exist.
fn names_in(directory: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(directory)
        .into_iter()
        .flatten()
        .map(|entry| {
            let name = entry.expect("directory entry").file_name();

            name.into_string().expect("the name is UTF-8")
        })
        .collect();

    names.sort();

    names
}

#[test]
#[ignore = "needs a Nix daemon"]
fn a_call_runs_and_records_only_the_cargo_workspace_it_is_in() {
    let repo = Repo::with_workspaces();

    for (directory, passes, other) in [
        ("tools", "hammer_strikes", "api_answers"),
        ("tools/crates/hammer/src", "hammer_strikes", "api_answers"),
        ("services/api", "api_answers", "hammer_strikes"),
    ] {
        call(&repo, directory, &["test", "--rerun"])
            .assert_success()
            .assert_contains(passes)
            .assert_lacks(other);
    }

    assert_unlisted_goes_to_the_real_cargo(&repo);

    for workspace in ["tools", "services/api"] {
        let base = format!("workspaces/{workspace}/{TEST_BUILD}");
        let plans = record_json(&repo, &format!("workspaces/{workspace}/{PLANS}"));

        assert!(record_file(&repo, &base).is_file(), "{workspace}");
        assert!(git_dir_file(&repo, &base).is_symlink(), "{workspace}");

        for entry in plans["plans"].as_array().expect("a list of plans") {
            let attribute = entry["attribute"].as_str().expect("an attribute");

            assert!(
                attribute.ends_with(&format!(".workspaces.\"{workspace}\".plan")),
                "{attribute}"
            );
        }
    }

    assert_eq!(
        names_in(&record_dir_in(&repo.cache(), &repo)),
        ["workspaces"]
    );
    assert_eq!(names_in(&git_dir_file(&repo, "")), ["workspaces"]);
}

/// Writes the plans recorded for `tools` to the record of the top-level plan,
/// as plans of that attribute and each changed by `change`.
fn plant_top_level_plans(repo: &Repo, change: impl Fn(&mut Value)) {
    let mut record = record_json(repo, TOOLS_PLANS);

    for entry in record["plans"].as_array_mut().expect("a list of plans") {
        entry["attribute"] = format!(".#lib.crane-cargo.{}.plan", repo.system()).into();
        change(entry);
    }

    fs::write(plans_file(repo), record.to_string()).expect("plant the record");
}

#[test]
#[ignore = "needs a Nix daemon"]
fn the_top_level_plan_answers_no_call_in_a_flake_that_offers_workspaces() {
    let repo = Repo::with_workspaces();
    repo.replace_in_flake(
        "        workspaces = ",
        "        inherit (workspace system \"tools\") plan bases;\n        workspaces = ",
    );
    repo.commit_all("offer a top-level plan too");

    call(&repo, "tools", &["test"]).assert_success();
    assert_unlisted_goes_to_the_real_cargo(&repo);

    plant_top_level_plans(&repo, |entry| {
        entry
            .as_object_mut()
            .expect("an entry")
            .remove("lookedForWorkspaces")
            .expect("the entry says that the call looked for workspaces");
    });
    assert_unlisted_goes_to_the_real_cargo(&repo);

    // The record decides the call as soon as it has the field, so it is the
    // missing field that kept it from doing so.
    plant_top_level_plans(&repo, |_| {});
    call(&repo, "unlisted", &["test"])
        .assert_success()
        .assert_lacks(REAL_CARGO_PASSED);
}

#[test]
#[ignore = "needs a Nix daemon"]
fn a_base_comes_from_the_same_workspace_of_another_worktree_or_revision() {
    let repo = Repo::with_workspaces();
    let of_tools = commit_edit(&repo, HAMMER);
    call(&repo, "tools", &["test"]).assert_success();
    let of_api = commit_edit(&repo, API);
    call(&repo, "services/api", &["test"]).assert_success();

    let worktree = repo.worktree("side");
    edit(&worktree, HAMMER);
    edit(&worktree, API);
    worktree.commit_all("edit");
    edit(&worktree, HAMMER);
    edit(&worktree, API);

    for (directory, package, recorded) in [
        ("tools", "hammer", &of_tools),
        ("services/api", "api", &of_api),
    ] {
        let outcome = call(&worktree, directory, &["test", "-v", "-p", package]);

        outcome
            .assert_success()
            .assert_contains(&using(recorded))
            .assert_guarded();
        assert!(!outcome.built("-test-build"), "{}", outcome.all());
    }

    call(
        &worktree,
        "tools",
        &["test", "-v", "--base", &of_api, "-p", "hammer"],
    )
    .assert_success()
    .assert_used_the_base()
    .assert_lacks("the run inherits the dependency base")
    .assert_guarded();
}

#[test]
#[ignore = "needs a Nix daemon"]
fn the_flakes_own_directory_and_the_same_one_in_two_flakes_keep_separate_records() {
    let repo = Repo::with_workspaces();
    repo.replace_in_flake("        \"tools\"\n", "        \"tools\"\n        \".\"\n");
    copy_tree(&repo.root().join("services/api"), repo.root());
    git(repo.root(), &["add", "Cargo.toml", "Cargo.lock", "src"]);

    let second = repo.root().join("second");

    copy_tree(&repo.root().join("tools"), &second.join("tools"));
    for name in ["flake.nix", "flake.lock"] {
        fs::copy(repo.root().join(name), second.join(name)).expect("copy file");
    }
    git(repo.root(), &["add", "second"]);
    repo.commit_all("a second flake");

    for (directory, flake_dir, name) in [
        ("tools", "", "tools"),
        ("second/tools", "second", "tools"),
        ("", "", "."),
    ] {
        call(&repo, directory, &["check"]).assert_success();

        let record = record_json(&repo, &format!("workspaces/{directory}/{PLANS}"));
        let [entry] = record["plans"]
            .as_array()
            .expect("a list of plans")
            .as_slice()
        else {
            panic!("not one plan: {record}");
        };
        let attribute = entry["attribute"].as_str().expect("an attribute");

        assert_eq!(entry["flakeDir"], flake_dir);
        assert!(
            attribute.ends_with(&format!(".workspaces.\"{name}\".plan")),
            "{attribute}"
        );
    }
}

#[test]
#[ignore = "needs a Nix daemon"]
fn a_call_outside_every_cargo_workspace_or_in_a_throwing_offer_is_an_error() {
    let repo = Repo::with_workspaces();

    call(&repo, "", &["check"])
        .assert_failure()
        .assert_contains("cannot read the cargo workspace in")
        .assert_contains("could not find `Cargo.toml`");
    call(&repo, "", &REJECTED)
        .assert_failure()
        .assert_contains("--message-format is not supported")
        .assert_lacks("cannot read the cargo workspace in");

    repo.replace_in_flake(
        "forAllSystems (system: {",
        "forAllSystems (system: throw \"the offer fails on purpose\" {",
    );

    for directory in ["tools", "unlisted"] {
        call(&repo, directory, &["test"])
            .assert_failure()
            .assert_contains("the offer fails on purpose")
            .assert_lacks("running the real cargo")
            .assert_lacks(REAL_CARGO_PASSED);
    }
}
