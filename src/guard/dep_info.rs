//! Reading rustc's make-style dep-info files and finding the one that belongs to a unit.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

use super::normalize;

const HASH_LEN: usize = 16;

/// The dependency paths of every rule in dep-info text, unescaped and unresolved.
pub(crate) fn parse(text: &str) -> Vec<String> {
    text.lines()
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .filter_map(dependency_side)
        .flat_map(split_dependencies)
        .collect()
}

fn dependency_side(line: &str) -> Option<&str> {
    let bytes = line.as_bytes();
    let mut i = 0;

    while i < bytes.len() {
        match bytes[i] {
            b'\\' => i += 2,
            b':' if bytes.get(i + 1).is_none_or(|next| *next == b' ') => {
                return Some(&line[i + 1..]);
            }
            _ => i += 1,
        }
    }

    None
}

fn split_dependencies(deps: &str) -> Vec<String> {
    let mut paths = Vec::new();
    let mut current = String::new();
    let mut chars = deps.chars().peekable();

    while let Some(c) = chars.next() {
        match (c, chars.peek()) {
            ('\\', Some(' ' | '\\')) => current.extend(chars.next()),
            (' ', _) => {
                if !current.is_empty() {
                    paths.push(std::mem::take(&mut current));
                }
            }
            _ => current.push(c),
        }
    }

    if !current.is_empty() {
        paths.push(current);
    }

    paths
}

/// The dependency paths of one dep-info file, resolved against `workspace_root` and normalised.
///
/// # Errors
///
/// Fails when the file cannot be read.
pub(crate) fn read(file: &Path, workspace_root: &Path) -> Result<BTreeSet<PathBuf>> {
    let text = fs::read_to_string(file)
        .with_context(|| format!("cannot read the dep-info file {}", file.display()))?;

    Ok(parse(&text)
        .iter()
        .map(|path| normalize(workspace_root, Path::new(path)))
        .collect())
}

/// The dep-info file of the unit that produced `filenames`, when one can be found.
///
/// # Errors
///
/// Fails when a directory next to a filename cannot be read.
pub(crate) fn locate(filenames: &[PathBuf]) -> Result<Option<PathBuf>> {
    if let Some(found) = filenames.iter().find_map(|file| beside(file)) {
        return Ok(Some(found));
    }

    for file in filenames {
        for twin in hardlink_twins(file)? {
            if let Some(found) = beside(&twin) {
                return Ok(Some(found));
            }
        }
    }

    Ok(None)
}

// Outside `deps`, only a hashed name is the unit's own; an unhashed one there is an uplifted copy.
// Inside `deps`, a cdylib or dylib keeps its unhashed name.
fn beside(file: &Path) -> Option<PathBuf> {
    let stem = file.file_stem()?.to_str()?;
    let dir = file.parent()?;
    let hashed = stem.rsplit_once('-').is_some_and(|(_, hash)| {
        hash.len() == HASH_LEN && hash.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    });

    if !hashed && dir.file_name()? != "deps" {
        return None;
    }

    let unprefixed = stem.strip_prefix("lib");

    [Some(stem), unprefixed]
        .into_iter()
        .flatten()
        .map(|name| dir.join(format!("{name}.d")))
        .find(|candidate| candidate.exists())
}

fn hardlink_twins(file: &Path) -> Result<Vec<PathBuf>> {
    use std::os::unix::fs::MetadataExt;

    let Ok(meta) = fs::symlink_metadata(file) else {
        return Ok(Vec::new());
    };
    let Some(parent) = file.parent() else {
        return Ok(Vec::new());
    };
    let identity = (meta.dev(), meta.ino());
    let mut twins = Vec::new();

    for dir in [parent.to_path_buf(), parent.join("deps")] {
        if !dir.is_dir() {
            continue;
        }

        for entry in fs::read_dir(&dir).with_context(|| format!("cannot read {}", dir.display()))? {
            let path = entry?.path();
            let other = fs::symlink_metadata(&path)
                .with_context(|| format!("cannot read the metadata of {}", path.display()))?;

            if (other.dev(), other.ino()) == identity && path != file {
                twins.push(path);
            }
        }
    }

    Ok(twins)
}

#[cfg(test)]
mod tests {
    use super::*;

    const HASHED: &str = "0123456789abcdef";

    #[test]
    fn rules_phony_targets_and_env_lines() {
        let text = "deps/a-1.d: src/lib.rs src/b.rs\n\n# env-dep:HOME=/root\n# checksum:blake3=abc size:3\nsrc/lib.rs:\nsrc/b.rs:\n";

        assert_eq!(parse(text), ["src/lib.rs", "src/b.rs"]);
    }

    #[test]
    fn escaped_spaces_and_backslashes_are_unescaped() {
        assert_eq!(
            parse("t: a\\ b/c.rs d\\\\e.rs plain\n"),
            ["a b/c.rs", "d\\e.rs", "plain"]
        );
    }

    #[test]
    fn several_rules_contribute_all_dependencies() {
        assert_eq!(
            parse("a.rlib: x.rs\nb.rmeta: y.rs z.rs\n"),
            ["x.rs", "y.rs", "z.rs"]
        );
    }

    #[test]
    fn a_colon_inside_a_path_does_not_split_the_rule() {
        assert_eq!(parse("t: dir/a:b.rs\n"), ["dir/a:b.rs"]);
    }

    #[test]
    fn read_resolves_relative_and_dotdot_paths_against_the_root() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("x.d");
        fs::write(
            &file,
            "t: crates/app/src/../../../../shared/greeting.txt /abs/p.rs src/lib.rs\n",
        )
        .unwrap();
        let paths = read(&file, Path::new("/ws/x")).unwrap();

        assert_eq!(
            paths,
            BTreeSet::from([
                PathBuf::from("/ws/shared/greeting.txt"),
                PathBuf::from("/abs/p.rs"),
                PathBuf::from("/ws/x/src/lib.rs"),
            ])
        );
    }

    #[test]
    fn beside_finds_the_dep_info_with_and_without_the_lib_prefix() {
        let dir = tempfile::tempdir().unwrap();
        let rlib = dir.path().join(format!("libleaf-{HASHED}.rlib"));
        assert_eq!(beside(&rlib), None);
        let dep = dir.path().join(format!("leaf-{HASHED}.d"));
        fs::write(&dep, "").unwrap();

        assert_eq!(beside(&rlib), Some(dep));
    }

    #[test]
    fn outside_deps_beside_demands_sixteen_lowercase_hex_digits() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("app.d"), "").unwrap();
        fs::write(dir.path().join("app-0123456789ABCDEF.d"), "").unwrap();
        fs::write(dir.path().join("app-0123.d"), "").unwrap();

        assert_eq!(beside(&dir.path().join("app")), None);
        assert_eq!(beside(&dir.path().join("app-0123456789ABCDEF")), None);
        assert_eq!(beside(&dir.path().join("app-0123")), None);
    }

    #[test]
    fn locate_follows_hardlinks_from_an_uplifted_copy() {
        let dir = tempfile::tempdir().unwrap();
        let deps = dir.path().join("target/debug/deps");
        fs::create_dir_all(&deps).unwrap();
        let hashed = deps.join(format!("app-{HASHED}"));
        fs::write(&hashed, "bin").unwrap();
        let dep = deps.join(format!("app-{HASHED}.d"));
        fs::write(&dep, "").unwrap();
        let uplifted = dir.path().join("target/debug/app");
        fs::hard_link(&hashed, &uplifted).unwrap();

        assert_eq!(locate(&[uplifted]).unwrap(), Some(dep));
    }

    #[test]
    fn locate_gives_none_without_a_match() {
        let dir = tempfile::tempdir().unwrap();
        let lone = dir.path().join("app");
        fs::write(&lone, "bin").unwrap();

        assert_eq!(locate(&[lone]).unwrap(), None);
    }

    #[test]
    fn locate_finds_the_unhashed_dep_info_of_a_cdylib_through_its_uplifted_copy() {
        let dir = tempfile::tempdir().unwrap();
        let deps = dir.path().join("target/debug/deps");
        fs::create_dir_all(&deps).unwrap();
        let built = deps.join("libdy.so");
        fs::write(&built, "so").unwrap();
        let dep = deps.join("dy.d");
        fs::write(&dep, "").unwrap();
        let uplifted = dir.path().join("target/debug/libdy.so");
        fs::hard_link(&built, &uplifted).unwrap();
        fs::write(dir.path().join("target/debug/libdy.d"), "").unwrap();

        assert_eq!(locate(&[uplifted]).unwrap(), Some(dep));
    }
}
