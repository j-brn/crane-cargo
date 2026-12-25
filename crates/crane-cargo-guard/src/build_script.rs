//! The build-script check of verify: a script that watches a recorded path must have run again.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use anyhow::{Context, Result};
use crane_cargo_members::Member;

use super::normalize::normalize;

/// A package's build script as cargo executed it.
pub(crate) struct ExecutedBuildScript<'a> {
    /// The script's `OUT_DIR`.
    pub(crate) out_dir: &'a Path,
    /// The directory of the package the script belongs to.
    pub(crate) package_dir: &'a Path,
}

impl ExecutedBuildScript<'_> {
    /// Describes the failure when the script watched a recorded path but did not run after stamp.
    ///
    /// The parent of `out_dir` holds `output` and `invoked.timestamp` in
    /// cargo's layout before 1.100, and `run/stdout` and `run/invoked.timestamp` from 1.100 on. A
    /// script without `rerun-if` directives watches its package directory except the directories of
    /// `members` nested in it.
    ///
    /// # Errors
    ///
    /// Fails when the script's output file cannot be read.
    pub(crate) fn rerun_failure(
        &self,
        members: &[Member],
        recorded: &BTreeSet<PathBuf>,
        stamped_at: SystemTime,
    ) -> Result<Option<String>> {
        let package_dir = self.package_dir;
        let script_dir = self
            .out_dir
            .parent()
            .with_context(|| format!("{} has no parent directory", self.out_dir.display()))?;
        let unit_run_dir = script_dir.join("run");
        let (run_dir, output_name) = if unit_run_dir.is_dir() {
            (unit_run_dir, "stdout")
        } else {
            (script_dir.to_path_buf(), "output")
        };
        let output_file = run_dir.join(output_name);
        let output = fs::read_to_string(&output_file)
            .with_context(|| format!("cannot read {}", output_file.display()))?;
        let watched = watched_paths(&output, package_dir);
        let nested = |path: &Path| {
            members.iter().any(|member| {
                member.dir != package_dir
                    && member.dir.starts_with(package_dir)
                    && path.starts_with(&member.dir)
            })
        };
        let watches = |path: &Path| match &watched {
            Some(paths) => paths.iter().any(|watch| path.starts_with(watch)),
            None => path.starts_with(package_dir) && !nested(path),
        };

        let Some(hit) = recorded.iter().find(|path| watches(path)) else {
            return Ok(None);
        };

        let ran_after_stamp = fs::metadata(run_dir.join("invoked.timestamp"))
            .and_then(|meta| meta.modified())
            .is_ok_and(|invoked| invoked > stamped_at);

        Ok((!ran_after_stamp).then(|| {
            format!(
                "the build script of {} watches {} which changed, but it did not run again",
                package_dir.display(),
                hit.display()
            )
        }))
    }
}

fn watched_paths(output: &str, package_dir: &Path) -> Option<Vec<PathBuf>> {
    let mut watched = Vec::new();
    let mut has_directive = false;

    for line in output.lines() {
        let Some(directive) = line
            .strip_prefix("cargo::")
            .or_else(|| line.strip_prefix("cargo:"))
        else {
            continue;
        };

        match directive.split_once('=') {
            Some(("rerun-if-changed", path)) => {
                has_directive = true;
                watched.push(normalize(package_dir, Path::new(path)));
            }
            Some(("rerun-if-env-changed", _)) => has_directive = true,
            _ => {}
        }
    }

    has_directive.then_some(watched)
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::super::fixture::set_mtime;
    use super::*;

    const STAMPED_AT_SECS: u64 = 1_000;

    fn stamped_at() -> SystemTime {
        SystemTime::UNIX_EPOCH + Duration::from_secs(STAMPED_AT_SECS)
    }

    struct Script {
        _dir: tempfile::TempDir,
        out_dir: PathBuf,
        package_dir: PathBuf,
    }

    fn script(output: &str, invoked_secs: Option<u64>) -> Script {
        let dir = tempfile::tempdir().unwrap();
        let script_dir = dir.path().join("target/debug/build/pkg-1");
        let out_dir = script_dir.join("out");
        fs::create_dir_all(&out_dir).unwrap();
        fs::write(script_dir.join("output"), output).unwrap();

        if let Some(secs) = invoked_secs {
            set_mtime(&script_dir.join("invoked.timestamp"), secs);
        }

        Script {
            package_dir: dir.path().join("pkg"),
            out_dir,
            _dir: dir,
        }
    }

    fn failure(script: &Script, recorded: &str) -> Option<String> {
        let members = [Member::fixture(
            "nested",
            script.package_dir.join("nested"),
            true,
        )];
        let recorded = BTreeSet::from([script.package_dir.join(recorded)]);

        ExecutedBuildScript {
            out_dir: &script.out_dir,
            package_dir: &script.package_dir,
        }
        .rerun_failure(&members, &recorded, stamped_at())
        .unwrap()
    }

    #[test]
    fn a_deleted_file_in_a_watched_directory_needs_a_newer_invocation() {
        let script = script("cargo:rerun-if-changed=data\n", Some(1));

        assert!(failure(&script, "data/old.txt").is_some());
    }

    #[test]
    fn a_missing_invocation_timestamp_fails() {
        let script = script("cargo::rerun-if-changed=data\n", None);

        assert!(failure(&script, "data/old.txt").is_some());
    }

    #[test]
    fn a_newer_invocation_passes() {
        let script = script("cargo:rerun-if-changed=data\n", Some(STAMPED_AT_SECS + 5));

        assert!(failure(&script, "data/old.txt").is_none());
    }

    #[test]
    fn a_path_outside_the_watched_ones_needs_no_rerun() {
        let script = script("cargo:rerun-if-changed=data\n", Some(1));

        assert!(failure(&script, "src/lib.rs").is_none());
    }

    #[test]
    fn without_directives_the_whole_package_is_watched() {
        let script = script("cargo:rustc-cfg=foo\n", Some(1));

        assert!(failure(&script, "src/lib.rs").is_some());
    }

    #[test]
    fn without_directives_a_nested_member_is_not_watched() {
        let script = script("cargo:rustc-cfg=foo\n", Some(1));

        assert!(failure(&script, "nested/src/lib.rs").is_none());
    }

    #[test]
    fn a_watched_directory_covers_a_nested_member() {
        let script = script("cargo:rerun-if-changed=.\n", Some(1));

        assert!(failure(&script, "nested/src/lib.rs").is_some());
    }

    #[test]
    fn an_env_directive_alone_leaves_nothing_watched() {
        let script = script("cargo:rerun-if-env-changed=FOO\n", Some(1));

        assert!(failure(&script, "src/lib.rs").is_none());
    }

    fn unit_script(stdout: Option<&str>, invoked_secs: Option<u64>) -> Script {
        let dir = tempfile::tempdir().unwrap();
        let unit_dir = dir.path().join("target/debug/build/pkg/0123456789abcdef");
        let out_dir = unit_dir.join("out");
        let run_dir = unit_dir.join("run");

        fs::create_dir_all(&out_dir).unwrap();
        fs::create_dir_all(&run_dir).unwrap();

        if let Some(stdout) = stdout {
            fs::write(run_dir.join("stdout"), stdout).unwrap();
        }

        if let Some(secs) = invoked_secs {
            set_mtime(&run_dir.join("invoked.timestamp"), secs);
        }

        Script {
            package_dir: dir.path().join("pkg"),
            out_dir,
            _dir: dir,
        }
    }

    #[test]
    fn in_the_unit_layout_the_run_directory_holds_output_and_timestamp() {
        let stale = unit_script(Some("cargo::rerun-if-changed=data\n"), Some(1));
        let rerun = unit_script(
            Some("cargo::rerun-if-changed=data\n"),
            Some(STAMPED_AT_SECS + 5),
        );
        let unwatched = unit_script(Some("cargo::rerun-if-changed=data\n"), None);

        assert!(failure(&stale, "data/old.txt").is_some());
        assert!(failure(&rerun, "data/old.txt").is_none());
        assert!(failure(&unwatched, "src/lib.rs").is_none());
    }

    #[test]
    fn in_the_unit_layout_a_missing_stdout_file_is_an_error() {
        let script = unit_script(None, Some(STAMPED_AT_SECS + 5));

        fs::write(script.out_dir.parent().unwrap().join("output"), "").unwrap();

        let result = ExecutedBuildScript {
            out_dir: &script.out_dir,
            package_dir: &script.package_dir,
        }
        .rerun_failure(&[], &BTreeSet::new(), stamped_at());

        assert!(result.is_err());
    }

    #[test]
    fn a_missing_output_file_is_an_error() {
        let script = script("", None);
        fs::remove_file(script.out_dir.parent().unwrap().join("output")).unwrap();
        let result = ExecutedBuildScript {
            out_dir: &script.out_dir,
            package_dir: &script.package_dir,
        }
        .rerun_failure(&[], &BTreeSet::new(), stamped_at());

        assert!(result.is_err());
    }
}
