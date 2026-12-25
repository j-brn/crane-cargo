//! A failed `nix build` and what is printed of it.

use std::error::Error;
use std::fmt::{self, Display, Formatter};

use crate::terminal;

/// A failed build, with what the call has not printed of it yet.
#[derive(Debug)]
pub(super) struct BuildFailure {
    /// The rest of cargo's output, followed by the messages of nix unless
    /// cargo's output explains the failure.
    pub(super) lines: Vec<String>,
    pub(super) explained_by_cargo: bool,
}

impl BuildFailure {
    fn print(&self) {
        for line in &self.lines {
            terminal::line(line);
        }
    }
}

impl Display for BuildFailure {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        formatter.write_str("nix build failed; -v shows the whole output")
    }
}

impl Error for BuildFailure {}

/// Prints `error`, the error that ends the call. Of a failed build that
/// cargo's output explains, only the rest of that output is printed.
pub(crate) fn print_error(error: &anyhow::Error) {
    let failure: Option<&BuildFailure> = error.downcast_ref();

    if let Some(failure) = failure {
        failure.print();
    }

    if !failure.is_some_and(|failure| failure.explained_by_cargo) {
        terminal::error(error);
    }
}

/// Prints what led to `error`, after which the call goes on, when it is a
/// failed build that cargo's output does not explain.
pub(crate) fn print_unexplained(error: &anyhow::Error) {
    if let Some(failure) = error.downcast_ref::<BuildFailure>()
        && !failure.explained_by_cargo
    {
        failure.print();
    }
}
