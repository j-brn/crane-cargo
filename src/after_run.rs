//! What a call does once its runs are built, and where the reports go.

use std::path::Path;
use std::process::Command;

use anyhow::{Result, bail};

use crate::derivation::Derivation;
use crate::install::{self, Installed};
use crate::nix::{self, Mode, OutLink, Plan};
use crate::real_cargo;
use crate::request::Subcommand;
use crate::run_lock;
use crate::terminal::printable;
use crate::workspace::Binary;

const DOC_DIR: &str = "doc";
const DOC_SOURCE: &str = "share/doc";
const LLVM_COV_DIR: &str = "llvm-cov";
const LLVM_COV_SUMMARY: &str = "summary.txt";
const TARPAULIN_DIR: &str = "tarpaulin";

/// What a call does with its runs once they are built.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AfterRun {
    /// Report a cached pass instead of running again.
    CachedPass,
    /// Copy the binaries into the profile directory of the target directory.
    Binaries,
    /// Copy the binaries as `Binaries` does, then start the program.
    Program,
    /// Replace `to` in the target directory with a copy of `from` in the
    /// output, or of the whole output when `from` is `None`, and print the
    /// file `print` of the copy if there is one.
    Directory {
        from: Option<&'static str>,
        to: &'static str,
        print: Option<&'static str>,
    },
}

impl AfterRun {
    /// What the call does once the runs of `subcommand` are built.
    pub(crate) fn of(subcommand: Subcommand) -> Self {
        match subcommand {
            Subcommand::Test | Subcommand::Clippy | Subcommand::Check => Self::CachedPass,
            Subcommand::Build => Self::Binaries,
            Subcommand::Run => Self::Program,
            Subcommand::Doc => Self::Directory {
                from: Some(DOC_SOURCE),
                to: DOC_DIR,
                print: None,
            },
            Subcommand::LlvmCov => Self::Directory {
                from: None,
                to: LLVM_COV_DIR,
                print: Some(LLVM_COV_SUMMARY),
            },
            Subcommand::Tarpaulin => Self::Directory {
                from: None,
                to: TARPAULIN_DIR,
                print: None,
            },
        }
    }
}

/// The directory in the target directory that `llvm-cov` fills, with its reports.
pub(crate) fn llvm_cov_reports() -> String {
    format!("{LLVM_COV_DIR}: lcov.info, html/ and {LLVM_COV_SUMMARY}")
}

/// The directory in the target directory that `tarpaulin` fills, with its reports.
pub(crate) fn tarpaulin_reports() -> String {
    format!("{TARPAULIN_DIR}: cobertura.xml and tarpaulin-report.html")
}

/// Reports a cached pass when every run of `plan` has valid outputs and
/// `rerun` is off, and builds the runs that need it otherwise.
///
/// # Errors
///
/// Fails when the run lock or a build fails.
pub(crate) fn run_cached(rerun: bool, plan: &Plan) -> Result<()> {
    if !rerun && plan.runs.iter().all(Derivation::outputs_valid) {
        println!("cached pass");

        return Ok(());
    }

    // Testing again under the lock lets a call that waited for another call
    // of the same run report its output instead of building it without a log.
    // The answer must be current: `nix build --rebuild` fails on an output the
    // store has collected.
    let _locks = run_lock::lock(&plan.runs)?;
    let (valid, missing): (Vec<Derivation>, Vec<Derivation>) = plan
        .runs
        .iter()
        .cloned()
        .partition(Derivation::outputs_valid_now);

    if missing.is_empty() && !rerun {
        println!("cached pass");

        return Ok(());
    }

    if rerun && !valid.is_empty() {
        nix::build(&valid, Mode::Rebuild, &OutLink::None)?;
    }
    if !missing.is_empty() {
        nix::build(&missing, Mode::Build, &OutLink::None)?;
    }

    Ok(())
}

fn install_binaries(target: &Path, plan: &Plan) -> Result<Vec<Installed>> {
    let mut installed = Vec::new();

    for output in nix::build(&plan.runs, Mode::Build, &OutLink::None)? {
        installed.extend(install::binaries(&output, &plan.profile_dir, target)?);
    }

    Ok(installed)
}

/// Builds the runs of `plan`, copies their binaries into the target directory
/// and prints where each one went.
///
/// # Errors
///
/// Fails when a build or a copy fails.
pub(crate) fn print_installed_binaries(target: &Path, plan: &Plan) -> Result<()> {
    for installed in install_binaries(target, plan)? {
        println!(
            "installed {}",
            printable(&installed.path.display().to_string())
        );
    }

    Ok(())
}

/// Builds the runs of `plan`, copies their binaries into the target directory
/// and returns the command that starts `binary` with `program_args`.
///
/// # Errors
///
/// Fails when a build or a copy fails, or the real cargo cannot be found.
pub(crate) fn program(
    target: &Path,
    binary: &Binary,
    program_args: &[String],
    plan: &Plan,
) -> Result<Command> {
    let installed = install_binaries(target, plan)?;
    let mut program = Command::new(install::binary(&installed, &binary.name)?);

    program
        .args(program_args)
        .envs(binary.environment(&real_cargo::path()?));

    Ok(program)
}

/// Builds the single run of `plan`, replaces `to` in the target directory with
/// a copy of `from` in its output, and prints where it went, followed by the
/// file `print` of the copy if there is one.
///
/// # Errors
///
/// Fails when the plan does not have exactly one run, or a build or a copy
/// fails.
pub(crate) fn install_directory(
    target: &Path,
    plan: &Plan,
    from: Option<&str>,
    to: &str,
    print: Option<&str>,
) -> Result<()> {
    let outputs = nix::build(&plan.runs, Mode::Build, &OutLink::None)?;
    let [output] = outputs.as_slice() else {
        bail!("the plan has {} runs, expected one", outputs.len());
    };
    let installed = install::directory(output, from, to, target)?;

    println!("installed {}", printable(&installed.display().to_string()));

    if let Some(file) = print {
        for line in install::read(&installed, file)?.lines() {
            println!("{}", printable(line));
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{AfterRun, llvm_cov_reports, tarpaulin_reports};
    use crate::request::Subcommand;

    #[test]
    fn each_subcommand_knows_what_follows_its_run() {
        assert_eq!(AfterRun::of(Subcommand::Test), AfterRun::CachedPass);
        assert_eq!(AfterRun::of(Subcommand::Build), AfterRun::Binaries);
        assert_eq!(AfterRun::of(Subcommand::Run), AfterRun::Program);
        assert_eq!(
            AfterRun::of(Subcommand::Doc),
            AfterRun::Directory {
                from: Some("share/doc"),
                to: "doc",
                print: None
            }
        );
        assert_eq!(AfterRun::of(Subcommand::Clippy), AfterRun::CachedPass);
        assert_eq!(AfterRun::of(Subcommand::Check), AfterRun::CachedPass);
        assert_eq!(
            AfterRun::of(Subcommand::LlvmCov),
            AfterRun::Directory {
                from: None,
                to: "llvm-cov",
                print: Some("summary.txt")
            }
        );
        assert_eq!(
            AfterRun::of(Subcommand::Tarpaulin),
            AfterRun::Directory {
                from: None,
                to: "tarpaulin",
                print: None
            }
        );
    }

    #[test]
    fn reports_name_the_directories_and_files() {
        assert_eq!(
            llvm_cov_reports(),
            "llvm-cov: lcov.info, html/ and summary.txt"
        );
        assert_eq!(
            tarpaulin_reports(),
            "tarpaulin: cobertura.xml and tarpaulin-report.html"
        );
    }
}
