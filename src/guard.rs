//! The guard that runs inside the sandbox when a run inherits a workspace base.

use anyhow::{Result, bail};

/// Lists the paths that differ between the run's source and the base's source.
///
/// # Errors
///
/// Fails while the step is not implemented.
pub(crate) fn record() -> Result<()> {
    bail!("crane-cargo guard record is not implemented")
}

/// Gives the recorded paths a current modification time.
///
/// # Errors
///
/// Fails while the step is not implemented.
pub(crate) fn stamp() -> Result<()> {
    bail!("crane-cargo guard stamp is not implemented")
}

/// Fails when the inherited artifacts are not older than every stamped path.
///
/// # Errors
///
/// Fails while the step is not implemented.
pub(crate) fn precondition() -> Result<()> {
    bail!("crane-cargo guard precondition is not implemented")
}

/// Fails when cargo reported a unit as fresh although one of its inputs was recorded.
///
/// # Errors
///
/// Fails while the step is not implemented.
pub(crate) fn verify() -> Result<()> {
    bail!("crane-cargo guard verify is not implemented")
}
