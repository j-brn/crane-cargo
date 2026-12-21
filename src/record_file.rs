//! Reading and replacing a JSON record file.

use std::fs;
use std::io::Write;
use std::path::Path;

use anyhow::{Context, Result};
use serde::Serialize;
use serde::de::DeserializeOwned;
use tempfile::NamedTempFile;

/// The record in `file`, or the default when it is absent, unreadable or does
/// not parse.
pub(crate) fn read_or_default<T: DeserializeOwned + Default>(file: &Path) -> T {
    fs::read(file)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

/// Replaces `file` with `record` atomically, creating its directory.
///
/// # Errors
///
/// Fails when the directory or the temporary file cannot be created, the
/// record cannot be written, or the file cannot be replaced.
pub(crate) fn replace<T: Serialize>(file: &Path, record: &T) -> Result<()> {
    let dir = file.parent().context("the record file has no directory")?;

    fs::create_dir_all(dir).with_context(|| format!("cannot create {}", dir.display()))?;

    let mut temporary =
        NamedTempFile::new_in(dir).with_context(|| format!("cannot write in {}", dir.display()))?;

    serde_json::to_writer(&mut temporary, record).context("cannot write the record")?;
    temporary.flush().context("cannot write the record")?;
    temporary
        .persist(file)
        .map(drop)
        .with_context(|| format!("cannot replace {}", file.display()))
}
