//! The real cargo: how this program was invoked, where the real cargo is, and
//! which calls are handed over to it.

use std::env;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result, bail};

use crate::process;

const VARIABLE: &str = "CRANE_CARGO_REAL_CARGO";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Invoked {
    CraneCargo,
    Cargo,
}

impl Invoked {
    fn current() -> Self {
        Self::from_program(env::args_os().next().as_deref())
    }

    fn from_program(program: Option<&OsStr>) -> Self {
        match program.and_then(|program| Path::new(program).file_name()) {
            Some(name) if name == "cargo" => Self::Cargo,
            _ => Self::CraneCargo,
        }
    }
}

/// Why a call might be handed over to the real cargo.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Reason {
    /// The first argument names no subcommand of this program.
    UnknownSubcommand,
    /// No argument, a first argument that is a flag, or `help`.
    TopLevel,
    /// The working directory is in no crane-cargo project: no git work tree,
    /// no `flake.nix` up to its top level, or a flake that offers no
    /// crane-cargo for this system, offers only other Cargo workspaces or does
    /// not evaluate.
    NotAProject,
    /// A cargo argument this program rejects, such as a flag with no effect
    /// outside the sandbox.
    RejectedArguments,
}

fn goes_to_real_cargo(invoked: Invoked, reason: Reason) -> bool {
    match (reason, invoked) {
        (Reason::UnknownSubcommand | Reason::NotAProject, _)
        | (Reason::TopLevel | Reason::RejectedArguments, Invoked::Cargo) => true,
        (Reason::TopLevel | Reason::RejectedArguments, Invoked::CraneCargo) => false,
    }
}

/// Replaces this process with the real cargo, given this program's arguments,
/// when the name this program was invoked under and `reason` call for it.
///
/// # Errors
///
/// Returns only when the call goes to the real cargo and the real cargo is
/// unknown or cannot start.
pub(crate) fn hand_over(reason: Reason) -> Result<()> {
    if !goes_to_real_cargo(Invoked::current(), reason) {
        return Ok(());
    }

    process::replace(Command::new(path()?).args(env::args_os().skip(1)))
}

/// The real cargo: `CRANE_CARGO_REAL_CARGO` when set, else the first `cargo`
/// on `PATH` that is not this program, by its absolute path, or the bare name
/// `cargo` when there is none.
///
/// # Errors
///
/// Fails when this program was invoked as `cargo` and the variable is unset,
/// since `cargo` on `PATH` may be this program, and when the variable is not
/// an absolute path or names this program.
pub(crate) fn path() -> Result<PathBuf> {
    let itself = env::current_exe()
        .and_then(fs::canonicalize)
        .context("cannot find the path of crane-cargo")?;

    path_for(
        Invoked::current(),
        env::var_os(VARIABLE),
        env::var_os("PATH").as_deref(),
        &itself,
    )
}

fn path_for(
    invoked: Invoked,
    variable: Option<OsString>,
    search: Option<&OsStr>,
    itself: &Path,
) -> Result<PathBuf> {
    let Some(value) = variable else {
        return match invoked {
            Invoked::CraneCargo => Ok(search
                .and_then(|search| on_path(search, itself))
                .unwrap_or_else(|| "cargo".into())),
            Invoked::Cargo => {
                bail!("crane-cargo runs as cargo and needs {VARIABLE} to name the real cargo")
            }
        };
    };
    let path = PathBuf::from(value);

    if !path.is_absolute() {
        bail!("{VARIABLE} must name the real cargo by an absolute path");
    }

    if is_itself(&path, itself) {
        bail!("{VARIABLE} names crane-cargo itself, not the real cargo");
    }

    Ok(path)
}

/// The first executable file `cargo` in the absolute directories of `search`,
/// a `PATH` value, that is not `itself`.
fn on_path(search: &OsStr, itself: &Path) -> Option<PathBuf> {
    env::split_paths(search)
        .filter(|directory| directory.is_absolute())
        .map(|directory| directory.join("cargo"))
        .find(|cargo| {
            fs::metadata(cargo)
                .is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
                && !is_itself(cargo, itself)
        })
}

fn is_itself(path: &Path, itself: &Path) -> bool {
    fs::canonicalize(path).is_ok_and(|real| real == itself)
}

#[cfg(test)]
mod tests {
    use std::env;
    use std::ffi::OsStr;
    use std::fs::{self, Permissions};
    use std::os::unix::fs::{PermissionsExt, symlink};
    use std::path::{Path, PathBuf};

    use super::{Invoked, Reason, VARIABLE, goes_to_real_cargo, path_for};

    fn itself() -> PathBuf {
        env::current_exe()
            .and_then(fs::canonicalize)
            .expect("the test binary has a path")
    }

    fn error(invoked: Invoked, variable: Option<&str>) -> String {
        path_for(invoked, variable.map(Into::into), None, &itself())
            .expect_err("no real cargo")
            .to_string()
    }

    #[test]
    fn an_unknown_subcommand_goes_to_the_real_cargo_under_both_names() {
        assert!(goes_to_real_cargo(
            Invoked::CraneCargo,
            Reason::UnknownSubcommand
        ));
        assert!(goes_to_real_cargo(
            Invoked::Cargo,
            Reason::UnknownSubcommand
        ));
    }

    #[test]
    fn a_call_outside_a_crane_cargo_project_goes_to_the_real_cargo_as_crane_cargo() {
        assert!(goes_to_real_cargo(Invoked::CraneCargo, Reason::NotAProject));
    }

    #[test]
    fn a_call_outside_a_crane_cargo_project_goes_to_the_real_cargo_as_cargo() {
        assert!(goes_to_real_cargo(Invoked::Cargo, Reason::NotAProject));
    }

    #[test]
    fn the_top_level_goes_to_the_real_cargo_only_as_cargo() {
        assert!(!goes_to_real_cargo(Invoked::CraneCargo, Reason::TopLevel));
        assert!(goes_to_real_cargo(Invoked::Cargo, Reason::TopLevel));
    }

    #[test]
    fn rejected_arguments_stay_an_error_as_crane_cargo() {
        assert!(!goes_to_real_cargo(
            Invoked::CraneCargo,
            Reason::RejectedArguments
        ));
    }

    #[test]
    fn rejected_arguments_go_to_the_real_cargo_as_cargo() {
        assert!(goes_to_real_cargo(
            Invoked::Cargo,
            Reason::RejectedArguments
        ));
    }

    #[test]
    fn the_file_name_of_the_program_tells_how_it_was_invoked() {
        for (program, invoked) in [
            (Some("cargo"), Invoked::Cargo),
            (Some("/run/bin/cargo"), Invoked::Cargo),
            (Some("crane-cargo"), Invoked::CraneCargo),
            (
                Some("/nix/store/x-crane-cargo/bin/crane-cargo"),
                Invoked::CraneCargo,
            ),
            (Some("/cargo/crane-cargo"), Invoked::CraneCargo),
            (Some("cargo-clippy"), Invoked::CraneCargo),
            (None, Invoked::CraneCargo),
        ] {
            assert_eq!(
                Invoked::from_program(program.map(OsStr::new)),
                invoked,
                "{program:?}"
            );
        }
    }

    #[test]
    fn the_variable_names_the_real_cargo_under_both_names() {
        for invoked in [Invoked::CraneCargo, Invoked::Cargo] {
            assert_eq!(
                path_for(invoked, Some("/real/cargo".into()), None, &itself()).expect("a path"),
                Path::new("/real/cargo")
            );
        }
    }

    #[test]
    fn without_the_variable_crane_cargo_takes_the_first_other_cargo_on_the_path() {
        let root = tempfile::tempdir().expect("temporary directory");
        let [link, plain, real] = ["link", "plain", "real"].map(|name| root.path().join(name));

        for directory in [&link, &plain, &real] {
            fs::create_dir(directory).expect("create directory");
        }

        symlink(itself(), link.join("cargo")).expect("create link");
        fs::write(plain.join("cargo"), "").expect("write file");
        fs::write(real.join("cargo"), "").expect("write file");
        fs::set_permissions(real.join("cargo"), Permissions::from_mode(0o755))
            .expect("make executable");

        let search = env::join_paths([
            Path::new("relative"),
            link.as_path(),
            plain.as_path(),
            real.as_path(),
        ])
        .expect("a search path");

        assert_eq!(
            path_for(Invoked::CraneCargo, None, Some(&search), &itself()).expect("a path"),
            real.join("cargo")
        );

        let search = env::join_paths([&link, &plain]).expect("a search path");

        for search in [Some(search.as_os_str()), None] {
            assert_eq!(
                path_for(Invoked::CraneCargo, None, search, &itself()).expect("a path"),
                Path::new("cargo")
            );
        }
    }

    #[test]
    fn without_the_variable_cargo_names_it_in_an_error() {
        let message = error(Invoked::Cargo, None);

        assert!(message.contains(VARIABLE), "{message}");
    }

    #[test]
    fn a_relative_variable_is_an_error_naming_it() {
        let message = error(Invoked::Cargo, Some("cargo"));

        assert!(message.contains(VARIABLE), "{message}");
    }

    #[test]
    fn an_empty_variable_is_an_error_naming_it() {
        let message = error(Invoked::CraneCargo, Some(""));

        assert!(message.contains(VARIABLE), "{message}");
    }

    #[test]
    fn a_variable_naming_this_program_is_an_error_naming_it() {
        let links = tempfile::tempdir().expect("temporary directory");
        let link = links.path().join("cargo");
        symlink(itself(), &link).expect("create link");

        for variable in [itself(), link] {
            let message = error(Invoked::Cargo, variable.to_str());

            assert!(message.contains(VARIABLE), "{message}");
            assert!(message.contains("itself"), "{message}");
        }
    }
}
