//! Reading and replacing a JSON record file. A call without a record directory
//! has no file, so it reads the default and keeps nothing.

use std::fs::{self, DirBuilder};
use std::io::Write;
use std::os::unix::fs::DirBuilderExt;
use std::path::Path;

use anyhow::{Context, Result};
use serde::Serialize;
use serde::de::DeserializeOwned;
use tempfile::NamedTempFile;

/// The record in `file`, or the default when there is no file or it is absent,
/// unreadable or does not parse.
pub(crate) fn read_or_default<T: DeserializeOwned + Default>(file: Option<&Path>) -> T {
    file.and_then(|file| fs::read(file).ok())
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

/// Replaces `file` with `record` atomically, creating its directory for the user
/// alone. Without a file it does nothing.
///
/// # Errors
///
/// Fails when the directory or the temporary file cannot be created, the
/// record cannot be written, or the file cannot be replaced.
pub(crate) fn replace<T: Serialize>(file: Option<&Path>, record: &T) -> Result<()> {
    let Some(file) = file else {
        return Ok(());
    };
    let dir = file.parent().context("the record file has no directory")?;

    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)
        .with_context(|| format!("cannot create {}", dir.display()))?;

    let mut temporary =
        NamedTempFile::new_in(dir).with_context(|| format!("cannot write in {}", dir.display()))?;

    serde_json::to_writer(&mut temporary, record).context("cannot write the record")?;
    temporary.flush().context("cannot write the record")?;
    temporary
        .persist(file)
        .map(drop)
        .with_context(|| format!("cannot replace {}", file.display()))
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::os::unix::fs::PermissionsExt;

    use super::replace;

    #[test]
    fn a_record_directory_is_created_for_the_user_alone() {
        let dir = tempfile::tempdir().expect("temporary directory");
        let records = dir.path().join("records");

        replace(Some(&records.join("plans.json")), &1).expect("write a record");
        let mode = fs::metadata(&records)
            .expect("the directory")
            .permissions()
            .mode();

        assert_eq!(mode & 0o777, 0o700);
    }
}
