//! The guard's state between its steps, kept as a file in the state directory.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use anyhow::{Context, Result};
use cargo_metadata::PackageId;
use serde::{Deserialize, Serialize};

use crate::workspace::Member;

const STATE_FILE: &str = "state.json";
const MISSING: &str = "the guard's state is missing";

/// What record found and, once stamp has run, what stamp did.
#[derive(Debug, Default, Serialize, Deserialize)]
pub(crate) struct State {
    pub(crate) top: PathBuf,
    pub(crate) changed: BTreeSet<PathBuf>,
    pub(crate) new: BTreeSet<PathBuf>,
    pub(crate) deleted: BTreeSet<PathBuf>,
    pub(crate) symlinks: BTreeSet<PathBuf>,
    pub(crate) stamp: Option<Stamp>,
}

/// The packages stamp gave a current modification time, or the whole tree.
#[derive(Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Stamped {
    pub(crate) packages: BTreeSet<PackageId>,
    pub(crate) whole_tree: bool,
}

impl Stamped {
    /// Whether stamp gave the package `id` a current modification time.
    pub(crate) fn covers(&self, id: &PackageId) -> bool {
        self.whole_tree || self.packages.contains(id)
    }
}

/// The instant stamp used, the workspace it saw and what it stamped.
#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct Stamp {
    pub(crate) time: SystemTime,
    pub(crate) workspace_root: PathBuf,
    pub(crate) target_dir: PathBuf,
    pub(crate) members: Vec<Member>,
    pub(crate) stamped: Stamped,
}

impl State {
    /// Reads the state file in `state_dir`.
    ///
    /// # Errors
    ///
    /// Fails when the file is missing or malformed.
    pub(crate) fn read(state_dir: &Path) -> Result<Self> {
        let file = state_dir.join(STATE_FILE);
        let text =
            fs::read_to_string(&file).with_context(|| format!("{MISSING}: {}", file.display()))?;

        serde_json::from_str(&text)
            .with_context(|| format!("{MISSING}: {} is malformed", file.display()))
    }

    /// Writes the state file into `state_dir`, creating the directory when needed.
    ///
    /// # Errors
    ///
    /// Fails when the directory or the file cannot be written.
    pub(crate) fn write(&self, state_dir: &Path) -> Result<()> {
        fs::create_dir_all(state_dir)
            .with_context(|| format!("cannot create {}", state_dir.display()))?;
        let file = state_dir.join(STATE_FILE);
        let text =
            serde_json::to_string_pretty(self).context("cannot serialise the guard's state")?;

        fs::write(&file, text).with_context(|| format!("cannot write {}", file.display()))
    }

    /// The stamp section.
    ///
    /// # Errors
    ///
    /// Fails when stamp has not run.
    pub(crate) fn stamp_info(&self) -> Result<&Stamp> {
        self.stamp
            .as_ref()
            .with_context(|| format!("{MISSING}: stamp has not run"))
    }

    /// Every path that record listed as changed, new or deleted.
    pub(crate) fn recorded(&self) -> BTreeSet<PathBuf> {
        [&self.changed, &self.new, &self.deleted]
            .into_iter()
            .flatten()
            .cloned()
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_file_is_a_missing_state() {
        let dir = tempfile::tempdir().unwrap();
        let error = State::read(dir.path()).unwrap_err();

        assert!(format!("{error:#}").contains(MISSING));
    }

    #[test]
    fn write_then_read_round_trips() {
        let dir = tempfile::tempdir().unwrap();
        let state_dir = dir.path().join("nested/state");
        let mut state = State {
            top: "/src".into(),
            ..State::default()
        };
        state.changed.insert("/src/a".into());
        state.write(&state_dir).unwrap();
        let read = State::read(&state_dir).unwrap();

        assert_eq!(read.recorded(), state.recorded());
        assert!(read.stamp_info().is_err());
    }
}
