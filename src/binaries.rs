//! Copying built executables and libraries into the target directory.

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};

/// Copies the regular files of the real directories `bin` and `lib` in the
/// build output `output` into `destination` and returns the copies. The
/// destination must resolve to a place inside `target_directory`.
///
/// # Errors
///
/// Fails when the destination lies outside the target directory, a directory
/// cannot be read or a file cannot be copied.
pub(crate) fn install(
    output: &Path,
    destination: &Path,
    target_directory: &Path,
) -> Result<Vec<PathBuf>> {
    fs::create_dir_all(destination)
        .with_context(|| format!("cannot create {}", destination.display()))?;
    let destination = destination.canonicalize()?;
    let target_directory = target_directory.canonicalize()?;
    if !destination.starts_with(&target_directory) {
        bail!(
            "{} resolves outside the target directory {}",
            destination.display(),
            target_directory.display()
        );
    }

    let mut installed = Vec::new();

    for directory in ["bin", "lib"] {
        let source = output.join(directory);
        let is_directory = fs::symlink_metadata(&source).is_ok_and(|meta| meta.is_dir());
        if !is_directory {
            continue;
        }

        let entries =
            fs::read_dir(&source).with_context(|| format!("cannot read {}", source.display()))?;
        for entry in entries {
            let entry = entry?;

            if entry.file_type()?.is_file() {
                installed.push(copy(&entry.path(), &destination)?);
            }
        }
    }

    Ok(installed)
}

fn copy(from: &Path, destination: &Path) -> Result<PathBuf> {
    use std::os::unix::fs::PermissionsExt;

    let to = destination.join(from.file_name().context("a file has a name")?);

    // Store files are read-only, and so is the copy of an earlier call.
    if to.symlink_metadata().is_ok() {
        fs::remove_file(&to).with_context(|| format!("cannot replace {}", to.display()))?;
    }
    fs::copy(from, &to).with_context(|| format!("cannot copy {}", from.display()))?;

    let mut permissions = fs::metadata(&to)?.permissions();
    permissions.set_mode(permissions.mode() | 0o200);
    fs::set_permissions(&to, permissions)?;

    Ok(to)
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::os::unix::fs::{PermissionsExt, symlink};

    use super::install;

    struct Setup {
        output: tempfile::TempDir,
        target: tempfile::TempDir,
    }

    fn setup() -> Setup {
        let setup = Setup {
            output: tempfile::tempdir().expect("temp dir"),
            target: tempfile::tempdir().expect("temp dir"),
        };
        let output = setup.output.path();
        fs::create_dir_all(output.join("bin")).expect("bin");
        fs::create_dir_all(output.join("lib/nested")).expect("lib");
        fs::create_dir_all(output.join("share")).expect("share");
        fs::write(output.join("bin/tool"), "one").expect("tool");
        fs::write(output.join("lib/libx.so"), "lib").expect("lib");
        fs::write(output.join("share/doc"), "doc").expect("doc");

        setup
    }

    #[test]
    fn copies_regular_files_of_bin_and_lib_only() {
        let setup = setup();
        let destination = setup.target.path().join("debug");

        let copies =
            install(setup.output.path(), &destination, setup.target.path()).expect("install");

        assert_eq!(copies.len(), 2);
        assert_eq!(
            fs::read_to_string(destination.join("tool")).expect("tool"),
            "one"
        );
        assert_eq!(
            fs::read_to_string(destination.join("libx.so")).expect("lib"),
            "lib"
        );
        assert!(!destination.join("doc").exists());
        assert!(!destination.join("nested").exists());
        assert_eq!(
            fs::metadata(destination.join("tool"))
                .expect("meta")
                .permissions()
                .mode()
                & 0o200,
            0o200
        );
    }

    #[test]
    fn replaces_read_only_copies_of_an_earlier_call() {
        let setup = setup();
        let destination = setup.target.path().join("debug");
        install(setup.output.path(), &destination, setup.target.path()).expect("first");
        fs::set_permissions(destination.join("tool"), fs::Permissions::from_mode(0o555))
            .expect("read-only copy");
        fs::write(setup.output.path().join("bin/tool"), "two").expect("new source");

        install(setup.output.path(), &destination, setup.target.path()).expect("second");

        assert_eq!(
            fs::read_to_string(destination.join("tool")).expect("tool"),
            "two"
        );
    }

    #[test]
    fn skips_symlinks_and_symlinked_directories() {
        let setup = setup();
        let output = setup.output.path();
        let elsewhere = tempfile::tempdir().expect("temp dir");
        fs::write(elsewhere.path().join("secret"), "s").expect("secret");
        symlink(output.join("bin/tool"), output.join("bin/link")).expect("file link");
        fs::remove_dir_all(output.join("lib")).expect("remove lib");
        symlink(elsewhere.path(), output.join("lib")).expect("dir link");
        let destination = setup.target.path().join("debug");

        let copies = install(output, &destination, setup.target.path()).expect("install");

        assert_eq!(
            copies,
            [destination.canonicalize().expect("dest").join("tool")]
        );
        assert!(!destination.join("link").exists());
        assert!(!destination.join("secret").exists());
    }

    #[test]
    fn refuses_a_destination_outside_the_target_directory() {
        let setup = setup();
        let outside = tempfile::tempdir().expect("temp dir");
        let destination = setup.target.path().join("debug");
        symlink(outside.path(), &destination).expect("link out");

        let error =
            install(setup.output.path(), &destination, setup.target.path()).expect_err("refused");

        assert!(error.to_string().contains("outside the target directory"));
        assert!(!outside.path().join("tool").exists());
    }
}
