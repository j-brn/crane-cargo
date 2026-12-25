//! Test helper that sets the modification time of a file for the guard tests.

use std::fs::File;
use std::path::Path;
use std::time::{Duration, UNIX_EPOCH};

pub(crate) fn set_mtime(path: &Path, secs: u64) {
    let file = if path.exists() {
        File::open(path)
    } else {
        File::create(path)
    };

    file.unwrap()
        .set_modified(UNIX_EPOCH + Duration::from_secs(secs))
        .unwrap();
}
