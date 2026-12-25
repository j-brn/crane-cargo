//! What a call prints: cargo's output, and the whole output with `-v`.

use std::fs;

use crate::support::{Outcome, Repo, unique_stamp};

const NIX_AND_CRANE: [&str; 4] = [
    "building '",
    "Running phase: ",
    "note: ",
    "crane-cargo guard: ",
];

fn lacks_nix_and_crane(outcome: &Outcome) {
    for text in NIX_AND_CRANE {
        outcome.assert_lacks(text);
    }
}

/// Lets the clippy build of the fixture end with `script`, after cargo.
fn end_clippy_with(repo: &Repo, script: &str) {
    let flake = repo.root().join("flake.nix");
    let text = fs::read_to_string(&flake).expect("read flake");
    let changed = text.replace(
        "          overrides.llvmCov = {",
        &format!(
            "          overrides.clippy.postBuild = ''{script}'';\n          overrides.llvmCov = {{"
        ),
    );

    assert_ne!(changed, text, "the fixture flake has no llvmCov overrides");
    fs::write(&flake, changed).expect("write flake");
}

#[test]
#[ignore = "needs a Nix daemon"]
fn a_test_prints_only_cargos_output_and_verbose_adds_the_rest_without_a_build() {
    let repo = Repo::new();

    repo.add_comment(unique_stamp());

    let built = repo.call(&["test"]);

    built
        .assert_success()
        .assert_contains("Compiling leaf")
        .assert_contains("increments");
    lacks_nix_and_crane(&built);

    let repeated = repo.call(&["test"]);

    repeated
        .assert_success()
        .assert_contains("increments")
        .assert_lacks("Compiling")
        .assert_lacks("cached pass");
    lacks_nix_and_crane(&repeated);

    let rerun = repo.call(&["test", "--rerun"]);

    rerun
        .assert_success()
        .assert_contains("Compiling leaf")
        .assert_contains("increments");
    lacks_nix_and_crane(&rerun);

    for args in [&["test", "-v"][..], &["test", "--workspace", "--verbose"]] {
        let verbose = repo.call(args);

        verbose
            .assert_success()
            .assert_contains("Running phase: ")
            .assert_contains("note: ")
            .assert_guarded()
            .assert_contains("cached pass");
        assert!(!verbose.built(""), "{}", verbose.all());
    }
}

#[test]
#[ignore = "needs a Nix daemon"]
fn a_verbose_build_prints_nixs_output() {
    let repo = Repo::new();

    repo.add_comment(unique_stamp());

    let outcome = repo.call(&["build", "-v"]);

    outcome.assert_success().assert_contains("installed ");

    for text in NIX_AND_CRANE {
        outcome.assert_contains(text);
    }
}

#[test]
#[ignore = "needs a Nix daemon"]
fn a_compile_error_is_printed_once_without_nixs_message() {
    let repo = Repo::new();

    repo.append(
        "crates/leaf/src/lib.rs",
        "\npub fn mistyped() -> u32 {\n    \"text\"\n}\n",
    );

    let outcome = repo.call(&["build"]);

    outcome
        .assert_failure()
        .assert_lacks("Cannot build")
        .assert_lacks("nix build failed");
    lacks_nix_and_crane(&outcome);
    assert_eq!(
        outcome.all().matches("mismatched types").count(),
        1,
        "{}",
        outcome.all()
    );
}

#[test]
#[ignore = "needs a Nix daemon"]
fn a_failure_after_cargo_prints_its_reason() {
    let repo = Repo::new();

    end_clippy_with(&repo, "echo 'the hook fails on purpose'; exit 1");
    repo.add_comment(unique_stamp());

    repo.call(&["clippy"])
        .assert_failure()
        .assert_contains("the hook fails on purpose")
        .assert_contains("Cannot build")
        .assert_contains("-v shows the whole output");
}

#[test]
#[ignore = "needs a Nix daemon"]
fn a_cached_clippy_prints_its_warnings_again() {
    let repo = Repo::new();

    repo.add_clippy_warning();

    for _ in 0..2 {
        repo.call(&["clippy", "-p", "leaf"])
            .assert_success()
            .assert_contains("unneeded `return` statement");
    }

    repo.call(&["clippy", "-p", "leaf"])
        .assert_lacks("Checking")
        .assert_lacks("cached pass");
}
