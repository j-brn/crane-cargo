//! The `check` subcommand, which runs on the dependency base.

use crate::support::{Repo, unique_stamp};

#[test]
#[ignore = "needs a Nix daemon"]
fn check_fails_on_a_type_error_with_the_compiler_message() {
    let repo = Repo::new();
    repo.append(
        "crates/leaf/src/lib.rs",
        "\npub fn mistyped() -> u32 {\n    \"text\"\n}\n",
    );

    repo.call(&["check"])
        .assert_failure()
        .assert_contains("mismatched types");
    repo.call_verbose(&["check"])
        .assert_failure()
        .assert_lacks("cached pass");
}

#[test]
#[ignore = "needs a Nix daemon"]
fn check_is_a_cached_pass_until_rerun_and_stores_no_target_directory() {
    let repo = Repo::new();
    repo.add_comment(unique_stamp());

    repo.call_verbose(&["check"])
        .assert_success()
        .assert_lacks("cached pass");
    repo.call_verbose(&["c"])
        .assert_success()
        .assert_contains("cached pass");
    repo.call_verbose(&["check", "--rerun"])
        .assert_success()
        .assert_lacks("cached pass");

    assert!(!repo.path("target").exists());
}
