//! Copying a run's output into the target directory.

use std::ffi::{OsStr, OsString};
use std::fs::{self, File};
use std::io;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use tempfile::Builder;
use walkdir::WalkDir;

/// A file [`binaries`] copied: the directory of the build output it came
/// from, `bin` or `lib`, and the copy.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Installed {
    /// `bin` or `lib`.
    pub(crate) directory: &'static str,
    /// The copy in the profile directory.
    pub(crate) path: PathBuf,
}

/// Copies the regular files of the real directories `bin` and `lib` in the
/// build output `output` into the profile directory `profile_dir` of
/// `target_directory` and returns the copies. The profile directory must
/// resolve to a place inside the target directory.
///
/// # Errors
///
/// Fails when the destination lies outside the target directory, a directory
/// cannot be read or a file cannot be copied.
pub(crate) fn binaries(
    output: &Path,
    profile_dir: &str,
    target_directory: &Path,
) -> Result<Vec<Installed>> {
    let destination = target_directory.join(profile_dir);

    fs::create_dir_all(&destination)
        .with_context(|| format!("cannot create {}", destination.display()))?;
    let destination = inside(&destination.canonicalize()?, target_directory)?;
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
                let to = destination.join(entry.file_name());

                copy_file(&entry.path(), &to)?;
                installed.push(Installed {
                    directory,
                    path: to,
                });
            }
        }
    }

    Ok(installed)
}

/// The copy of the binary `name` among `installed`, the copies [`binaries`]
/// returned; only a copy from `bin` counts.
///
/// # Errors
///
/// Fails when no copy has that name.
pub(crate) fn binary<'a>(installed: &'a [Installed], name: &str) -> Result<&'a Path> {
    installed
        .iter()
        .find(|copy| copy.directory == "bin" && copy.path.file_name() == Some(OsStr::new(name)))
        .map(|copy| copy.path.as_path())
        .with_context(|| format!("the build output holds no binary {name}"))
}

/// Replaces `to` in `target_directory` with a copy of the directory `from` in
/// the build output `output`, or of the whole output when `from` is `None`,
/// and returns the copy. Only regular files are copied; symbolic links in the
/// source are skipped. The copy must resolve to a place inside the target
/// directory, and `to` must not be a symbolic link.
///
/// # Errors
///
/// Fails when the destination is a symbolic link or lies outside the target
/// directory, the source cannot be read, or the old destination cannot be
/// replaced. A failed copy leaves the old destination in place.
pub(crate) fn directory(
    output: &Path,
    from: Option<&str>,
    to: &str,
    target_directory: &Path,
) -> Result<PathBuf> {
    let source = from.map_or_else(|| output.to_path_buf(), |from| output.join(from));
    let destination = target_directory.join(to);
    let name = destination
        .file_name()
        .context("the destination has a name")?;
    let parent = destination
        .parent()
        .context("the destination has a parent directory")?;
    fs::create_dir_all(parent).with_context(|| format!("cannot create {}", parent.display()))?;
    let destination = inside(&parent.canonicalize()?.join(name), target_directory)?;
    if !fs::symlink_metadata(&source).is_ok_and(|meta| meta.is_dir()) {
        bail!("{} is not a directory", source.display());
    }

    if destination
        .symlink_metadata()
        .is_ok_and(|meta| meta.is_symlink())
    {
        bail!("{} is a symbolic link", destination.display());
    }

    let mut temporary_name = OsString::from(".");
    temporary_name.push(name);
    temporary_name.push(".new");
    let temporary = inside(
        &destination.with_file_name(temporary_name),
        target_directory,
    )?;
    remove(&temporary)?;

    if let Err(error) = copy_tree(&source, &temporary) {
        // The copy's error is the one worth reporting.
        let _ = fs::remove_dir_all(&temporary);

        return Err(error);
    }

    remove(&destination)?;
    fs::rename(&temporary, &destination)
        .with_context(|| format!("cannot move {} into place", temporary.display()))?;

    Ok(destination)
}

/// Reads the file `file` of the copy `installed`.
///
/// # Errors
///
/// Fails when the file cannot be read.
pub(crate) fn read(installed: &Path, file: &str) -> Result<String> {
    let path = installed.join(file);

    fs::read_to_string(&path).with_context(|| format!("cannot read {}", path.display()))
}

fn remove(path: &Path) -> Result<()> {
    match path.symlink_metadata() {
        Ok(meta) if meta.is_dir() => fs::remove_dir_all(path),
        Ok(_) => fs::remove_file(path),
        Err(_) => Ok(()),
    }
    .with_context(|| format!("cannot replace {}", path.display()))
}

fn copy_tree(source: &Path, root: &Path) -> Result<()> {
    for entry in WalkDir::new(source) {
        let entry = entry.with_context(|| format!("cannot read {}", source.display()))?;
        let relative = entry.path().strip_prefix(source)?;
        let to = root.join(relative);

        if entry.file_type().is_dir() {
            fs::create_dir_all(&to).with_context(|| format!("cannot create {}", to.display()))?;
        } else if entry.file_type().is_file() {
            copy_file(entry.path(), &to)?;
        }
    }

    Ok(())
}

fn inside(path: &Path, target_directory: &Path) -> Result<PathBuf> {
    let target_directory = target_directory.canonicalize()?;
    if !path.starts_with(&target_directory) {
        bail!(
            "{} resolves outside the target directory {}",
            path.display(),
            target_directory.display()
        );
    }

    Ok(path.to_owned())
}

fn copy_file(from: &Path, to: &Path) -> Result<()> {
    let directory = to
        .parent()
        .with_context(|| format!("cannot find the directory of {}", to.display()))?;
    // A program started from `to` by another call must never see a half-written file.
    let mut temporary = Builder::new()
        .prefix(".crane-cargo-")
        .tempfile_in(directory)
        .with_context(|| format!("cannot write in {}", directory.display()))?;
    let mut source = File::open(from).with_context(|| format!("cannot copy {}", from.display()))?;

    io::copy(&mut source, temporary.as_file_mut())
        .with_context(|| format!("cannot copy {}", from.display()))?;

    // Store files are read-only, the copy is not.
    let mut permissions = source
        .metadata()
        .with_context(|| format!("cannot copy {}", from.display()))?
        .permissions();

    permissions.set_mode(permissions.mode() | 0o200);
    temporary
        .as_file()
        .set_permissions(permissions)
        .with_context(|| format!("cannot copy {}", from.display()))?;
    // Closed first, so that starting the program at `to` never finds it open for writing.
    temporary
        .into_temp_path()
        .persist(to)
        .with_context(|| format!("cannot replace {}", to.display()))
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::os::unix::fs::{PermissionsExt, symlink};
    use std::path::{Path, PathBuf};

    use super::{Installed, binaries, binary, directory, read};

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

        let copies = binaries(setup.output.path(), "debug", setup.target.path()).expect("install");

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
        binaries(setup.output.path(), "debug", setup.target.path()).expect("first");
        fs::set_permissions(destination.join("tool"), fs::Permissions::from_mode(0o555))
            .expect("read-only copy");
        fs::write(setup.output.path().join("bin/tool"), "two").expect("new source");

        binaries(setup.output.path(), "debug", setup.target.path()).expect("second");

        assert_eq!(
            fs::read_to_string(destination.join("tool")).expect("tool"),
            "two"
        );
        assert_eq!(fs::read_dir(&destination).expect("destination").count(), 2);
    }

    #[test]
    fn a_read_only_source_arrives_writable_for_its_owner() {
        let setup = setup();
        let tool = setup.output.path().join("bin/tool");
        fs::set_permissions(&tool, fs::Permissions::from_mode(0o555)).expect("read-only source");

        binaries(setup.output.path(), "debug", setup.target.path()).expect("install");

        let mode = fs::metadata(setup.target.path().join("debug/tool"))
            .expect("meta")
            .permissions()
            .mode();

        assert_eq!(mode & 0o777, 0o755);
    }

    #[test]
    fn the_copy_of_a_binary_from_bin_is_found_by_its_name() {
        let setup = setup();
        fs::write(setup.output.path().join("lib/helper"), "helper").expect("helper");
        let copies = binaries(setup.output.path(), "debug", setup.target.path()).expect("install");

        assert!(
            binary(&copies, "tool")
                .expect("a copy")
                .ends_with("debug/tool")
        );
        assert!(setup.target.path().join("debug/helper").is_file());
        assert!(binary(&copies, "helper").is_err());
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

        let copies = binaries(output, "debug", setup.target.path()).expect("install");

        assert_eq!(
            copies,
            [Installed {
                directory: "bin",
                path: destination.canonicalize().expect("dest").join("tool"),
            }]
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
            binaries(setup.output.path(), "debug", setup.target.path()).expect_err("refused");

        assert!(error.to_string().contains("outside the target directory"));
        assert!(!outside.path().join("tool").exists());
    }

    fn documentation(root: &Path) -> PathBuf {
        let source = root.join("rendered");
        fs::create_dir_all(source.join("crate/nested")).expect("doc tree");
        fs::write(source.join("crate/index.html"), "new").expect("index");
        fs::write(source.join("crate/nested/page.html"), "page").expect("page");
        fs::set_permissions(
            source.join("crate/index.html"),
            fs::Permissions::from_mode(0o444),
        )
        .expect("read-only source");

        source
    }

    #[test]
    fn directory_replaces_the_destination_as_a_whole() {
        let setup = setup();
        let source = documentation(setup.output.path());
        let elsewhere = tempfile::tempdir().expect("temp dir");
        symlink(elsewhere.path(), source.join("link")).expect("directory link");
        symlink(source.join("crate/index.html"), source.join("crate/alias")).expect("file link");
        let destination = setup.target.path().join("doc");
        fs::create_dir_all(destination.join("crate")).expect("old tree");
        fs::write(destination.join("crate/stale.html"), "old").expect("stale");
        fs::write(destination.join("crate/index.html"), "old").expect("old index");
        fs::set_permissions(
            destination.join("crate/index.html"),
            fs::Permissions::from_mode(0o444),
        )
        .expect("read-only copy");

        let installed = directory(
            setup.output.path(),
            Some("rendered"),
            "doc",
            setup.target.path(),
        )
        .expect("copy");

        assert_eq!(installed, destination.canonicalize().expect("destination"));
        assert_eq!(
            fs::read_to_string(destination.join("crate/index.html")).expect("index"),
            "new"
        );
        assert_eq!(
            fs::read_to_string(destination.join("crate/nested/page.html")).expect("page"),
            "page"
        );
        assert!(!destination.join("crate/stale.html").exists());
        assert!(!destination.join("link").exists());
        assert!(destination.join("crate/alias").symlink_metadata().is_err());
        assert_eq!(
            fs::metadata(destination.join("crate/index.html"))
                .expect("meta")
                .permissions()
                .mode()
                & 0o200,
            0o200
        );

        directory(
            setup.output.path(),
            Some("rendered"),
            "doc",
            setup.target.path(),
        )
        .expect("second copy");
    }

    #[test]
    fn directory_refuses_a_symlinked_destination_and_leaves_it_alone() {
        let setup = setup();
        documentation(setup.output.path());
        let inside = setup.target.path().join("real");
        fs::create_dir_all(&inside).expect("real directory");
        fs::write(inside.join("keep"), "k").expect("keep");
        let destination = setup.target.path().join("doc");
        symlink(&inside, &destination).expect("link");

        let error = directory(
            setup.output.path(),
            Some("rendered"),
            "doc",
            setup.target.path(),
        )
        .expect_err("refused");

        assert!(error.to_string().contains("is a symbolic link"));
        assert!(inside.join("keep").exists());
        assert!(!inside.join("crate").exists());
        assert!(
            destination
                .symlink_metadata()
                .expect("link stays")
                .is_symlink()
        );
    }

    #[test]
    fn directory_refuses_a_destination_outside_the_target_directory() {
        let setup = setup();
        documentation(setup.output.path());
        let outside = tempfile::tempdir().expect("temp dir");
        let parent = setup.target.path().join("out");
        symlink(outside.path(), &parent).expect("link out");

        let error = directory(
            setup.output.path(),
            Some("rendered"),
            "out/doc",
            setup.target.path(),
        )
        .expect_err("refused");

        assert!(error.to_string().contains("outside the target directory"));
        assert!(!outside.path().join("doc").exists());
    }

    #[test]
    fn directory_replaces_a_destination_that_is_a_file() {
        let setup = setup();
        documentation(setup.output.path());
        let destination = setup.target.path().join("doc");
        fs::write(&destination, "file").expect("file");

        directory(
            setup.output.path(),
            Some("rendered"),
            "doc",
            setup.target.path(),
        )
        .expect("copy");

        assert_eq!(
            fs::read_to_string(destination.join("crate/index.html")).expect("index"),
            "new"
        );
    }

    #[test]
    fn directory_keeps_the_old_destination_when_the_copy_fails() {
        let setup = setup();
        let source = documentation(setup.output.path());
        fs::set_permissions(
            source.join("crate/nested/page.html"),
            fs::Permissions::from_mode(0o000),
        )
        .expect("unreadable source");
        let destination = setup.target.path().join("doc");
        fs::create_dir_all(&destination).expect("old tree");
        fs::write(destination.join("old.html"), "old").expect("old");

        let result = directory(
            setup.output.path(),
            Some("rendered"),
            "doc",
            setup.target.path(),
        );

        assert!(result.is_err());
        assert_eq!(
            fs::read_to_string(destination.join("old.html")).expect("old"),
            "old"
        );
        assert!(!setup.target.path().join(".doc.new").exists());
    }

    #[test]
    fn directory_fails_on_a_missing_source() {
        let setup = setup();

        assert!(
            directory(
                setup.output.path(),
                Some("none"),
                "doc",
                setup.target.path()
            )
            .is_err()
        );
    }

    #[test]
    fn directory_copies_the_whole_output_and_reads_a_file_of_the_copy() {
        let setup = setup();

        let installed =
            directory(setup.output.path(), None, "report", setup.target.path()).expect("copy");

        assert_eq!(read(&installed, "share/doc").expect("read"), "doc");
        assert!(read(&installed, "missing").is_err());
    }
}
