//! Calls under the name `cargo` and calls handed over to the real cargo.

use std::ffi::OsStr;
use std::process::Command;

use crate::support::{BINARY, Repo, call_as_cargo_in, call_in, real_cargo, run_in};

const FORMAT_CHECK: [&str; 2] = ["fmt", "--check"];
const METADATA: [&str; 5] = [
    "metadata",
    "--format-version",
    "1",
    "--no-deps",
    "--offline",
];

#[test]
#[ignore = "needs the dev shell"]
fn fmt_reaches_the_real_cargo_with_its_status_and_output() {
    let repo = Repo::unlocked();
    repo.append("crates/leaf/src/lib.rs", "\nfn  badly ( ) { }\n");
    let real_cargo = real_cargo();
    let direct = run_in(
        &repo.workspace(),
        &mut Command::new(&real_cargo),
        &FORMAT_CHECK,
    );

    direct.assert_failure().assert_contains("badly");
    assert_eq!(
        call_as_cargo_in(&repo.workspace(), &FORMAT_CHECK, Some(&real_cargo)),
        direct
    );
    assert_eq!(call_in(&repo.workspace(), &FORMAT_CHECK), direct);
}

#[test]
#[ignore = "needs the dev shell"]
fn metadata_reaches_the_real_cargo_with_its_status_and_output() {
    let repo = Repo::unlocked();
    let real_cargo = real_cargo();
    let direct = run_in(&repo.workspace(), &mut Command::new(&real_cargo), &METADATA);

    direct
        .assert_success()
        .assert_contains("\"workspace_root\"");
    assert_eq!(
        call_as_cargo_in(&repo.workspace(), &METADATA, Some(&real_cargo)),
        direct
    );
    assert_eq!(call_in(&repo.workspace(), &METADATA), direct);
}

#[test]
#[ignore = "needs the dev shell"]
fn version_is_the_real_cargos_only_under_the_name_cargo() {
    let repo = Repo::unlocked();
    let real_cargo = real_cargo();
    let direct = run_in(
        &repo.workspace(),
        &mut Command::new(&real_cargo),
        &["--version"],
    );

    direct.assert_success().assert_lacks("crane-cargo");
    assert_eq!(
        call_as_cargo_in(&repo.workspace(), &["--version"], Some(&real_cargo)),
        direct
    );
    call_in(&repo.workspace(), &["--version"])
        .assert_success()
        .assert_contains(&format!("crane-cargo {}", env!("CARGO_PKG_VERSION")));
}

#[test]
#[ignore = "needs the dev shell"]
fn guard_runs_under_the_name_cargo_without_the_real_cargo() {
    let repo = Repo::unlocked();
    let state = tempfile::tempdir().expect("temporary directory");
    let workspace = repo.workspace();
    let source = workspace.to_str().expect("UTF-8 path");
    let state_dir = state.path().to_str().expect("UTF-8 path");

    call_as_cargo_in(
        &workspace,
        &[
            "guard",
            "record",
            "--source",
            source,
            "--base-source",
            source,
            "--state",
            state_dir,
        ],
        None,
    )
    .assert_success()
    .assert_contains("crane-cargo guard: recorded 0 changed");
    assert!(state.path().join("state.json").is_file());
}

#[test]
#[ignore = "needs the dev shell"]
fn without_the_real_cargo_the_name_cargo_is_an_error_naming_the_variable() {
    let repo = Repo::unlocked();

    for args in [&["test"][..], &FORMAT_CHECK] {
        call_as_cargo_in(&repo.workspace(), args, None)
            .assert_failure()
            .assert_contains("CRANE_CARGO_REAL_CARGO");
    }
}

#[test]
#[ignore = "needs a Nix daemon"]
fn test_under_the_name_cargo_passes_with_no_other_cargo_on_the_path() {
    let repo = Repo::new();

    call_as_cargo_in(&repo.workspace(), &["test", "--rerun"], Some(&real_cargo()))
        .assert_success()
        .assert_contains("increments");
}

#[test]
#[ignore = "needs the dev shell"]
fn a_real_cargo_that_is_crane_cargo_itself_is_an_error() {
    let repo = Repo::unlocked();

    call_as_cargo_in(&repo.workspace(), &FORMAT_CHECK, Some(OsStr::new(BINARY)))
        .assert_failure()
        .assert_contains("CRANE_CARGO_REAL_CARGO names crane-cargo itself");
}
