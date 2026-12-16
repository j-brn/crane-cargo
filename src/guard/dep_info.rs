//! Reading rustc's make-style dep-info files and finding the one that belongs to a unit.

use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

use super::normalize::normalize;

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

/// The inputs one unit's dep-info file names, resolved and normalised.
pub(crate) struct DepInfo {
    paths: BTreeSet<PathBuf>,
}

impl DepInfo {
    /// Reads the dep-info file of the unit that produced `filenames`, resolving its paths against
    /// `workspace_root`. Gives `None` when no dep-info file can be found.
    ///
    /// # Errors
    ///
    /// Fails when a directory next to a filename or the dep-info file cannot be read.
    pub(crate) fn find(filenames: &[PathBuf], workspace_root: &Path) -> Result<Option<Self>> {
        let Some(file) = locate(filenames)? else {
            return Ok(None);
        };

        Self::read(&file, workspace_root).map(Some)
    }

    fn read(file: &Path, workspace_root: &Path) -> Result<Self> {
        let text = fs::read_to_string(file)
            .with_context(|| format!("cannot read the dep-info file {}", file.display()))?;
        let paths = parse(&text)
            .iter()
            .map(|path| normalize(workspace_root, Path::new(path)))
            .collect();

        Ok(Self { paths })
    }

    /// The paths of `recorded` that the unit names as inputs.
    pub(crate) fn named_among<'a>(
        &'a self,
        recorded: &'a BTreeSet<PathBuf>,
    ) -> impl Iterator<Item = &'a PathBuf> {
        self.paths.intersection(recorded)
    }

    /// Whether the unit names `path` as an input.
    pub(crate) fn contains(&self, path: &Path) -> bool {
        self.paths.contains(path)
    }
}

fn locate(filenames: &[PathBuf]) -> Result<Option<PathBuf>> {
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

// Outside a unit directory, only a hashed name is the unit's own; an unhashed one there is an
// uplifted copy. Inside one, a cdylib, dylib, executable or build script may keep its unhashed name.
fn beside(file: &Path) -> Option<PathBuf> {
    let stem = file.file_stem()?.to_str()?;
    let dir = file.parent()?;
    let hashed = stem.rsplit_once('-').is_some_and(|(_, hash)| is_hash(hash));

    if !hashed && !is_unit_dir(dir) {
        return None;
    }

    let unprefixed = stem.strip_prefix("lib");

    [Some(stem), unprefixed]
        .into_iter()
        .flatten()
        .map(|name| dir.join(format!("{name}.d")))
        .find(|candidate| candidate.exists())
}

fn is_hash(text: &str) -> bool {
    text.len() == HASH_LEN && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

// Cargo before 1.100 puts units in `<profile>/deps`; from 1.100 on, each unit has its own
// `<profile>/build/<package>/<hash>/out`.
fn is_unit_dir(dir: &Path) -> bool {
    fn name(path: Option<&Path>) -> Option<&str> {
        path?.file_name()?.to_str()
    }

    let parent = dir.parent();
    let great_grandparent = parent.and_then(Path::parent).and_then(Path::parent);

    match name(Some(dir)) {
        Some("deps") => true,
        Some("out") => {
            name(parent).is_some_and(is_hash) && name(great_grandparent) == Some("build")
        }
        _ => false,
    }
}

fn unit_out_dirs(profile_dir: &Path) -> Result<Vec<PathBuf>> {
    let build = profile_dir.join("build");
    let mut dirs = Vec::new();

    if !build.is_dir() {
        return Ok(dirs);
    }

    for package in
        fs::read_dir(&build).with_context(|| format!("cannot read {}", build.display()))?
    {
        let package = package?.path();

        if !package.is_dir() {
            continue;
        }

        for unit in
            fs::read_dir(&package).with_context(|| format!("cannot read {}", package.display()))?
        {
            let unit = unit?.path();
            let out = unit.join("out");

            // A build script's run unit may write any file into its out directory.
            if is_unit_dir(&out) && out.is_dir() && !unit.join("run").exists() {
                dirs.push(out);
            }
        }
    }

    Ok(dirs)
}

fn hardlink_twins(file: &Path) -> Result<Vec<PathBuf>> {
    use std::os::unix::fs::MetadataExt;

    let Ok(meta) = fs::symlink_metadata(file) else {
        return Ok(Vec::new());
    };
    let Some(parent) = file.parent() else {
        return Ok(Vec::new());
    };
    let profile_dir = match parent.file_name().and_then(OsStr::to_str) {
        Some("examples") => parent.parent().unwrap_or(parent),
        _ => parent,
    };
    let identity = (meta.dev(), meta.ino());
    let mut twins = Vec::new();
    let mut dirs = vec![parent.to_path_buf(), parent.join("deps")];

    dirs.extend(unit_out_dirs(profile_dir)?);

    for dir in dirs {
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
        let deps = DepInfo::read(&file, Path::new("/ws/x")).unwrap();
        let recorded = BTreeSet::from([
            PathBuf::from("/ws/shared/greeting.txt"),
            PathBuf::from("/abs/p.rs"),
            PathBuf::from("/ws/x/src/lib.rs"),
            PathBuf::from("/ws/x/src/other.rs"),
        ]);

        assert_eq!(deps.named_among(&recorded).count(), 3);
        assert!(deps.contains(Path::new("/ws/shared/greeting.txt")));
        assert!(deps.contains(Path::new("/abs/p.rs")));
        assert!(deps.contains(Path::new("/ws/x/src/lib.rs")));
        assert!(!deps.contains(Path::new("/ws/x/src/other.rs")));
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

    fn unit_out(root: &Path, package: &str, hash: &str) -> PathBuf {
        let out = root.join(format!("target/debug/build/{package}/{hash}/out"));

        fs::create_dir_all(&out).unwrap();

        out
    }

    #[test]
    fn in_a_unit_directory_an_unhashed_build_script_or_cdylib_has_its_own_dep_info() {
        let dir = tempfile::tempdir().unwrap();
        let script_out = unit_out(dir.path(), "bs", HASHED);
        let script = script_out.join("build_script_build");
        let script_dep = script_out.join("build_script_build.d");
        let cdylib_out = unit_out(dir.path(), "dy", "fedcba9876543210");
        let cdylib = cdylib_out.join("libdy.so");
        let cdylib_dep = cdylib_out.join("dy.d");

        fs::write(&script_dep, "").unwrap();
        fs::write(&cdylib_dep, "").unwrap();

        assert_eq!(beside(&script), Some(script_dep));
        assert_eq!(beside(&cdylib), Some(cdylib_dep));
    }

    #[test]
    fn in_a_unit_directory_a_hashed_test_or_proc_macro_has_its_own_dep_info() {
        let dir = tempfile::tempdir().unwrap();
        let out = unit_out(dir.path(), "macros", HASHED);
        let dep = out.join(format!("macros-{HASHED}.d"));

        fs::write(&dep, "").unwrap();

        assert_eq!(
            beside(&out.join(format!("libmacros-{HASHED}.so"))),
            Some(dep.clone())
        );
        assert_eq!(beside(&out.join(format!("macros-{HASHED}"))), Some(dep));
    }

    #[test]
    fn an_out_directory_outside_the_unit_layout_takes_no_unhashed_name() {
        let dir = tempfile::tempdir().unwrap();
        let script_out = dir
            .path()
            .join(format!("target/debug/build/bs-{HASHED}/out"));
        let unhashed_parent = dir.path().join("target/debug/build/bs/current/out");
        let outside_build = dir
            .path()
            .join(format!("target/debug/other/bs/{HASHED}/out"));

        for out in [&script_out, &unhashed_parent, &outside_build] {
            fs::create_dir_all(out).unwrap();
            fs::write(out.join("tool.d"), "").unwrap();

            assert_eq!(beside(&out.join("tool")), None, "{}", out.display());
        }
    }

    #[test]
    fn locate_follows_an_uplifted_binary_into_its_unit_directory() {
        let dir = tempfile::tempdir().unwrap();
        let stale = unit_out(dir.path(), "app", "fedcba9876543210");

        fs::write(stale.join("app"), "old").unwrap();
        fs::write(stale.join("app.d"), "").unwrap();

        let out = unit_out(dir.path(), "app", HASHED);
        let built = out.join("app");
        let dep = out.join("app.d");
        let uplifted = dir.path().join("target/debug/app");

        fs::write(&built, "bin").unwrap();
        fs::write(&dep, "").unwrap();
        fs::hard_link(&built, &uplifted).unwrap();
        fs::write(dir.path().join("target/debug/app.d"), "").unwrap();

        assert_eq!(locate(&[uplifted]).unwrap(), Some(dep));
    }

    #[test]
    fn locate_follows_an_uplifted_example_or_proc_macro_into_its_unit_directory() {
        let dir = tempfile::tempdir().unwrap();
        let example_out = unit_out(dir.path(), "leaf", HASHED);
        let example = example_out.join("ex");
        let example_dep = example_out.join("ex.d");
        let examples = dir.path().join("target/debug/examples");
        let macro_out = unit_out(dir.path(), "macros", "fedcba9876543210");
        let proc_macro = macro_out.join("libmacros-fedcba9876543210.so");
        let macro_dep = macro_out.join("macros-fedcba9876543210.d");
        let uplifted_macro = dir.path().join("target/debug/libmacros.so");

        fs::write(&example, "bin").unwrap();
        fs::write(&example_dep, "").unwrap();
        fs::create_dir_all(&examples).unwrap();
        fs::hard_link(&example, examples.join("ex")).unwrap();
        fs::write(&proc_macro, "so").unwrap();
        fs::write(&macro_dep, "").unwrap();
        fs::hard_link(&proc_macro, &uplifted_macro).unwrap();

        assert_eq!(locate(&[examples.join("ex")]).unwrap(), Some(example_dep));
        assert_eq!(locate(&[uplifted_macro]).unwrap(), Some(macro_dep));
    }

    #[test]
    fn locate_ignores_files_in_the_out_directory_of_a_build_script_run() {
        let dir = tempfile::tempdir().unwrap();
        let hashed = dir.path().join(format!("target/debug/app-{HASHED}"));
        let run_out = unit_out(dir.path(), "bs", "fedcba9876543210");
        let planted = run_out.join("app");

        fs::create_dir_all(run_out.parent().unwrap().join("run")).unwrap();
        fs::write(&hashed, "bin").unwrap();
        fs::hard_link(&hashed, &planted).unwrap();
        fs::write(run_out.join("app.d"), "").unwrap();

        assert_eq!(locate(&[hashed]).unwrap(), None);
    }
}
