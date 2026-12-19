//! The precondition step: fails when an inherited artifact is too new for cargo's freshness check to be trusted.

use std::path::{Path, PathBuf};
use std::time::{Duration, UNIX_EPOCH};

use anyhow::{Context, Result, bail};
use walkdir::WalkDir;

use super::BASE_NONE_HINT;
use super::state::State;

// 2000-01-01T00:00:00Z. crane archives artifacts with modification time 1, so a newer one was
// touched after archiving.
const OLD_ARTIFACT_CUTOFF_SECS: u64 = 946_684_800;
const MAX_LISTED_OFFENDERS: usize = 10;

/// Fails when an inherited artifact is newer than the fixed cutoff, since cargo's freshness cannot be trusted then.
///
/// # Errors
///
/// Fails when the state file is missing or not stamped, the target directory is missing, or an
/// artifact is too new.
pub(crate) fn precondition(state_dir: &Path) -> Result<()> {
    let state = State::read(state_dir)?;
    let target_dir = &state.stamp_info()?.target_dir;

    if !target_dir.is_dir() {
        bail!(
            "the target directory {} does not exist",
            target_dir.display()
        );
    }

    let recent = recent_artifacts(target_dir)?;

    if recent.is_empty() {
        return Ok(());
    }

    let listed: Vec<String> = recent
        .iter()
        .take(MAX_LISTED_OFFENDERS)
        .map(|path| path.display().to_string())
        .collect();

    bail!(
        "the inherited artifacts are not older than the stamped sources, so cargo's freshness cannot be trusted; {} files are too new: {}; {BASE_NONE_HINT}",
        recent.len(),
        listed.join(", ")
    )
}

fn recent_artifacts(target_dir: &Path) -> Result<Vec<PathBuf>> {
    let cutoff = UNIX_EPOCH + Duration::from_secs(OLD_ARTIFACT_CUTOFF_SECS);
    let mut recent = Vec::new();

    for entry in WalkDir::new(target_dir).follow_links(true) {
        let entry = entry.with_context(|| format!("cannot walk {}", target_dir.display()))?;
        let name = entry.file_name().to_string_lossy();

        if !entry.file_type().is_file() || (name.starts_with(".cargo") && name.ends_with("lock")) {
            continue;
        }

        let modified = entry
            .metadata()
            .with_context(|| format!("cannot read the metadata of {}", entry.path().display()))?
            .modified()
            .with_context(|| {
                format!(
                    "cannot read the modification time of {}",
                    entry.path().display()
                )
            })?;

        if modified > cutoff {
            recent.push(entry.into_path());
        }
    }

    Ok(recent)
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::os::unix::fs::symlink;
    use std::time::SystemTime;

    use super::super::fixture::set_mtime;
    use super::super::state::{Stamp, Stamped};
    use super::*;

    fn stamped_state(target: &Path) -> State {
        State {
            stamp: Some(Stamp {
                time: SystemTime::now(),
                workspace_root: "/ws".into(),
                target_dir: target.to_path_buf(),
                members: Vec::new(),
                stamped: Stamped::default(),
            }),
            ..State::default()
        }
    }

    fn precondition_in(target: &Path) -> Result<()> {
        let state_dir = target.parent().unwrap().join("state");
        stamped_state(target).write(&state_dir)?;

        precondition(&state_dir)
    }

    fn setup() -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("target");
        fs::create_dir_all(&target).unwrap();

        (dir, target)
    }

    #[test]
    fn old_files_pass() {
        let (_dir, target) = setup();
        fs::write(target.join("a.o"), "x").unwrap();
        set_mtime(&target.join("a.o"), 1);

        precondition_in(&target).unwrap();
    }

    #[test]
    fn a_recent_file_fails() {
        let (_dir, target) = setup();
        fs::write(target.join("a.o"), "x").unwrap();
        let error = precondition_in(&target).unwrap_err();

        assert!(format!("{error:#}").contains("a.o"));
    }

    #[test]
    fn a_recent_cargo_lock_is_ignored() {
        let (_dir, target) = setup();
        fs::write(target.join(".cargo-lock"), "").unwrap();

        precondition_in(&target).unwrap();
    }

    #[test]
    fn a_symlink_to_a_recent_file_fails() {
        let (dir, target) = setup();
        let outside = dir.path().join("recent.txt");
        fs::write(&outside, "x").unwrap();
        symlink(&outside, target.join("link")).unwrap();

        assert!(precondition_in(&target).is_err());
    }

    #[test]
    fn a_missing_target_dir_fails() {
        let (dir, _target) = setup();

        assert!(precondition_in(&dir.path().join("absent")).is_err());
    }
}
