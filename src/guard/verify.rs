//! The verify step: fails when cargo reported a unit as fresh although one of its inputs changed.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::io::BufReader;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use cargo_metadata::{Artifact, BuildScript, Message, PackageId};

use super::BASE_NONE_HINT;
use super::build_script::ExecutedBuildScript;
use super::dep_info::DepInfo;
use super::normalize::normalize;
use super::state::{Stamp, State};

const NO_MESSAGES: &str = "no cargo messages were captured; pass --cargo-message-format json-render-diagnostics to nextest or --message-format json-render-diagnostics to cargo";
const CARGO_REASONS: [&str; 2] = ["compiler-artifact", "build-script-executed"];

struct CargoMessages {
    artifacts: Vec<Artifact>,
    scripts: Vec<BuildScript>,
}

struct Verifier<'a> {
    state: &'a State,
    stamp: &'a Stamp,
    recorded: BTreeSet<PathBuf>,
}

/// Checks cargo's messages against the recorded paths and creates the empty `output` file when they agree.
///
/// # Errors
///
/// Fails when the state file is missing or not stamped, when no cargo messages were captured, when
/// a cargo message cannot be read, when no unit of the workspace was reported, or when any local
/// unit or build script could not have seen a recorded change.
pub(crate) fn verify(state: &Path, messages: &Path, output: &Path) -> Result<()> {
    let state = State::read(state)?;
    let verifier = Verifier::new(&state)?;
    let cargo = CargoMessages::read(messages)?;
    let local_units: Vec<&Artifact> = cargo
        .artifacts
        .iter()
        .filter(|artifact| verifier.is_local(artifact))
        .collect();

    if local_units.is_empty() {
        bail!(
            "{NO_MESSAGES}: {} names no unit of the workspace in {}",
            messages.display(),
            verifier.stamp.workspace_root.display()
        );
    }

    let mut failures = Vec::new();

    for artifact in local_units.iter().filter(|artifact| artifact.fresh) {
        match verifier.check_unit(artifact) {
            Ok(found) => failures.extend(found),
            Err(error) => failures.push(format!("{}: {error:#}", label(artifact))),
        }
    }

    failures.extend(verifier.check_build_scripts(&cargo.scripts, &local_units));

    if !failures.is_empty() {
        for failure in &failures {
            eprintln!("crane-cargo guard: {failure}");
        }

        bail!(
            "the guard found {} problems; the run did not compile every changed input; {BASE_NONE_HINT}",
            failures.len()
        );
    }

    File::create(output).with_context(|| format!("cannot create {}", output.display()))?;
    eprintln!(
        "crane-cargo guard: checked {} local units, {} fresh",
        local_units.len(),
        local_units.iter().filter(|artifact| artifact.fresh).count()
    );

    Ok(())
}

fn label(artifact: &Artifact) -> String {
    format!("{} ({})", artifact.target.name, artifact.package_id.repr)
}

impl CargoMessages {
    fn read(path: &Path) -> Result<Self> {
        let file = File::open(path)
            .with_context(|| format!("{NO_MESSAGES}: cannot open {}", path.display()))?;
        let mut cargo = Self {
            artifacts: Vec::new(),
            scripts: Vec::new(),
        };

        for message in Message::parse_stream(BufReader::new(file)) {
            match message.with_context(|| format!("cannot read {}", path.display()))? {
                Message::CompilerArtifact(artifact) => cargo.artifacts.push(artifact),
                Message::BuildScriptExecuted(script) => cargo.scripts.push(script),
                Message::TextLine(line) if is_cargo_message(&line) => {
                    bail!("cannot read the cargo message {line} in {}", path.display())
                }
                _ => {}
            }
        }

        if cargo.artifacts.is_empty() {
            bail!(
                "{NO_MESSAGES}: {} has no compiler artifacts",
                path.display()
            );
        }

        Ok(cargo)
    }
}

fn is_cargo_message(line: &str) -> bool {
    serde_json::from_str::<serde_json::Value>(line).is_ok_and(|value| {
        value
            .get("reason")
            .and_then(serde_json::Value::as_str)
            .is_some_and(|reason| CARGO_REASONS.contains(&reason))
    })
}

impl<'a> Verifier<'a> {
    fn new(state: &'a State) -> Result<Self> {
        Ok(Self {
            state,
            stamp: state.stamp_info()?,
            recorded: state.recorded(),
        })
    }

    fn is_local(&self, artifact: &Artifact) -> bool {
        let manifest = artifact.manifest_path.as_std_path();

        self.stamp
            .members
            .iter()
            .any(|member| member.id == artifact.package_id)
            || manifest.starts_with(&self.stamp.workspace_root)
            || manifest.starts_with(&self.state.top)
    }

    fn check_unit(&self, artifact: &Artifact) -> Result<Vec<String>> {
        let label = label(artifact);
        let filenames: Vec<PathBuf> = artifact
            .filenames
            .iter()
            .map(|file| file.as_std_path().to_path_buf())
            .collect();
        let Some(deps) = DepInfo::find(&filenames, &self.stamp.workspace_root)? else {
            return Ok(vec![format!(
                "{label}: reported fresh but no dep-info file was found, so its inputs are unknown"
            )]);
        };
        let mut failures: Vec<String> = deps
            .named_among(&self.recorded)
            .map(|path| {
                format!(
                    "{label}: reported fresh although its input {} changed",
                    path.display()
                )
            })
            .collect();

        if self.stamp.stamped.covers(&artifact.package_id) {
            failures.push(format!(
                "{label}: reported fresh although its package was stamped"
            ));
        }

        let source = normalize(
            &self.stamp.workspace_root,
            artifact.target.src_path.as_std_path(),
        );

        if !deps.contains(&source) {
            failures.push(format!(
                "the dep-info of {label} does not name its own source; the guard cannot read its paths"
            ));
        }

        Ok(failures)
    }

    fn check_build_scripts(
        &self,
        scripts: &[BuildScript],
        local_units: &[&Artifact],
    ) -> Vec<String> {
        let package_dirs: BTreeMap<&PackageId, &Path> = local_units
            .iter()
            .filter_map(|artifact| {
                let dir = artifact.manifest_path.as_std_path().parent()?;

                Some((&artifact.package_id, dir))
            })
            .collect();
        let mut failures = Vec::new();

        for script in scripts {
            let local = package_dirs.get(&script.package_id).copied().or_else(|| {
                self.stamp
                    .members
                    .iter()
                    .find(|member| member.id == script.package_id)
                    .map(|member| member.dir.as_path())
            });
            let Some(dir) = local else {
                continue;
            };
            let result = ExecutedBuildScript {
                out_dir: script.out_dir.as_std_path(),
                package_dir: dir,
            }
            .rerun_failure(&self.stamp.members, &self.recorded, self.stamp.time);

            match result {
                Ok(None) => {}
                Ok(Some(failure)) => failures.push(failure),
                Err(error) => failures.push(format!(
                    "the build script of {}: {error:#}",
                    script.package_id.repr
                )),
            }
        }

        failures
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::time::{Duration, SystemTime};

    use serde_json::{Value, json};

    use super::super::state::Stamped;
    use super::*;
    use crate::workspace;

    const HASH: &str = "0123456789abcdef";

    struct Fixture {
        dir: tempfile::TempDir,
        root: PathBuf,
    }

    impl Fixture {
        fn new() -> Self {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path().join("ws");
            fs::create_dir_all(root.join("target/debug/deps")).unwrap();

            Self { dir, root }
        }

        fn package_id(&self, name: &str) -> PackageId {
            workspace::package_id(&format!(
                "path+file://{}/crates/{name}#0.1.0",
                self.root.display()
            ))
        }

        fn dep_info(&self, name: &str, deps: &str) {
            let file = self.root.join(format!("target/debug/deps/{name}-{HASH}.d"));
            fs::write(file, format!("x: {deps}\n")).unwrap();
        }

        fn unit(&self, name: &str, fresh: bool) -> Value {
            json!({
                "reason": "compiler-artifact",
                "package_id": self.package_id(name).repr,
                "manifest_path": self.root.join(format!("crates/{name}/Cargo.toml")),
                "target": {
                    "kind": ["lib"],
                    "crate_types": ["lib"],
                    "name": name,
                    "src_path": self.root.join(format!("crates/{name}/src/lib.rs")),
                    "edition": "2021",
                    "doc": true,
                    "doctest": true,
                    "test": true,
                },
                "profile": {
                    "opt_level": "0",
                    "debuginfo": 2,
                    "debug_assertions": true,
                    "overflow_checks": true,
                    "test": false,
                },
                "features": [],
                "filenames": [self.root.join(format!("target/debug/deps/lib{name}-{HASH}.rlib"))],
                "executable": null,
                "fresh": fresh,
            })
        }

        fn artifact(&self, name: &str, fresh: bool) -> String {
            self.unit(name, fresh).to_string()
        }

        fn script(&self, name: &str) -> String {
            let out_dir = self.root.join(format!("target/debug/build/{name}-1/out"));
            fs::create_dir_all(&out_dir).unwrap();

            self.script_message(name, &out_dir)
        }

        fn script_message(&self, name: &str, out_dir: &Path) -> String {
            json!({
                "reason": "build-script-executed",
                "package_id": self.package_id(name).repr,
                "linked_libs": [],
                "linked_paths": [],
                "cfgs": [],
                "env": [],
                "out_dir": out_dir,
            })
            .to_string()
        }

        fn unit_in_layout(&self, name: &str, deps: &str) -> String {
            let out = self
                .root
                .join(format!("target/debug/build/{name}/{HASH}/out"));

            fs::create_dir_all(&out).unwrap();
            fs::write(out.join(format!("{name}-{HASH}.d")), format!("x: {deps}\n")).unwrap();
            let mut unit = self.unit(name, true);
            unit["filenames"] = json!([out.join(format!("lib{name}-{HASH}.rlib"))]);

            unit.to_string()
        }

        fn script_in_layout(&self, name: &str, stdout: &str) -> String {
            let unit_dir = self
                .root
                .join(format!("target/debug/build/{name}/fedcba9876543210"));
            let out_dir = unit_dir.join("out");

            fs::create_dir_all(&out_dir).unwrap();
            fs::create_dir_all(unit_dir.join("run")).unwrap();
            fs::write(unit_dir.join("run/stdout"), stdout).unwrap();

            self.script_message(name, &out_dir)
        }

        fn state(&self, changed: &[&str], stamped: &[&str], whole_tree: bool) -> State {
            State {
                top: self.root.clone(),
                changed: changed.iter().map(|path| self.root.join(path)).collect(),
                stamp: Some(Stamp {
                    time: SystemTime::UNIX_EPOCH + Duration::from_secs(1_000),
                    workspace_root: self.root.clone(),
                    target_dir: self.root.join("target"),
                    members: Vec::new(),
                    stamped: Stamped {
                        packages: stamped.iter().map(|name| self.package_id(name)).collect(),
                        whole_tree,
                    },
                }),
                ..State::default()
            }
        }

        fn run(&self, state: &State, lines: &[String]) -> (Result<()>, PathBuf) {
            let state_dir = self.dir.path().join("state");
            state.write(&state_dir).unwrap();
            let messages = self.dir.path().join("messages.jsonl");
            fs::write(&messages, lines.join("\n")).unwrap();
            let output = self.dir.path().join("out/ok");
            fs::create_dir_all(output.parent().unwrap()).unwrap();

            (verify(&state_dir, &messages, &output), output)
        }

        fn clean_unit(&self) -> String {
            self.dep_info("leaf", "crates/leaf/src/lib.rs crates/leaf/data.txt");

            self.artifact("leaf", true)
        }
    }

    fn failure_text(result: Result<()>) -> String {
        format!("{:#}", result.unwrap_err())
    }

    #[test]
    fn a_clean_run_passes_and_creates_an_empty_output() {
        let fixture = Fixture::new();
        let unit = fixture.clean_unit();
        let (result, output) =
            fixture.run(&fixture.state(&["crates/other/x.rs"], &[], false), &[unit]);

        result.unwrap();
        assert_eq!(fs::metadata(output).unwrap().len(), 0);
    }

    #[test]
    fn a_fresh_unit_that_reads_a_recorded_path_fails() {
        let fixture = Fixture::new();
        let unit = fixture.clean_unit();
        let state = fixture.state(&["crates/leaf/data.txt"], &[], false);
        let (result, output) = fixture.run(&state, &[unit]);

        assert!(failure_text(result).contains("problems"));
        assert!(!output.exists());
    }

    #[test]
    fn a_unit_with_an_old_style_package_id_is_still_local() {
        let fixture = Fixture::new();
        fixture.dep_info("leaf", "crates/leaf/src/lib.rs crates/leaf/data.txt");
        let mut unit = fixture.unit("leaf", true);
        unit["package_id"] = json!(format!(
            "leaf 0.1.0 (path+file://{}/crates/leaf)",
            fixture.root.display()
        ));
        let state = fixture.state(&["crates/leaf/data.txt"], &[], false);

        assert!(failure_text(fixture.run(&state, &[unit.to_string()]).0).contains("problems"));
    }

    #[test]
    fn messages_without_a_unit_of_the_workspace_fail() {
        let fixture = Fixture::new();
        let mut unit = fixture.unit("dep", true);
        unit["package_id"] = json!("registry+https://example.org/index#dep@1.0.0");
        unit["manifest_path"] = json!("/nix/store/vendor/dep/Cargo.toml");
        let (result, output) = fixture.run(&fixture.state(&[], &[], false), &[unit.to_string()]);

        assert!(failure_text(result).contains("names no unit of the workspace"));
        assert!(!output.exists());
    }

    #[test]
    fn an_unreadable_compiler_artifact_line_fails() {
        let fixture = Fixture::new();
        let unit = fixture.clean_unit();
        let broken = json!({"reason": "compiler-artifact", "package_id": "leaf"}).to_string();
        let (result, output) = fixture.run(&fixture.state(&[], &[], false), &[unit, broken]);

        assert!(failure_text(result).contains("cannot read the cargo message"));
        assert!(!output.exists());
    }

    #[test]
    fn a_rebuilt_unit_that_reads_a_recorded_path_passes() {
        let fixture = Fixture::new();
        fixture.dep_info("leaf", "crates/leaf/src/lib.rs crates/leaf/data.txt");
        let unit = fixture.artifact("leaf", false);
        let state = fixture.state(&["crates/leaf/data.txt"], &["leaf"], false);

        fixture.run(&state, &[unit]).0.unwrap();
    }

    #[test]
    fn a_fresh_unit_without_dep_info_fails() {
        let fixture = Fixture::new();
        let unit = fixture.artifact("leaf", true);
        let (result, output) = fixture.run(&fixture.state(&[], &[], false), &[unit]);

        assert!(result.is_err());
        assert!(!output.exists());
    }

    #[test]
    fn a_fresh_unit_of_a_stamped_package_fails() {
        let fixture = Fixture::new();
        let unit = fixture.clean_unit();

        assert!(
            fixture
                .run(&fixture.state(&[], &["leaf"], false), &[unit])
                .0
                .is_err()
        );
    }

    #[test]
    fn a_fresh_unit_after_a_whole_tree_stamp_fails() {
        let fixture = Fixture::new();
        let unit = fixture.clean_unit();

        assert!(
            fixture
                .run(&fixture.state(&[], &[], true), &[unit])
                .0
                .is_err()
        );
    }

    #[test]
    fn a_dep_info_that_misses_its_own_source_fails() {
        let fixture = Fixture::new();
        fixture.dep_info("leaf", "crates/leaf/other.rs");
        let unit = fixture.artifact("leaf", true);
        let (result, _) = fixture.run(&fixture.state(&[], &[], false), &[unit]);

        assert!(failure_text(result).contains("problems"));
    }

    #[test]
    fn a_build_script_that_watches_a_deleted_file_must_have_run() {
        let fixture = Fixture::new();
        let unit = fixture.clean_unit();
        let script = fixture.script("leaf");
        let script_dir = fixture.root.join("target/debug/build/leaf-1");
        fs::write(script_dir.join("output"), "cargo:rerun-if-changed=data\n").unwrap();
        let mut state = fixture.state(&[], &[], false);
        state
            .deleted
            .insert(fixture.root.join("crates/leaf/data/old.txt"));
        let (result, output) = fixture.run(&state, &[unit, script]);

        assert!(result.is_err());
        assert!(!output.exists());
    }

    #[test]
    fn a_fresh_unit_and_build_script_in_the_unit_layout_pass() {
        let fixture = Fixture::new();
        let unit = fixture.unit_in_layout("leaf", "crates/leaf/src/lib.rs crates/leaf/data.txt");
        let script = fixture.script_in_layout("leaf", "cargo::rerun-if-changed=data\n");
        let state = fixture.state(&["crates/other/x.rs"], &[], false);
        let (result, output) = fixture.run(&state, &[unit, script]);

        result.unwrap();
        assert!(output.exists());
    }

    #[test]
    fn in_the_unit_layout_a_build_script_that_watched_a_deleted_file_must_have_run() {
        let fixture = Fixture::new();
        let unit = fixture.unit_in_layout("leaf", "crates/leaf/src/lib.rs");
        let script = fixture.script_in_layout("leaf", "cargo::rerun-if-changed=data\n");
        let mut state = fixture.state(&[], &[], false);
        state
            .deleted
            .insert(fixture.root.join("crates/leaf/data/old.txt"));
        let (result, output) = fixture.run(&state, &[unit, script]);

        assert!(failure_text(result).contains("problems"));
        assert!(!output.exists());
    }

    #[test]
    fn missing_cargo_messages_fail() {
        let fixture = Fixture::new();
        let state = fixture.state(&[], &[], false);
        let (result, output) = fixture.run(&state, &["not json at all".to_owned()]);

        assert!(failure_text(result).contains("json-render-diagnostics"));
        assert!(!output.exists());
    }

    #[test]
    fn a_missing_messages_file_fails() {
        let fixture = Fixture::new();
        let state_dir = fixture.dir.path().join("state");
        fixture.state(&[], &[], false).write(&state_dir).unwrap();
        let error = verify(
            &state_dir,
            &fixture.dir.path().join("absent"),
            &fixture.dir.path().join("ok"),
        );

        assert!(failure_text(error).contains("json-render-diagnostics"));
    }

    #[test]
    fn a_missing_state_fails_before_anything_is_created() {
        let fixture = Fixture::new();
        let output = fixture.dir.path().join("ok");
        let error = verify(
            &fixture.dir.path().join("state"),
            &fixture.dir.path().join("m"),
            &output,
        );

        assert!(failure_text(error).contains("the guard's state is missing"));
        assert!(!output.exists());
    }

    #[test]
    fn a_state_without_stamp_fails() {
        let fixture = Fixture::new();
        let state_dir = fixture.dir.path().join("state");
        State::default().write(&state_dir).unwrap();
        let output = fixture.dir.path().join("ok");
        let error = verify(&state_dir, &fixture.dir.path().join("m"), &output);

        assert!(failure_text(error).contains("the guard's state is missing"));
    }
}
