//! The stamp step: make cargo see changed sources as newer than the inherited artifacts, and fail
//! when an artifact is too new for that.

use std::fs::{self, File};
use std::path::Path;
use std::time::SystemTime;

use anyhow::{Context, Result};
use crane_cargo_members::Member;
use walkdir::WalkDir;

use super::normalize::normalize;
use super::precondition::precondition;
use super::report::report;
use super::state::{Stamp, Stamped, State};

impl Stamped {
    fn decide(state: &State, members: &[Member]) -> Self {
        let mut stamped = Self::default();

        if !state.symlinks.is_empty() {
            stamped.whole_tree = true;
            return stamped;
        }

        for path in state.recorded() {
            match crane_cargo_members::longest_prefix(members.iter(), &path) {
                Some(member) => {
                    stamped.packages.insert(member.id.clone());
                }
                None => stamped.whole_tree = true,
            }
        }

        stamped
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

/// Gives the packages of the recorded paths a current modification time, records what it did in
/// the state file and checks that the inherited artifacts are old enough.
///
/// # Errors
///
/// Fails when the state file is missing or cannot be written, cargo cannot read the workspace, any
/// path cannot be stamped, the target directory is missing or an inherited artifact is too new.
pub(crate) fn stamp(state_dir: &Path, working_dir: &Path) -> Result<()> {
    let mut state = State::read(state_dir)?;
    let metadata = crane_cargo_members::metadata(working_dir, Path::new("cargo"))?;
    let members = crane_cargo_members::members(&metadata)?;
    let stamped = Stamped::decide(&state, &members);
    let time = SystemTime::now();
    // cargo reports `CARGO_TARGET_DIR` as given, `..` included.
    let target_dir = normalize(
        metadata.workspace_root.as_std_path(),
        metadata.target_directory.as_std_path(),
    );

    stamped.apply(&state.top, &target_dir, &members, time)?;

    report(&format!(
        "stamped {} packages{}",
        stamped.packages.len(),
        if stamped.whole_tree {
            ", the whole tree"
        } else {
            ""
        }
    ));

    state.stamp = Some(Stamp {
        time,
        workspace_root: metadata.workspace_root.into_std_path_buf(),
        members,
        stamped,
    });

    state.write(state_dir)?;

    precondition(&target_dir)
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

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::os::unix::fs::symlink;
    use std::path::PathBuf;
    use std::time::{Duration, UNIX_EPOCH};

    use cargo_metadata::PackageId;

    use super::super::fixture::set_mtime;
    use super::*;

    fn package_id(name: &str) -> PackageId {
        Member::fixture(name, "", false).id
    }

    fn members() -> Vec<Member> {
        vec![
            Member::fixture("root", Path::new("/ws"), true),
            Member::fixture("leaf", Path::new("/ws/crates/leaf"), true),
            Member::fixture("app", Path::new("/ws/crates/app"), true),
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
            BTreeSet::from([package_id("app"), package_id("leaf"), package_id("root")])
        );
        assert!(!stamped.whole_tree);
        assert!(stamped.covers(&package_id("leaf")) && !stamped.covers(&package_id("other")));
    }

    #[test]
    fn the_longest_member_directory_owns_a_nested_path() {
        let state = recorded(&[], &["/ws/crates/leaf/old.rs"]);
        let stamped = Stamped::decide(&state, &members());

        assert_eq!(stamped.packages, BTreeSet::from([package_id("leaf")]));
    }

    #[test]
    fn a_path_outside_every_member_stamps_the_whole_tree() {
        let state = recorded(&["/elsewhere/data.txt"], &[]);
        let stamped = Stamped::decide(&state, &members());

        assert!(stamped.whole_tree && stamped.covers(&package_id("leaf")));
    }

    #[test]
    fn any_symlink_change_stamps_the_whole_tree() {
        let mut state = recorded(&[], &[]);
        state.symlinks.insert("/ws/link".into());

        assert!(Stamped::decide(&state, &members()).whole_tree);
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
            set_mtime(path, 1);
        }

        let stamped = Stamped {
            packages: BTreeSet::from([package_id("root")]),
            whole_tree: false,
        };
        let members = [
            Member::fixture("root", top, true),
            Member::fixture("leaf", &leaf, true),
            Member::fixture("app", top.join("crates/app"), true),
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
        set_mtime(&outside, 1);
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
}
