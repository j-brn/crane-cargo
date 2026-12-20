//! How `run` reads its arguments: cargo's and the program's, and the binary
//! the call builds.

use anyhow::{Result, bail};

use super::flag::{self, Class, Rejected};
use super::parsed::Parsed;
use crate::request::Subcommand;
use crate::workspace::Binary;

/// Splits the arguments of `run` into cargo's and the program's: the program's
/// start at the first positional argument, or after a literal `--`, which the
/// program receives only when it follows a positional argument, as with cargo.
///
/// Rejects what `run` reads differently from `build`: a cluster of short flags
/// other than `-vv`, a second package, and `-p` or `--bin` without a value,
/// with which cargo lists the choices.
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "unused until the command has a run subcommand")
)]
fn split_run(args: &[String]) -> Result<(&[String], &[String])> {
    let mut position = 0;
    let mut has_package = false;

    while let Some(token) = args.get(position) {
        if token == "--" {
            return Ok((&args[..position], &args[position + 1..]));
        }

        if token == "-" || !token.starts_with('-') {
            return Ok(args.split_at(position));
        }

        let (name, attached) = flag::split(Subcommand::Build, token);
        let is_cluster = !token.starts_with("--")
            && token.len() > 2
            && attached.is_none()
            && !token[1..].bytes().all(|byte| byte == b'v');
        let is_package = matches!(name, "-p" | "--package");
        let lacks_value = (is_package || name == "--bin")
            && attached.is_none()
            && args
                .get(position + 1)
                .is_none_or(|next| next.starts_with('-'));
        let reason = match (is_cluster, lacks_value, is_package && has_package) {
            (true, _, _) => Some("cargo run reads it as several short flags"),
            (_, true, _) => Some("without a value cargo run lists the choices"),
            (_, _, true) => Some("cargo run takes one package"),
            (false, false, false) => flag::run_rejection(name),
        };

        if let Some(reason) = reason {
            bail!(Rejected::new(name, reason));
        }

        has_package |= is_package;

        let takes_value = Class::from_flag(Subcommand::Build, name)?.takes_value();

        position += if takes_value && attached.is_none() {
            2
        } else {
            1
        };
    }

    Ok((args, &[]))
}

impl Parsed {
    /// Sorts the arguments of `run`, which builds as `build` does, and keeps
    /// the program's arguments out of the cargo arguments.
    ///
    /// # Errors
    ///
    /// Fails as [`Parsed::parse`] does for `build`, and with [`Rejected`] on a
    /// flag `run` does not take.
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "unused until the command has a run subcommand")
    )]
    pub(crate) fn parse_run(args: &[String]) -> Result<Self> {
        let (cargo_args, program_args) = split_run(args)?;
        let mut parsed = Self::parse(Subcommand::Build, cargo_args)?;

        parsed.program_args = program_args.to_vec();

        Ok(parsed)
    }

    /// Completes the arguments of `run` so that cargo builds `binary`: with
    /// `--bin` when the call names no binary, and with `-p` and its package
    /// when the call names no package.
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "unused until the command has a run subcommand")
    )]
    pub(crate) fn select_binary(&mut self, binary: &Binary) {
        if self.bins().is_empty() {
            self.cargo_args
                .extend(["--bin".to_owned(), binary.name.clone()]);
        }

        self.default_package(&binary.package);
    }
}

#[cfg(test)]
mod tests {
    use anyhow::Result;

    use super::Parsed;
    use crate::cargo_args::Rejected;
    use crate::workspace::Binary;

    fn run_call(list: &[&str]) -> Result<Parsed> {
        let args: Vec<String> = list.iter().map(|arg| (*arg).to_owned()).collect();

        Parsed::parse_run(&args)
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

    #[test]
    fn run_names_the_chosen_binary_and_its_package_unless_the_call_does() {
        let binary = Binary::fixture("app", "pkg", false);

        for (list, completed) in [
            (&[][..], &["--bin", "app", "-p", "pkg"][..]),
            (&["-p", "pkg", "--", "a"], &["-p", "pkg", "--bin", "app"]),
            (&["--bin", "app", "x"], &["--bin", "app", "-p", "pkg"]),
            (&["--bin=app", "-p", "pkg"], &["--bin=app", "-p", "pkg"]),
        ] {
            let mut parsed = run_call(list).expect("accepted");
            let program_args = parsed.program_args.clone();

            parsed.select_binary(&binary);

            assert_eq!(parsed.cargo_args, completed, "{list:?}");
            assert_eq!(parsed.program_args, program_args, "{list:?}");
        }
    }
}
