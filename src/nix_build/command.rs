//! The `nix build` commands of a call and how their output is shown.

use std::fs;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::slice;

use anyhow::{Context, Result};

use super::builds::{Builds, Shown};
use super::stored_log::replay;
use crate::derivation::Derivation;
use crate::process;
use crate::terminal;

/// Whether a build uses the existing output or compares a rebuild with it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mode {
    Build,
    Rebuild,
}

/// The runs of a call once they are in the store.
pub(crate) struct BuiltRuns {
    pub(crate) outputs: Vec<PathBuf>,
    /// Whether no run was built and [`replay`] asks to name the result a cached
    /// pass.
    pub(crate) cached_pass: bool,
}

/// Builds `runs` and shows the output of cargo, or with `-v` the whole output.
/// The stored output of a run that is not built is shown after the build.
///
/// # Errors
///
/// Fails when nix cannot start or a build fails, then with a `BuildFailure`
/// unless the whole output was shown.
pub(crate) fn build_runs(runs: &[Derivation], mode: Mode) -> Result<BuiltRuns> {
    let mut command = build_command(runs, mode);

    command.arg("--no-link");

    let (outputs, not_built) = if terminal::verbose() {
        let not_built = match mode {
            Mode::Build => runs
                .iter()
                .filter(|run| run.outputs_valid_now())
                .cloned()
                .collect(),
            Mode::Rebuild => Vec::new(),
        };

        (process::stdout_live(&mut command)?, not_built)
    } else {
        build(&mut command, Builds::new(runs))?
    };

    Ok(BuiltRuns {
        outputs: process::text(&outputs).lines().map(PathBuf::from).collect(),
        cached_pass: replay(&not_built) && not_built.len() == runs.len(),
    })
}

/// Builds the base `derivation` and leaves `link` to its output. Of the output
/// only the crates being compiled are shown, or with `-v` the whole output.
///
/// # Errors
///
/// Fails when the directory of the link cannot be created, nix cannot start or
/// a build fails, then with a `BuildFailure` unless the whole output was shown.
pub(crate) fn build_base(derivation: &Derivation, link: &Path) -> Result<()> {
    if let Some(parent) = link.parent() {
        fs::create_dir_all(parent)
            .with_context(|| format!("cannot create {}", parent.display()))?;
    }

    let derivations = slice::from_ref(derivation);
    let mut command = build_command(derivations, Mode::Build);

    command.arg("--out-link").arg(link);

    if terminal::verbose() {
        process::stdout_live(&mut command).map(drop)
    } else {
        build(&mut command, Builds::new(&[])).map(drop)
    }
}

fn build_command(derivations: &[Derivation], mode: Mode) -> Command {
    let mut command = Command::new("nix");

    command.args(["build", "--print-out-paths"]);

    if terminal::verbose() {
        command.arg("-L");
    } else {
        command.args(["--log-format", "internal-json"]);
    }

    match mode {
        Mode::Build => {}
        Mode::Rebuild => {
            command.arg("--rebuild");
        }
    }

    command.args(derivations.iter().map(Derivation::installable));

    command
}

// The paths on standard output fit into the pipe, so they can wait there until
// standard error is closed.
fn build(command: &mut Command, mut builds: Builds) -> Result<(Vec<u8>, Vec<Derivation>)> {
    let mut nix = command
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .context("cannot run nix")?;
    let stderr = nix.stderr.take().expect("standard error is piped");

    for line in BufReader::new(stderr).split(b'\n') {
        let line = line.context("cannot read the output of nix build")?;

        for shown in builds.read(&String::from_utf8_lossy(&line)) {
            show(shown);
        }
    }

    let output = nix.wait_with_output().context("cannot wait for nix")?;

    if !output.status.success() {
        return Err(builds.failed().into());
    }

    let (rest, not_built) = builds.succeeded();

    for shown in rest {
        show(shown);
    }

    Ok((output.stdout, not_built))
}

fn show(shown: Shown) {
    match shown {
        Shown::Line(line) => terminal::line(&line),
        Shown::Building(name) => terminal::status("Building", &name),
        Shown::Waiting(name) => terminal::waiting_for_build(&name),
        Shown::NoCargoOutput(name) => {
            terminal::warning(&format!(
                "found no cargo output in the build of {name}; -v shows the whole output"
            ));
        }
    }
}
