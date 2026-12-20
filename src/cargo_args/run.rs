//! How `run` reads its arguments: where the program's arguments start and
//! what `run` reads unlike `build`.

use std::iter;

use anyhow::{Result, bail};

use super::flag::Rejected;

/// The program's arguments when `token`, followed by `rest`, starts them: the
/// first positional argument with everything after it, or what follows a
/// literal `--`, which the program receives only when it follows a positional
/// argument, as with cargo.
pub(super) fn program_args(token: &str, rest: &[String]) -> Option<Vec<String>> {
    if token == "--" {
        return Some(rest.to_vec());
    }

    (token == "-" || !token.starts_with('-')).then(|| {
        iter::once(token)
            .chain(rest.iter().map(String::as_str))
            .map(str::to_owned)
            .collect()
    })
}

/// Rejects what `run` reads differently from `build`: a cluster of short
/// flags other than `-vv`, a second package, and `-p` or `--bin` without a
/// value, with which cargo lists the choices. `name` and `attached` are
/// `token` split into the flag and its attached value, `next` is the token
/// after it and `packages` are the packages the call named before it.
pub(super) fn reject_unlike_build(
    token: &str,
    name: &str,
    attached: Option<&str>,
    next: Option<&String>,
    packages: &[String],
) -> Result<()> {
    let is_cluster = !token.starts_with("--")
        && token.len() > 2
        && attached.is_none()
        && !token[1..].bytes().all(|byte| byte == b'v');
    let is_package = matches!(name, "-p" | "--package");
    let lacks_value = (is_package || name == "--bin")
        && attached.is_none()
        && next.is_none_or(|next| next.starts_with('-'));
    let is_second_package = is_package && !packages.is_empty();
    let reason = match (is_cluster, lacks_value, is_second_package) {
        (true, _, _) => "cargo run reads it as several short flags",
        (_, true, _) => "without a value cargo run lists the choices",
        (_, _, true) => "cargo run takes one package",
        (false, false, false) => return Ok(()),
    };

    bail!(Rejected::new(name, reason))
}

#[cfg(test)]
mod tests {
    use anyhow::Result;

    use crate::cargo_args::{Parsed, Rejected};
    use crate::request::Subcommand;

    fn run_call(list: &[&str]) -> Result<Parsed> {
        Parsed::of(Subcommand::Run, list)
    }

    #[test]
    fn run_rejects_examples_and_the_flags_it_lacks_or_the_sandbox_voids() {
        for flag in [
            "--example",
            "--lib",
            "--bins",
            "--examples",
            "--test",
            "--tests",
            "--bench",
            "--benches",
            "--all-targets",
            "--workspace",
            "--all",
            "--exclude",
            "--future-incompat-report",
            "--artifact-dir",
            "--message-format",
            "--config",
            "-Z",
            "--target",
            "--target-dir",
            "--unit-graph",
            "--timings",
            "-m",
            "--manifest-path",
        ] {
            for list in [&["-p", "app", flag, "v"][..], &[&format!("{flag}=v")]] {
                let error = run_call(list).expect_err("rejected");

                assert!(error.is::<Rejected>(), "{list:?}: {error}");
            }
        }
    }

    #[test]
    fn run_never_reads_a_flag_value_as_a_program_argument() {
        for flag in [
            "-p",
            "--package",
            "--bin",
            "-F",
            "--features",
            "-j",
            "--jobs",
            "--profile",
            "--color",
        ] {
            let parsed = run_call(&[flag, "v", "x"]).expect("accepted");

            assert_eq!(parsed.program_args, ["x"], "{flag}");
        }

        for flag in ["--all-features", "--no-default-features", "--keep-going"] {
            let parsed = run_call(&[flag, "x"]).expect("accepted");

            assert_eq!(parsed.program_args, ["x"], "{flag}");
        }
    }

    #[test]
    fn run_rejects_what_it_reads_unlike_build() {
        for list in [
            &["-p", "a", "--package=b"][..],
            &["-p"],
            &["-p", "--release"],
            &["--bin", "--release", "x"],
            &["-rp", "app"],
            &["-rj", "1", "x"],
            &["-qp", "foo"],
        ] {
            let error = run_call(list).expect_err("rejected");

            assert!(error.is::<Rejected>(), "{list:?}: {error}");
        }
    }

    #[test]
    fn run_keeps_the_program_arguments_out_of_the_cargo_arguments() {
        for (list, cargo, program) in [
            (
                &["-p", "app", "--", "a", "b"][..],
                &["-p", "app"][..],
                &["a", "b"][..],
            ),
            (&["-p", "app", "a", "b"], &["-p", "app"], &["a", "b"]),
            (
                &["-j", "2", "x", "-p", "y"],
                &["-j", "2"],
                &["x", "-p", "y"],
            ),
            (
                &["-Fa", "--jobs=2", "-", "x"],
                &["-Fa", "--jobs=2"],
                &["-", "x"],
            ),
            (&["--", "--", "a"], &[], &["--", "a"]),
            (&["foo", "--"], &[], &["foo", "--"]),
            (&["--", "foo", "--"], &[], &["foo", "--"]),
            (&["--"], &[], &[]),
            (&["--release", "--bin", "app"], &["--bin", "app"], &[]),
            (&["-vv", "x"], &["-vv"], &["x"]),
            (&["-j2", "x"], &["-j2"], &["x"]),
            (&["-pfoo", "x"], &["-pfoo"], &["x"]),
        ] {
            let parsed = run_call(list).expect("accepted");

            assert_eq!(parsed.cargo_args, cargo, "{list:?}");
            assert_eq!(parsed.program_args, program, "{list:?}");
        }
    }

    #[test]
    fn a_separator_after_the_first_program_argument_reaches_the_program() {
        let parsed = run_call(&["foo", "--", "a"]).expect("accepted");

        assert!(parsed.cargo_args.is_empty());
        assert_eq!(parsed.program_args, ["foo", "--", "a"]);
    }

    #[test]
    fn run_exposes_the_packages_and_binaries_it_names() {
        let parsed = run_call(&["-p", "a", "--bin", "x", "--bin=y", "z"]).expect("accepted");

        assert_eq!(parsed.packages(), ["a"]);
        assert_eq!(parsed.bins(), ["x", "y"]);
        assert_eq!(parsed.program_args, ["z"]);
    }
}
