//! Locks that keep two calls from building the same run at once.

use std::env;
use std::fs::{self, File, OpenOptions, TryLockError};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, anyhow};

use crate::cache_dir;
use crate::derivation::Derivation;
use crate::terminal;

impl Derivation {
    fn lock_file(&self, directories: &[PathBuf]) -> Result<File> {
        let mut last = None;

        for directory in directories {
            match open_lock_file(directory, self.file_name()) {
                Ok(file) => return Ok(file),
                Err(error) => last = Some(error),
            }
        }

        Err(last.unwrap_or_else(|| {
            anyhow!("XDG_RUNTIME_DIR, XDG_CACHE_HOME and HOME name no absolute directory")
        }))
    }

    fn hold(&self, file: &File) -> Result<()> {
        let failed = || format!("cannot lock the run of {}", self.name());

        match file.try_lock() {
            Ok(()) => Ok(()),
            Err(TryLockError::WouldBlock) => {
                terminal::waiting_for_build(self.name());

                file.lock().with_context(failed)
            }
            Err(TryLockError::Error(error)) => Err(error).with_context(failed),
        }
    }
}

/// Takes the exclusive lock of each run in `runs`, in a fixed order, and returns
/// the lock files; dropping them releases the locks.
///
/// A lock file lives in `crane-cargo` under the first of `$XDG_RUNTIME_DIR`,
/// `$XDG_CACHE_HOME` and `~/.cache` where it can be created. When it can be
/// created in none of them, the call goes on without locks after a warning.
/// Lock files are never removed, because removing one that another process
/// holds would reopen the race.
///
/// # Errors
///
/// Fails when a lock file cannot be locked.
pub(crate) fn lock(runs: &[Derivation]) -> Result<Vec<File>> {
    lock_in(runs, &lock_directories())
}

fn lock_directories() -> Vec<PathBuf> {
    let variable = |name: &str| env::var_os(name);

    cache_dir::absolute_variable("XDG_RUNTIME_DIR", &variable)
        .into_iter()
        .chain(cache_dir::cache_dirs(&variable))
        .map(|directory| directory.join(cache_dir::DIR_NAME))
        .collect()
}

fn lock_in(runs: &[Derivation], directories: &[PathBuf]) -> Result<Vec<File>> {
    let mut runs: Vec<&Derivation> = runs.iter().collect();

    runs.sort();
    runs.dedup();

    let opened: Result<Vec<File>> = runs.iter().map(|run| run.lock_file(directories)).collect();
    let files = match opened {
        Ok(files) => files,
        Err(error) => {
            terminal::warning(&format!("running without a lock: {error:#}"));

            return Ok(Vec::new());
        }
    };

    for (run, file) in runs.iter().zip(&files) {
        run.hold(file)?;
    }

    Ok(files)
}

fn open_lock_file(directory: &Path, name: &str) -> Result<File> {
    fs::create_dir_all(directory)
        .with_context(|| format!("cannot create {}", directory.display()))?;

    let path = directory.join(format!("{name}.lock"));

    OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .open(&path)
        .with_context(|| format!("cannot create the lock file {}", path.display()))
}

#[cfg(test)]
mod tests {
    use std::fs::{self, File, TryLockError};
    use std::slice;
    use std::thread;
    use std::time::Duration;

    use super::lock_in;
    use crate::derivation::Derivation;

    #[test]
    fn a_held_lock_blocks_a_second_one_until_it_is_dropped() {
        let directory = tempfile::tempdir().expect("temporary directory");
        let directories = [directory.path().to_owned()];
        let run = Derivation::repeating('a', "x");
        let other = Derivation::repeating('b', "y");
        let path = directory
            .path()
            .join(format!("{}-x.drv.lock", "a".repeat(32)));

        let held = lock_in(&[run.clone(), run], &directories).expect("first lock");
        let second = File::open(&path).expect("open the lock file");

        assert_eq!(held.len(), 1);
        assert!(matches!(second.try_lock(), Err(TryLockError::WouldBlock)));
        drop(lock_in(&[other], &directories).expect("another derivation"));

        drop(held);

        // A child that another test forks shares the lock until it execs, so it
        // can outlive `held` for a moment.
        let released = (0..1000).any(|_| {
            thread::sleep(Duration::from_millis(10));
            second.try_lock().is_ok()
        });
        assert!(released, "the released lock");
    }

    #[test]
    fn a_lock_falls_back_to_the_next_directory_or_to_none() {
        let directory = tempfile::tempdir().expect("temporary directory");
        let file = directory.path().join("file");

        fs::write(&file, "").expect("write a file");

        let unusable = file.join("crane-cargo");
        let usable = directory.path().join("crane-cargo");
        let run = Derivation::repeating('a', "x");

        let held = lock_in(slice::from_ref(&run), &[unusable.clone(), usable.clone()])
            .expect("the second directory");

        assert_eq!(held.len(), 1);
        assert!(
            usable
                .join(format!("{}-x.drv.lock", "a".repeat(32)))
                .is_file()
        );
        assert!(
            lock_in(&[run], &[unusable])
                .expect("no directory")
                .is_empty()
        );
    }
}
