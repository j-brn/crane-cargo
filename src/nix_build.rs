//! Running `nix build` and `nix log` and showing their output.

mod builds;
mod command;
mod event;
mod failure;
mod stored_log;

pub(crate) use command::{Mode, build_base, build_runs};
pub(crate) use failure::{print_error, print_unexplained};
pub(crate) use stored_log::replay;
