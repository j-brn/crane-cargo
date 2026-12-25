//! The package base, which `build` and `run` inherit.

use std::collections::BTreeSet;

use crate::support::{
    Outcome, PACKAGE_BASE, Repo, TEST_BUILD, check, commit_an_edit, git, git_dir_file, record_file,
    record_json, short, unique_stamp, using,
};

fn compiled(outcome: &Outcome) -> BTreeSet<String> {
    outcome
        .all()
        .lines()
        .filter_map(|line| line.split_once(" Compiling ")?.1.split(' ').next())
        .map(str::to_owned)
        .collect()
}

#[test]
#[ignore = "needs a Nix daemon"]
fn a_clean_first_build_builds_the_package_base_and_test_the_test_build() {
    let repo = Repo::new();
    let head = commit_an_edit(&repo);

    let build = repo.call_verbose(&["build"]);

    build
        .assert_success()
        .assert_contains(&format!("built the workspace base at {}", short(&head)));
    assert!(build.built("-package-base"), "{}", build.all());
    assert!(!build.built("-test-build"), "{}", build.all());
    assert!(repo.path("target/debug/app").is_file());
    assert_eq!(record_json(&repo, PACKAGE_BASE)["revision"], head.as_str());
    assert!(git_dir_file(&repo, PACKAGE_BASE).exists());
    assert!(!record_file(&repo, TEST_BUILD).exists());

    let test = repo.call_verbose(&["test"]);

    test.assert_success();
    assert!(test.built("-test-build"), "{}", test.all());
    assert_eq!(record_json(&repo, TEST_BUILD)["revision"], head.as_str());
}

#[test]
#[ignore = "needs a Nix daemon"]
fn a_call_after_an_edit_reuses_the_units_of_the_package_base() {
    let repo = Repo::new();
    let head = commit_an_edit(&repo);
    repo.call(&["build"]).assert_success();

    // `leaf` alone lacks the feature that `app` enables, so it is always compiled.
    for (edited, args, expected) in [
        ("app/src/main.rs", &["build"][..], &["app"][..]),
        ("app/src/main.rs", &["run", "-p", "app"], &["app"]),
        ("app/src/main.rs", &["build", "-p", "leaf"], &["leaf"]),
        ("leaf/src/lib.rs", &["build"], &["app", "leaf"]),
        ("leaf/src/lib.rs", &["run", "-p", "app"], &["app", "leaf"]),
    ] {
        repo.add_comment_to(&format!("crates/{edited}"), unique_stamp());

        let outcome = repo.call_verbose(args);

        outcome
            .assert_success()
            .assert_contains(&using(&head))
            .assert_guarded();
        assert_eq!(
            compiled(&outcome),
            expected.iter().map(|name| (*name).to_owned()).collect(),
            "{args:?} after an edit to {edited}:\n{}",
            outcome.all()
        );

        git(repo.root(), &["checkout", "--quiet", "--", "."]);
    }
}

#[test]
#[ignore = "needs a Nix daemon"]
fn a_clean_release_build_without_a_stored_base_is_the_package_check() {
    let repo = Repo::new();
    commit_an_edit(&repo);
    let package = check(&repo, "package");

    let outcome = repo.call_verbose(&["build", "--release"]);

    outcome
        .assert_success()
        .assert_contains(&format!("building '{package}'"))
        .assert_lacks("workspace base");
}

#[test]
#[ignore = "needs a Nix daemon"]
fn a_package_base_that_failed_on_a_clean_tree_is_not_built_again() {
    let repo = Repo::new();
    repo.append(
        "crates/app/src/main.rs",
        "\nfn mistyped() -> u32 {\n    \"text\"\n}\n",
    );
    let head = commit_an_edit(&repo);

    let failed = repo.call_verbose(&["build", "-p", "leaf"]);

    failed.assert_success().assert_contains(&format!(
        "warning: building the workspace base at {} failed; going on without one",
        short(&head)
    ));
    assert!(failed.built("-package-base"), "{}", failed.all());
    assert_eq!(record_json(&repo, PACKAGE_BASE)["failed"], head.as_str());

    let skipped = repo.call_verbose(&["build", "-p", "generated"]);

    skipped
        .assert_success()
        .assert_contains("no workspace base: its build at");
    assert!(!skipped.built("-package-base"), "{}", skipped.all());
}
