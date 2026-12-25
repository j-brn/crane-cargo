//! The record step: lists the paths that differ between the run's source and the base's source.

use std::collections::BTreeSet;
use std::fs::{self, Metadata};
use std::io;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use walkdir::{Error, WalkDir};

use super::report::report;
use super::state::State;

/// Compares the run's source tree with the base's and writes the state file into `state_dir`.
/// Both trees are absolute paths.
///
/// # Errors
///
/// Fails when a tree cannot be walked or read, holds a link loop or a directory link that leads
/// outside it, or when the state file cannot be written.
pub(crate) fn record(source: &Path, base_source: &Path, state_dir: &Path) -> Result<()> {
    let state = State::from_trees(source, base_source)?;

    report(&format!(
        "recorded {} changed, {} new, {} deleted paths, {} symlink changes",
        state.changed.len(),
        state.new.len(),
        state.deleted.len(),
        state.symlinks.len()
    ));

    state.write(state_dir)
}

impl State {
    fn from_trees(source: &Path, base_source: &Path) -> Result<Self> {
        let run_paths = relative_paths(source)?;
        let base_paths = relative_paths(base_source)?;
        let mut state = Self {
            top: source.to_path_buf(),
            ..Self::default()
        };

        for rel in run_paths.union(&base_paths) {
            let (run, old) = (source.join(rel), base_source.join(rel));

            match (run_paths.contains(rel), base_paths.contains(rel)) {
                (true, false) => {
                    if is_symlink(&run)? {
                        state.symlinks.insert(run.clone());
                    }
                    state.new.insert(run);
                }
                (false, true) => {
                    if is_symlink(&old)? {
                        state.symlinks.insert(run.clone());
                    }
                    state.deleted.insert(run);
                }
                _ => compare_pair(&run, &old, &mut state)?,
            }
        }

        Ok(state)
    }
}

fn relative_paths(root: &Path) -> Result<BTreeSet<PathBuf>> {
    let real_root =
        fs::canonicalize(root).with_context(|| format!("cannot resolve {}", root.display()))?;
    let mut paths = BTreeSet::new();

    for entry in WalkDir::new(root).follow_links(true).min_depth(1) {
        let path = match entry {
            Ok(entry) if entry.path_is_symlink() && entry.file_type().is_dir() => {
                inside(entry.path(), &real_root)?;
                entry.into_path()
            }
            Ok(entry) => entry.into_path(),
            Err(error) => {
                dangling_link(error).with_context(|| format!("cannot walk {}", root.display()))?
            }
        };
        let rel = path
            .strip_prefix(root)
            .with_context(|| format!("{} is outside {}", path.display(), root.display()))?;
        paths.insert(rel.to_path_buf());
    }

    Ok(paths)
}

fn inside(link: &Path, real_root: &Path) -> Result<()> {
    let target =
        fs::canonicalize(link).with_context(|| format!("cannot resolve {}", link.display()))?;

    if !target.starts_with(real_root) {
        bail!(
            "the directory link {} leads outside the source tree to {}",
            link.display(),
            target.display()
        );
    }

    Ok(())
}

fn dangling_link(error: Error) -> Result<PathBuf> {
    let missing = error
        .io_error()
        .is_some_and(|io| io.kind() == io::ErrorKind::NotFound);

    match error.path() {
        Some(path) if missing && is_symlink(path)? => Ok(path.to_path_buf()),
        _ => Err(error.into()),
    }
}

fn is_symlink(path: &Path) -> Result<bool> {
    let meta = fs::symlink_metadata(path)
        .with_context(|| format!("cannot read the metadata of {}", path.display()))?;

    Ok(meta.file_type().is_symlink())
}

fn compare_pair(run: &Path, old: &Path, state: &mut State) -> Result<()> {
    let same_link = is_symlink(run)? && is_symlink(old)? && read_link(run)? == read_link(old)?;
    let any_link = is_symlink(run)? || is_symlink(old)?;

    if any_link && !same_link {
        state.symlinks.insert(run.to_path_buf());
    }

    if content_differs(run, old, same_link)? {
        state.changed.insert(run.to_path_buf());
    }

    Ok(())
}

fn read_link(path: &Path) -> Result<PathBuf> {
    fs::read_link(path).with_context(|| format!("cannot read the link {}", path.display()))
}

fn content_differs(run: &Path, old: &Path, same_link: bool) -> Result<bool> {
    match (fs::metadata(run), fs::metadata(old)) {
        (Ok(run_meta), Ok(old_meta)) => metadata_differs(run, old, &run_meta, &old_meta),
        (Err(_), Err(_)) => Ok(!same_link),
        _ => Ok(true),
    }
}

fn metadata_differs(
    run: &Path,
    old: &Path,
    run_meta: &Metadata,
    old_meta: &Metadata,
) -> Result<bool> {
    match (
        run_meta.is_file() && old_meta.is_file(),
        run_meta.is_dir() && old_meta.is_dir(),
    ) {
        (true, _) => {
            if run_meta.len() != old_meta.len() {
                return Ok(true);
            }

            Ok(read(run)? != read(old)?)
        }
        (_, true) => Ok(false),
        _ => Ok(true),
    }
}

fn read(path: &Path) -> Result<Vec<u8>> {
    fs::read(path).with_context(|| format!("cannot read {}", path.display()))
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::symlink;

    use super::*;

    fn write(root: &Path, rel: &str, text: &str) {
        let path = root.join(rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    fn trees() -> (tempfile::TempDir, PathBuf, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let (run, base) = (dir.path().join("run"), dir.path().join("base"));
        fs::create_dir_all(&run).unwrap();
        fs::create_dir_all(&base).unwrap();

        (dir, run, base)
    }

    #[test]
    fn identical_trees_record_nothing() {
        let (_dir, run, base) = trees();
        write(&run, "a/x.rs", "same");
        write(&base, "a/x.rs", "same");
        let state = State::from_trees(&run, &base).unwrap();

        assert!(state.recorded().is_empty() && state.symlinks.is_empty());
    }

    #[test]
    fn changed_new_and_deleted_paths_are_listed_under_the_run_top() {
        let (_dir, run, base) = trees();
        write(&run, "x.rs", "new text");
        write(&base, "x.rs", "old text");
        write(&base, "gone.rs", "bye");
        write(&run, "fresh/inner.rs", "hi");
        let state = State::from_trees(&run, &base).unwrap();

        assert_eq!(state.changed, BTreeSet::from([run.join("x.rs")]));
        assert_eq!(state.deleted, BTreeSet::from([run.join("gone.rs")]));
        assert_eq!(
            state.new,
            BTreeSet::from([run.join("fresh"), run.join("fresh/inner.rs")])
        );
    }

    #[test]
    fn a_retargeted_symlink_is_a_symlink_change() {
        let (_dir, run, base) = trees();
        for tree in [&run, &base] {
            write(tree, "a.txt", "a");
            write(tree, "b.txt", "b");
        }
        symlink("a.txt", run.join("link")).unwrap();
        symlink("b.txt", base.join("link")).unwrap();
        let state = State::from_trees(&run, &base).unwrap();

        assert_eq!(state.symlinks, BTreeSet::from([run.join("link")]));
        assert!(state.changed.contains(&run.join("link")));
    }

    #[test]
    fn a_changed_file_behind_an_unchanged_symlink_changes_the_link() {
        let (_dir, run, base) = trees();
        write(&run, "real.txt", "new");
        write(&base, "real.txt", "old");
        symlink("real.txt", run.join("link")).unwrap();
        symlink("real.txt", base.join("link")).unwrap();
        let state = State::from_trees(&run, &base).unwrap();

        assert!(state.symlinks.is_empty());
        assert_eq!(
            state.changed,
            BTreeSet::from([run.join("link"), run.join("real.txt")])
        );
    }

    #[test]
    fn new_and_deleted_symlinks_are_symlink_changes() {
        let (_dir, run, base) = trees();
        symlink("nowhere", run.join("added")).unwrap();
        symlink("nowhere", base.join("removed")).unwrap();
        let state = State::from_trees(&run, &base).unwrap();

        assert_eq!(
            state.symlinks,
            BTreeSet::from([run.join("added"), run.join("removed")])
        );
    }

    #[test]
    fn identical_dangling_symlinks_are_unchanged() {
        let (_dir, run, base) = trees();
        symlink("nowhere", run.join("link")).unwrap();
        symlink("nowhere", base.join("link")).unwrap();
        let state = State::from_trees(&run, &base).unwrap();

        assert!(state.recorded().is_empty() && state.symlinks.is_empty());
    }

    #[test]
    fn a_file_replaced_by_a_directory_is_changed() {
        let (_dir, run, base) = trees();
        write(&base, "x", "file");
        write(&run, "x/inner", "dir");
        let state = State::from_trees(&run, &base).unwrap();

        assert!(state.changed.contains(&run.join("x")));
    }

    #[test]
    fn record_writes_the_state_file() {
        let (dir, run, base) = trees();
        write(&run, "x", "a");
        let state = dir.path().join("state");
        record(&run, &base, &state).unwrap();

        assert!(State::read(&state).unwrap().new.contains(&run.join("x")));
    }

    #[test]
    fn a_changed_file_below_a_directory_link_is_recorded_through_the_link() {
        let (_dir, run, base) = trees();
        write(&run, "real/x.rs", "new");
        write(&base, "real/x.rs", "old");
        symlink("real", run.join("linked")).unwrap();
        symlink("real", base.join("linked")).unwrap();
        let state = State::from_trees(&run, &base).unwrap();

        assert!(state.symlinks.is_empty());
        assert_eq!(
            state.changed,
            BTreeSet::from([run.join("linked/x.rs"), run.join("real/x.rs")])
        );
    }

    #[test]
    fn a_link_loop_fails() {
        let (_dir, run, base) = trees();
        write(&run, "a/x.rs", "x");
        symlink("..", run.join("a/up")).unwrap();

        assert!(State::from_trees(&run, &base).is_err());
    }

    #[test]
    fn a_directory_link_that_leads_outside_the_tree_fails() {
        let (dir, run, base) = trees();
        write(dir.path(), "outside/x.rs", "x");
        symlink(dir.path().join("outside"), run.join("out")).unwrap();
        let error = format!("{:#}", State::from_trees(&run, &base).unwrap_err());

        assert!(error.contains("leads outside the source tree"), "{error}");
    }
}
