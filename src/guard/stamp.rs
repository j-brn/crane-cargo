//! The stamp and precondition steps: make cargo see changed sources as newer than the inherited artifacts.

use std::collections::BTreeSet;
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, bail};
use cargo_metadata::PackageId;
use serde::{Deserialize, Serialize};
use walkdir::WalkDir;

use super::normalize;
use super::state::{Stamp, State};
use crate::workspace::{self, Member, Workspace};

// 2000-01-01T00:00:00Z. crane archives artifacts with modification time 1, so a newer one was
// touched after archiving.
const OLD_ARTIFACT_CUTOFF_SECS: u64 = 946_684_800;
const MAX_LISTED_OFFENDERS: usize = 10;

/// The packages stamp gave a current modification time, or the whole tree.
#[derive(Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Stamped {
    pub(crate) packages: BTreeSet<PackageId>,
    pub(crate) whole_tree: bool,
}

impl Stamped {
    fn decide(state: &State, members: &[Member]) -> Self {
        let mut stamped = Self::default();

        if !state.symlinks.is_empty() {
            stamped.whole_tree = true;
            return stamped;
        }

        for path in state.recorded() {
            match workspace::longest_prefix(members.iter(), &path) {
                Some(member) => {
                    stamped.packages.insert(member.id.clone());
                }
                None => stamped.whole_tree = true,
            }
        }

        stamped
    }

    /// Whether stamp gave the package `id` a current modification time.
    pub(crate) fn covers(&self, id: &PackageId) -> bool {
        self.whole_tree || self.packages.contains(id)
    }

    fn apply(
        &self,
        top: &Path,
        target_dir: &Path,
        members: &[Member],
        time: SystemTime,
    ) -> Result<()> {
        if self.whole_tree {
            return stamp_tree(top, &[target_dir], time);
        }

        for member in members
            .iter()
            .filter(|member| self.packages.contains(&member.id))
        {
            let skipped: Vec<&Path> = members
                .iter()
                .map(|other| other.dir.as_path())
                .filter(|dir| *dir != member.dir && dir.starts_with(&member.dir))
                .chain([target_dir])
                .collect();
            stamp_tree(&member.dir, &skipped, time)?;

            for parent in member
                .dir
                .ancestors()
                .take_while(|dir| dir.starts_with(top))
            {
                stamp_path(parent, time)?;
            }
        }

        Ok(())
    }
}

/// Gives the packages of the recorded paths a current modification time and records what it did
/// in the state file.
///
/// # Errors
///
/// Fails when the state file is missing, cargo cannot read the workspace or any path cannot be stamped.
pub(crate) fn stamp(state_dir: &Path, working_dir: &Path) -> Result<()> {
    let mut state = State::read(state_dir)?;
    let workspace = Workspace::load(working_dir)?;
    let stamped = Stamped::decide(&state, &workspace.members);
    let time = SystemTime::now();
    // cargo reports `CARGO_TARGET_DIR` as given, `..` included.
    let target_dir = normalize(&workspace.root, &workspace.target_directory);

    stamped.apply(&state.top, &target_dir, &workspace.members, time)?;

    eprintln!(
        "crane-cargo guard: stamped {} packages{}",
        stamped.packages.len(),
        if stamped.whole_tree {
            ", the whole tree"
        } else {
            ""
        }
    );

    state.stamp = Some(Stamp {
        time,
        workspace_root: workspace.root,
        target_dir,
        members: workspace.members,
        stamped,
    });

    state.write(state_dir)
}

fn stamp_tree(root: &Path, skipped: &[&Path], time: SystemTime) -> Result<()> {
    let walk = WalkDir::new(root)
        .into_iter()
        .filter_entry(|entry| !skipped.iter().any(|dir| entry.path().starts_with(dir)));

    for entry in walk {
        let entry = entry.with_context(|| format!("cannot walk {}", root.display()))?;
        stamp_path(entry.path(), time)?;
    }

    Ok(())
}

// Links are skipped: a changed target inside the tree is recorded and stamped where it lies,
// and one outside the tree has nothing to stamp.
fn stamp_path(path: &Path, time: SystemTime) -> Result<()> {
    let meta = fs::symlink_metadata(path)
        .with_context(|| format!("cannot read the metadata of {}", path.display()))?;

    if meta.is_symlink() {
        return Ok(());
    }

    File::open(path)
        .and_then(|file| file.set_modified(time))
        .with_context(|| format!("cannot stamp {}", path.display()))
}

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
        "the inherited artifacts are not older than the stamped sources, so cargo's freshness cannot be trusted; {} files are too new: {}",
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
    use std::os::unix::fs::symlink;

    use super::*;

    fn member(name: &str, dir: &Path) -> Member {
        let id = PackageId {
            repr: name.to_owned(),
        };

        Member::new(id, name, dir.to_path_buf(), true)
    }

    fn id(name: &str) -> PackageId {
        PackageId {
            repr: name.to_owned(),
        }
    }

    fn members() -> Vec<Member> {
        vec![
            member("root", Path::new("/ws")),
            member("leaf", Path::new("/ws/crates/leaf")),
            member("app", Path::new("/ws/crates/app")),
        ]
    }

    fn recorded(changed: &[&str], deleted: &[&str]) -> State {
        State {
            top: "/ws".into(),
            changed: changed.iter().map(PathBuf::from).collect(),
            deleted: deleted.iter().map(PathBuf::from).collect(),
            ..State::default()
        }
    }

    #[test]
    fn every_recorded_path_stamps_the_package_that_owns_it() {
        let mut state = recorded(&["/ws/crates/leaf/src/lib.rs"], &["/ws/build.rs"]);
        state.new.insert("/ws/crates/app/src/new.rs".into());
        let stamped = Stamped::decide(&state, &members());

        assert_eq!(
            stamped.packages,
            BTreeSet::from([id("app"), id("leaf"), id("root")])
        );
        assert!(!stamped.whole_tree);
        assert!(stamped.covers(&id("leaf")) && !stamped.covers(&id("other")));
    }

    #[test]
    fn the_longest_member_directory_owns_a_nested_path() {
        let state = recorded(&[], &["/ws/crates/leaf/old.rs"]);
        let stamped = Stamped::decide(&state, &members());

        assert_eq!(stamped.packages, BTreeSet::from([id("leaf")]));
    }

    #[test]
    fn a_path_outside_every_member_stamps_the_whole_tree() {
        let state = recorded(&["/elsewhere/data.txt"], &[]);
        let stamped = Stamped::decide(&state, &members());

        assert!(stamped.whole_tree && stamped.covers(&id("leaf")));
    }

    #[test]
    fn any_symlink_change_stamps_the_whole_tree() {
        let mut state = recorded(&[], &[]);
        state.symlinks.insert("/ws/link".into());

        assert!(Stamped::decide(&state, &members()).whole_tree);
    }

    fn age(path: &Path) {
        File::open(path)
            .unwrap()
            .set_modified(UNIX_EPOCH + Duration::from_secs(1))
            .unwrap();
    }

    fn modified(path: &Path) -> SystemTime {
        fs::metadata(path).unwrap().modified().unwrap()
    }

    #[test]
    fn apply_stamps_the_package_and_its_parents_but_not_nested_members_or_the_target_dir() {
        let dir = tempfile::tempdir().unwrap();
        let top = &dir.path().to_path_buf();
        let leaf = top.join("crates/leaf");
        let target = top.join("target");
        fs::create_dir_all(leaf.join("src")).unwrap();
        fs::create_dir_all(top.join("crates/app")).unwrap();
        fs::create_dir_all(&target).unwrap();
        let untouched = [
            top.join("crates/app/x.rs"),
            leaf.join("src/lib.rs"),
            target.join("a.o"),
        ];
        let touched = [top.join("build.rs"), top.join("crates/single.rs")];

        for path in untouched.iter().chain(&touched) {
            fs::write(path, "x").unwrap();
        }

        for path in untouched.iter().chain(&touched).chain([&leaf, top]) {
            age(path);
        }

        let stamped = Stamped {
            packages: BTreeSet::from([id("root")]),
            whole_tree: false,
        };
        let members = [
            member("root", top),
            member("leaf", &leaf),
            member("app", &top.join("crates/app")),
        ];
        stamped
            .apply(top, &target, &members, SystemTime::now())
            .unwrap();

        for path in touched.iter().chain([&top.to_path_buf()]) {
            assert!(
                modified(path) > UNIX_EPOCH + Duration::from_secs(1),
                "{} not stamped",
                path.display()
            );
        }

        for path in untouched.iter().chain([&leaf]) {
            assert_eq!(
                modified(path),
                UNIX_EPOCH + Duration::from_secs(1),
                "{} stamped",
                path.display()
            );
        }
    }

    #[test]
    fn apply_leaves_links_and_their_targets_alone() {
        let dir = tempfile::tempdir().unwrap();
        let top = dir.path().join("ws");
        let outside = dir.path().join("outside.txt");
        fs::create_dir_all(&top).unwrap();
        fs::write(&outside, "x").unwrap();
        age(&outside);
        symlink(&outside, top.join("out")).unwrap();
        symlink("nowhere", top.join("dangling")).unwrap();
        let stamped = Stamped {
            packages: BTreeSet::new(),
            whole_tree: true,
        };
        stamped
            .apply(&top, &top.join("target"), &[], SystemTime::now())
            .unwrap();

        assert_eq!(modified(&outside), UNIX_EPOCH + Duration::from_secs(1));
    }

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
        age(&target.join("a.o"));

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
