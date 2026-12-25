//! What a call does once its runs are built, and where the reports go.

use std::path::Path;
use std::process::Command;

use anyhow::{Result, bail};

use crate::derivation::Derivation;
use crate::install::{self, Installed};
use crate::nix::Plan;
use crate::nix_build::{self, Mode};
use crate::real_cargo;
use crate::request::Subcommand;
use crate::run_lock;
use crate::terminal::{self, printable};
use crate::workspace::Binary;

const DOC_DIR: &str = "doc";
const DOC_SOURCE: &str = "share/doc";
const LLVM_COV_DIR: &str = "llvm-cov";
const LLVM_COV_SUMMARY: &str = "summary.txt";
const TARPAULIN_DIR: &str = "tarpaulin";

/// What a call does with its runs once they are built.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AfterRun {
    /// Show the stored output of a cached pass instead of running again.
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

/// Shows the stored output of the runs of `plan` when all of them have valid
/// outputs and `rerun` is off, and builds the runs that need it otherwise.
///
/// # Errors
///
/// Fails when the run lock or a build fails.
pub(crate) fn run_cached(rerun: bool, plan: &Plan) -> Result<()> {
    if !rerun && plan.runs.iter().all(Derivation::outputs_valid) {
        print_cached_pass(nix_build::replay(&plan.runs));

        return Ok(());
    }

    let _locks = run_lock::lock(&plan.runs)?;

    if !rerun {
        print_cached_pass(nix_build::build_runs(&plan.runs, Mode::Build)?.cached_pass);

        return Ok(());
    }

    // The answer must be current: `nix build --rebuild` fails on an output the
    // store has collected.
    let (valid, missing): (Vec<Derivation>, Vec<Derivation>) = plan
        .runs
        .iter()
        .cloned()
        .partition(Derivation::outputs_valid_now);

    if !valid.is_empty() {
        nix_build::build_runs(&valid, Mode::Rebuild)?;
    }
    if !missing.is_empty() {
        nix_build::build_runs(&missing, Mode::Build)?;
    }

    Ok(())
}

fn print_cached_pass(cached_pass: bool) {
    if cached_pass {
        terminal::print("cached pass");
    }
}

fn build_and_install(target: &Path, plan: &Plan) -> Result<Vec<Installed>> {
    let mut installed = Vec::new();

    for output in nix_build::build_runs(&plan.runs, Mode::Build)?.outputs {
        installed.extend(install::binaries(&output, &plan.profile_dir, target)?);
    }

    Ok(installed)
}

fn print_installed(path: &Path) {
    terminal::print(&format!(
        "installed {}",
        printable(&path.display().to_string())
    ));
}

/// Builds the runs of `plan`, copies their binaries into the target directory
/// and with `-v` prints where each one went.
///
/// # Errors
///
/// Fails when a build or a copy fails.
pub(crate) fn install_binaries(target: &Path, plan: &Plan) -> Result<()> {
    for installed in build_and_install(target, plan)? {
        if terminal::verbose() {
            print_installed(&installed.path);
        }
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
    let installed = build_and_install(target, plan)?;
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
    let outputs = nix_build::build_runs(&plan.runs, Mode::Build)?.outputs;
    let [output] = outputs.as_slice() else {
        bail!("the plan has {} runs, expected one", outputs.len());
    };
    let installed = install::directory(output, from, to, target)?;

    print_installed(&installed);

    if let Some(file) = print {
        for line in install::read(&installed, file)?.lines() {
            terminal::print(&printable(line));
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
