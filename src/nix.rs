//! Everything `crane-cargo` asks of the `nix` command, and the Nix text it writes.

use std::fs;
use std::path::{Component, PathBuf};
use std::process::{Command, Stdio};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

use crate::process;
use crate::request::{self, Request};

const STORE_DIR: &str = "/nix/store/";
const STORE_HASH_LEN: usize = 32;

/// A store derivation path: `/nix/store/<hash>-<name>.drv`.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String")]
pub(crate) struct Derivation(String);

#[cfg(test)]
impl Derivation {
    /// A derivation named `name` whose hash repeats `digit`.
    pub(crate) fn repeating(digit: char, name: &str) -> Self {
        Self(format!(
            "{STORE_DIR}{}-{name}.drv",
            digit.to_string().repeat(STORE_HASH_LEN)
        ))
    }
}

impl Derivation {
    fn installable(&self) -> String {
        format!("{}^*", self.0)
    }

    /// Whether every output of the derivation is in the store.
    pub(crate) fn outputs_valid(&self) -> bool {
        Command::new("nix")
            .arg("path-info")
            .arg(self.installable())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|status| status.success())
    }

    /// The path without the store directory: `<hash>-<name>.drv`.
    pub(crate) fn file_name(&self) -> &str {
        self.0
            .strip_prefix(STORE_DIR)
            .expect("a derivation path starts with the store directory")
    }

    /// The name of the derivation, without hash and `.drv`.
    pub(crate) fn name(&self) -> &str {
        self.file_name()
            .get(STORE_HASH_LEN + 1..)
            .and_then(|rest| rest.strip_suffix(".drv"))
            .expect("a derivation path ends in -<name>.drv")
    }
}

impl TryFrom<String> for Derivation {
    type Error = anyhow::Error;

    /// Accepts `text` only when it is `/nix/store/<32 lowercase letters or digits>-<name>.drv`.
    fn try_from(text: String) -> Result<Self> {
        let valid = text
            .strip_prefix(STORE_DIR)
            .and_then(|rest| rest.split_at_checked(STORE_HASH_LEN))
            .and_then(|(hash, name)| {
                let name = name.strip_prefix('-')?.strip_suffix(".drv")?;

                Some(
                    hash.chars()
                        .all(|c| c.is_ascii_digit() || c.is_ascii_lowercase())
                        && !name.is_empty()
                        && !name.contains('/'),
                )
            })
            .unwrap_or(false);

        if !valid {
            bail!("not a derivation path: {text:?}");
        }

        Ok(Self(text))
    }
}

/// What `plan` answers for a request.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Plan {
    pub(crate) runs: Vec<Derivation>,
    pub(crate) artifacts: Option<Derivation>,
    pub(crate) notes: Vec<String>,
    pub(crate) profile_dir: String,
    pub(crate) source_entries: Vec<PathBuf>,
    pub(crate) workspace_base: bool,
    pub(crate) tree_base: Option<Derivation>,
}

/// Whether a build leaves a link to its output.
pub(crate) enum OutLink {
    None,
    Root(PathBuf),
}

/// Whether a build uses the existing output or compares a rebuild with it.
#[derive(Clone, Copy)]
pub(crate) enum Mode {
    Build,
    Rebuild,
}

impl Plan {
    /// Evaluates the plan of `request` for `system`.
    ///
    /// # Errors
    ///
    /// Fails when `nix eval` fails or its answer is not a valid plan.
    pub(crate) fn evaluate(system: &str, request: &Request) -> Result<Self> {
        let attribute = format!(".#legacyPackages.{system}.crane-cargo.plan");
        let output = process::stdout(
            Command::new("nix")
                .args(["eval", "--json", &attribute, "--apply"])
                .arg(apply_expression(request)),
        )?;
        let plan: Self = serde_json::from_slice(&output).context("cannot read the plan")?;
        plan.validate()?;

        Ok(plan)
    }

    // The plan comes from the repository's own flake, so each field is
    // checked before the binary uses it.
    fn validate(&self) -> Result<()> {
        if !request::is_name(&self.profile_dir) {
            bail!(
                "plan field profileDir is not one plain name: {:?}",
                self.profile_dir
            );
        }

        for entry in &self.source_entries {
            let escapes =
                entry.is_absolute() || entry.components().any(|c| c == Component::ParentDir);
            if entry.as_os_str().is_empty() || escapes {
                bail!("plan field sourceEntries holds an unusable path: {entry:?}");
            }
        }

        Ok(())
    }
}

fn escape_string(text: &str) -> String {
    text.replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace("${", "\\${")
}

fn request_expression(request: &Request) -> String {
    let json = serde_json::to_string(request).expect("a request always serialises");

    format!("builtins.fromJSON \"{}\"", escape_string(&json))
}

fn apply_expression(request: &Request) -> String {
    format!(
        "plan: let p = plan ({}); in {{ runs = map (r: r.drvPath) p.runs; \
         artifacts = if p.artifacts == null then null else p.artifacts.drvPath; \
         treeBase = if p.treeBase == null then null else p.treeBase.drvPath; \
         inherit (p) notes profileDir sourceEntries workspaceBase; }}",
        request_expression(request)
    )
}

/// The locked flake reference of `revision` in the flake at `url`.
pub(crate) fn flake_reference(url: &str, revision: &str) -> String {
    let separator = if url.contains('?') { '&' } else { '?' };

    format!("{url}{separator}rev={revision}")
}

/// The system the plan is evaluated for.
pub(crate) fn system() -> Result<String> {
    let output = process::stdout(Command::new("nix").args(["config", "show", "system"]))?;

    Ok(process::text(&output))
}

/// The resolved flake reference of the flake in the working directory.
pub(crate) fn resolved_url() -> Result<String> {
    let output = process::stdout(Command::new("nix").args(["flake", "metadata", "--json", "."]))?;
    let metadata: serde_json::Value =
        serde_json::from_slice(&output).context("cannot read the flake metadata")?;

    metadata["resolvedUrl"]
        .as_str()
        .map(str::to_owned)
        .context("the flake metadata has no resolvedUrl")
}

/// Builds the derivations with live logs and returns their output paths.
pub(crate) fn build(
    derivations: &[Derivation],
    mode: Mode,
    out_link: &OutLink,
) -> Result<Vec<PathBuf>> {
    let mut command = Command::new("nix");
    command.args(["build", "-L", "--print-out-paths"]);

    if matches!(mode, Mode::Rebuild) {
        command.arg("--rebuild");
    }

    match out_link {
        OutLink::None => command.arg("--no-link"),
        OutLink::Root(link) => {
            if let Some(parent) = link.parent() {
                fs::create_dir_all(parent)
                    .with_context(|| format!("cannot create {}", parent.display()))?;
            }

            command.arg("--out-link").arg(link)
        }
    };

    let paths =
        process::stdout_live(command.args(derivations.iter().map(Derivation::installable)))?;

    Ok(process::text(&paths).lines().map(PathBuf::from).collect())
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use serde_json::json;

    use super::{
        Derivation, Plan, apply_expression, escape_string, flake_reference, request_expression,
    };
    use crate::request::{Base, Request, Subcommand};
    use crate::working_tree::Commit;

    fn request(cargo_args: Vec<String>) -> Request {
        Request {
            subcommand: Subcommand::Test,
            profile: "dev".into(),
            cargo_args,
            doctest_args: None,
            base: Some(Base {
                flake: "git+file:///r?rev=1".into(),
                revision: Commit::repeating('1'),
            }),
        }
    }

    fn plan() -> Plan {
        Plan {
            runs: vec![Derivation::repeating('a', "x")],
            artifacts: Some(Derivation::repeating('0', "y-1.0")),
            notes: Vec::new(),
            profile_dir: "debug".into(),
            source_entries: vec!["src".into(), "Cargo.toml".into()],
            workspace_base: false,
            tree_base: None,
        }
    }

    #[test]
    fn escapes_backslash_quote_and_interpolation() {
        assert_eq!(escape_string(r#"a\b"c${d}$e"#), r#"a\\b\"c\${d}$e"#);
        assert_eq!(escape_string("$${x}"), "$\\${x}");
        assert_eq!(escape_string(r"\${"), r"\\\${");
    }

    #[test]
    fn request_with_hostile_filter_stays_inside_the_string() {
        let nix = request_expression(&request(vec!["-E".into(), r#"x" + ${y} + "\"#.into()]));
        let inner = nix
            .strip_prefix("builtins.fromJSON \"")
            .and_then(|rest| rest.strip_suffix('"'))
            .expect("wrapped in fromJSON");
        let unescaped = inner
            .replace("\\\\", "")
            .replace("\\\"", "")
            .replace("\\${", "");

        assert!(!unescaped.contains('"'));
        assert!(!unescaped.contains("${"));
        assert!(inner.contains("cargoArgs") && inner.contains("doctestArgs"));
        assert!(!inner.contains("revision"));
    }

    #[test]
    fn apply_expression_projects_derivation_paths() {
        let expression = apply_expression(&request(Vec::new()));

        assert!(expression.starts_with("plan: let p = plan (builtins.fromJSON \""));
        assert!(expression.contains("map (r: r.drvPath) p.runs"));
        assert!(expression.contains("if p.artifacts == null then null else p.artifacts.drvPath"));
        assert!(expression.contains("if p.treeBase == null then null else p.treeBase.drvPath"));
    }

    #[test]
    fn flake_reference_appends_with_question_mark_or_ampersand() {
        assert_eq!(
            flake_reference("git+file:///r", "abc"),
            "git+file:///r?rev=abc"
        );
        assert_eq!(
            flake_reference("git+file:///r?dir=sub", "abc"),
            "git+file:///r?dir=sub&rev=abc"
        );
    }

    #[test]
    fn installable_selects_every_output() {
        assert_eq!(
            Derivation::repeating('a', "a").installable(),
            format!("/nix/store/{}-a.drv^*", "a".repeat(32))
        );
    }

    #[test]
    fn derivation_paths_are_checked_strictly() {
        let hash = "a".repeat(32);
        let accepts = |text: &str| Derivation::try_from(text.to_owned()).is_ok();

        assert!(accepts(&format!("/nix/store/{hash}-x.drv")));
        assert!(!accepts(&format!("/nix/store/{hash}-x")));
        assert!(!accepts(&format!("/nix/store/{hash}-.drv")));
        assert!(!accepts(&format!("/nix/store/{hash}-a/b.drv")));
        assert!(!accepts(&format!("/nix/store/{}-x.drv", "A".repeat(32))));
        assert!(!accepts(&format!("/nix/store/{}-x.drv", "a".repeat(31))));
        assert!(!accepts(&format!("/tmp/{hash}-x.drv")));
        assert!(!accepts("é"));
    }

    #[test]
    fn a_good_plan_validates() {
        plan().validate().expect("valid");
    }

    #[test]
    fn a_plan_may_have_no_artifacts() {
        let plan: Plan = serde_json::from_value(json!({
            "runs": [],
            "artifacts": null,
            "notes": [],
            "profileDir": "debug",
            "sourceEntries": [],
            "workspaceBase": false,
            "treeBase": null,
        }))
        .expect("a null artifacts field is accepted");

        assert_eq!(plan.artifacts, None);
        plan.validate().expect("valid");
    }

    #[test]
    fn each_plan_field_is_checked() {
        let mut dir = plan();
        dir.profile_dir = "../x".into();
        let mut nested = plan();
        nested.profile_dir = "a/b".into();
        let mut absolute = plan();
        absolute.source_entries.push("/etc".into());
        let mut parent = plan();
        parent.source_entries.push("a/../../b".into());
        let mut empty = plan();
        empty.source_entries.push(PathBuf::new());

        for (field, bad) in [
            ("profileDir", dir),
            ("profileDir", nested),
            ("sourceEntries", absolute),
            ("sourceEntries", parent),
            ("sourceEntries", empty),
        ] {
            let message = bad.validate().expect_err("invalid").to_string();

            assert!(message.contains(field), "{field}: {message}");
        }

        let good = format!("/nix/store/{}-x.drv", "a".repeat(32));
        let from = |runs: &str, artifacts: &str| {
            serde_json::from_value::<Plan>(json!({
                "runs": [runs],
                "artifacts": artifacts,
                "notes": [],
                "profileDir": "debug",
                "sourceEntries": [],
                "workspaceBase": false,
                "treeBase": null,
            }))
        };

        for (value, bad) in [
            ("/tmp/x.drv", from("/tmp/x.drv", &good)),
            ("x", from(&good, "x")),
        ] {
            let message = bad.expect_err("invalid").to_string();

            assert!(
                message.contains("not a derivation path"),
                "{value}: {message}"
            );
            assert!(message.contains(value), "{value}: {message}");
        }
    }
}
