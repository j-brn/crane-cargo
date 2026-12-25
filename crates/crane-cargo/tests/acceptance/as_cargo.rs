//! Calls under the name `cargo` and calls handed over to the real cargo.

use std::env;
use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use tempfile::TempDir;

use crate::support::{
    BINARY, Repo, call_as_cargo_in, call_as_cargo_without_in, call_in, git, path_without,
    real_cargo, run_in,
};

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
#[ignore = "needs a Nix daemon"]
fn check_under_the_name_cargo_runs_through_crane() {
    let repo = Repo::new();

    call_as_cargo_in(
        &repo.workspace(),
        &["check", "--rerun"],
        Some(&real_cargo()),
    )
    .assert_success();
    call_as_cargo_in(&repo.workspace(), &["c", "-v"], Some(&real_cargo()))
        .assert_success()
        .assert_contains("cached pass");
    assert!(!repo.path("target").exists());
}

#[test]
#[ignore = "needs the dev shell"]
fn a_real_cargo_that_is_crane_cargo_itself_is_an_error() {
    let repo = Repo::unlocked();

    call_as_cargo_in(&repo.workspace(), &FORMAT_CHECK, Some(OsStr::new(BINARY)))
        .assert_failure()
        .assert_contains("CRANE_CARGO_REAL_CARGO names crane-cargo itself");
}

const LIB_WITHOUT_CRANE_CARGO: &str = "{ outputs = _: { lib = { }; }; }\n";

fn assert_handed_over_under_both_names(directory: &Path) {
    let real_cargo = real_cargo();
    let direct = run_in(directory, &mut Command::new(&real_cargo), &["build"]);

    assert_eq!(call_in(directory, &["build"]), direct);
    assert_eq!(
        call_as_cargo_in(directory, &["build"], Some(&real_cargo)),
        direct
    );
}

fn repository_with_flake(flake: Option<&str>) -> (TempDir, PathBuf) {
    let dir = tempfile::tempdir().expect("temporary directory");
    let sub = dir.path().join("sub");
    fs::create_dir(&sub).expect("create a directory");
    git(dir.path(), &["init", "--quiet"]);

    if let Some(text) = flake {
        fs::write(dir.path().join("flake.nix"), text).expect("write flake");
        git(dir.path(), &["add", "flake.nix"]);
    }

    (dir, sub)
}

#[test]
#[ignore = "needs the dev shell"]
fn a_known_subcommand_without_git_goes_to_the_real_cargo() {
    let dir = tempfile::tempdir().expect("temporary directory");

    assert_handed_over_under_both_names(dir.path());
}

#[test]
#[ignore = "needs the dev shell"]
fn a_known_subcommand_without_a_flake_goes_to_the_real_cargo() {
    let (_dir, sub) = repository_with_flake(None);

    assert_handed_over_under_both_names(&sub);
}

#[test]
#[ignore = "needs a Nix daemon"]
fn a_known_subcommand_in_a_flake_without_lib_goes_to_the_real_cargo() {
    let (_dir, sub) = repository_with_flake(Some("{ outputs = _: { }; }\n"));

    assert_handed_over_under_both_names(&sub);
}

#[test]
#[ignore = "needs a Nix daemon"]
fn a_known_subcommand_in_a_flake_without_crane_cargo_goes_to_the_real_cargo() {
    let (_dir, sub) = repository_with_flake(Some(LIB_WITHOUT_CRANE_CARGO));

    assert_handed_over_under_both_names(&sub);
}

#[test]
#[ignore = "needs a Nix daemon"]
fn a_known_subcommand_in_a_flake_with_crane_cargo_for_another_system_goes_to_the_real_cargo() {
    let (_dir, sub) = repository_with_flake(Some(
        "{ outputs = _: { lib.crane-cargo.no-such-system = { }; }; }\n",
    ));

    assert_handed_over_under_both_names(&sub);
}

#[test]
#[ignore = "needs a Nix daemon"]
fn looking_for_crane_cargo_writes_no_flake_lock() {
    let input = tempfile::tempdir().expect("temporary directory");
    let (dir, sub) = repository_with_flake(Some(&format!(
        "{{ inputs.other = {{ url = \"path:{}\"; flake = false; }};\n  \
         outputs = _: {{ lib = {{ }}; }}; }}\n",
        input.path().display()
    )));

    assert_handed_over_under_both_names(&sub);
    assert!(!dir.path().join("flake.lock").exists());
}

#[test]
#[ignore = "needs a Nix daemon"]
fn a_flake_that_does_not_evaluate_runs_the_real_cargo_with_one_warning() {
    let (_dir, sub) = repository_with_flake(Some("{ outputs = _: {\n"));
    let real_cargo = real_cargo();
    let direct = run_in(&sub, &mut Command::new(&real_cargo), &["build"]);

    for handed_over in [
        call_in(&sub, &["build"]),
        call_as_cargo_in(&sub, &["build"], Some(&real_cargo)),
    ] {
        let (warning, rest) = handed_over.split_first_stderr_line();

        assert!(
            warning.starts_with("warning: running the real cargo: the flake in "),
            "{warning}"
        );
        assert!(
            warning.contains("did not evaluate: syntax error"),
            "{warning}"
        );
        assert_eq!(rest, direct);
    }
}

#[test]
#[ignore = "needs a Nix daemon"]
fn json_messages_and_timings_reach_the_real_cargo_only_under_the_name_cargo() {
    let repo = Repo::new();
    let args = ["build", "--message-format=json", "--timings"];

    call_as_cargo_in(&repo.workspace(), &args, Some(&real_cargo()))
        .assert_success()
        .assert_contains("\"reason\":\"build-finished\"");
    assert!(
        repo.path("target/cargo-timings/cargo-timing.html")
            .is_file()
    );
    repo.call(&args)
        .assert_failure()
        .assert_contains("--message-format is not supported: crane sets cargo's message format");
}

#[test]
#[ignore = "needs the dev shell"]
fn a_rejected_flag_outside_a_project_goes_to_the_real_cargo_under_both_names() {
    let dir = tempfile::tempdir().expect("temporary directory");
    let real_cargo = real_cargo();
    let args = ["build", "--timings"];
    let direct = run_in(dir.path(), &mut Command::new(&real_cargo), &args);

    direct.assert_failure().assert_contains("Cargo.toml");
    assert_eq!(call_in(dir.path(), &args), direct);
    assert_eq!(
        call_as_cargo_without_in(dir.path(), &args, Some(&real_cargo), &["git"]),
        direct
    );
}

#[test]
#[ignore = "needs a Nix daemon"]
fn test_with_locked_stays_with_crane_cargo_under_the_name_cargo() {
    let repo = Repo::new();

    call_as_cargo_in(
        &repo.workspace(),
        &["test", "--rerun", "--locked"],
        Some(&real_cargo()),
    )
    .assert_success()
    .assert_contains("increments");
}

#[test]
#[ignore = "needs the dev shell"]
fn git_missing_from_the_path_is_an_error_not_a_hand_over() {
    let (_dir, sub) = repository_with_flake(Some(LIB_WITHOUT_CRANE_CARGO));
    let path = env::join_paths(path_without(&["git"])).expect("PATH entries join");

    run_in(&sub, Command::new(BINARY).env("PATH", path), &["build"])
        .assert_failure()
        .assert_contains("cannot run git");
}

#[test]
#[ignore = "needs a Nix daemon"]
fn a_plan_that_fails_to_evaluate_is_reported_not_handed_over() {
    let repo = Repo::new();
    let flake = repo.root().join("flake.nix");
    let text = fs::read_to_string(&flake).expect("read flake");
    let failing = text.replace(
        "inherit (workspace system) plan bases;",
        "inherit (workspace system) bases;\n          plan = throw \"the plan fails on purpose\";",
    );
    assert_ne!(failing, text, "the fixture flake no longer inherits plan");
    fs::write(&flake, failing).expect("write flake");

    repo.call(&["build"])
        .assert_failure()
        .assert_contains("the plan fails on purpose")
        .assert_lacks("did not evaluate");
}
