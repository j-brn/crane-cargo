//! The lines the guard writes to the build log.

use crate::terminal;

/// The start of every line of the guard.
pub(crate) const REPORT_PREFIX: &str = "crane-cargo guard: ";

/// Prints `text` as a line of the guard.
pub(crate) fn report(text: &str) {
    terminal::line(&format!("{REPORT_PREFIX}{text}"));
}
