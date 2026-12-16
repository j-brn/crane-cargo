//! Command-line definitions of `crane-cargo`.

use clap::Parser;

/// Runs cargo test, build and clippy through crane in the Nix sandbox.
#[derive(Parser, Debug)]
#[command(name = "crane-cargo", version, about)]
pub(crate) struct Cli {
    #[command(subcommand)]
    pub(crate) subcommand: Subcommand,
}

/// A subcommand of `crane-cargo`.
#[derive(clap::Subcommand, Debug)]
pub(crate) enum Subcommand {
    /// Run cargo nextest and the doctests through crane.
    Test,
    /// Build through crane and copy the binaries into the target directory.
    Build,
    /// Run cargo clippy through crane.
    Clippy,
    /// Run a step of the guard inside the sandbox.
    #[command(hide = true, subcommand)]
    Guard(GuardStep),
}

/// A step of the guard that runs inside the sandbox.
#[derive(clap::Subcommand, Debug)]
pub(crate) enum GuardStep {
    /// List the paths that differ between the run's source and the base's source.
    Record,
    /// Give the recorded paths a current modification time.
    Stamp,
    /// Fail when the inherited artifacts are not older than every stamped path.
    Precondition,
    /// Fail when cargo reported a unit as fresh although one of its inputs was recorded.
    Verify,
}

#[cfg(test)]
mod tests {
    use clap::CommandFactory;

    use super::Cli;

    #[test]
    fn definitions_are_consistent() {
        Cli::command().debug_assert();
    }
}
