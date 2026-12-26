//! Everything `crane-cargo` asks of the `nix` command, and the Nix text it writes.

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::{Context, Result, bail};
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, PercentEncode, utf8_percent_encode};
use serde::{Deserialize, Serialize};

use crate::derivation::Derivation;
use crate::process;
use crate::request::{self, Request};

const CRANE_CARGO: &str = "lib.crane-cargo";
const REASON_LIMIT: usize = 200;
// Both sets keep what nix keeps, so the URL is the same text nix gives the flake.
const ENCODED_IN_PATH: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'.')
    .remove(b'_')
    .remove(b'~')
    .remove(b'/')
    .remove(b':')
    .remove(b'@');
const ENCODED_IN_QUERY: &AsciiSet = &ENCODED_IN_PATH.remove(b'?');

thread_local! {
    static VALID: RefCell<BTreeSet<Derivation>> = const { RefCell::new(BTreeSet::new()) };
}

// Only a valid answer is kept: a derivation that is not built yet may be
// built later in the call.
fn remember_valid(
    known: &mut BTreeSet<Derivation>,
    derivation: &Derivation,
    ask: impl FnOnce() -> bool,
) -> bool {
    if known.contains(derivation) {
        return true;
    }

    let valid = ask();

    if valid {
        known.insert(derivation.clone());
    }

    valid
}

impl Derivation {
    /// The argument that names every output of the derivation to nix.
    pub(crate) fn installable(&self) -> String {
        format!("{}^*", self.as_str())
    }

    /// Whether every output of the derivation is in the store. A valid
    /// answer is remembered for the rest of the call.
    pub(crate) fn outputs_valid(&self) -> bool {
        VALID.with_borrow_mut(|known| remember_valid(known, self, || self.outputs_valid_now()))
    }

    /// Whether every output of the derivation is in the store, asked of `nix`
    /// every time, without the remembered answers.
    pub(crate) fn outputs_valid_now(&self) -> bool {
        without_substituters("path-info")
            .arg(self.installable())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|status| status.success())
    }

    /// Whether the derivation file is in the store.
    pub(crate) fn exists(&self) -> bool {
        Path::new(self.as_str()).is_file()
    }
}

/// The command `nix <subcommand>` that asks the local store alone.
pub(crate) fn without_substituters(subcommand: &str) -> Command {
    let mut command = Command::new("nix");

    // With substituters nix asks every binary cache about what is not in the store.
    command.args([subcommand, "--option", "substituters", ""]);

    command
}

/// What `plan` answers for a request.
#[derive(Clone, Debug, Serialize, Deserialize)]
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

#[cfg(test)]
impl Plan {
    /// A plan with two derivations, no notes and no tree base.
    pub(crate) fn sample() -> Self {
        Self {
            runs: vec![Derivation::repeating('a', "x")],
            artifacts: Some(Derivation::repeating('0', "y-1.0")),
            notes: Vec::new(),
            profile_dir: "debug".into(),
            source_entries: vec!["src".into(), "Cargo.toml".into()],
            workspace_base: false,
            tree_base: None,
        }
    }
}

/// One evaluation of the plan: the flake attribute, the `--apply` expression
/// that holds the request, and that expression without the base's proposal,
/// which keys the recorded plan.
#[derive(Debug)]
pub(crate) struct Evaluation {
    attribute: String,
    expression: String,
    key_expression: String,
}

impl Evaluation {
    /// The evaluation of `attribute`, which holds the plan, for `request`.
    pub(crate) fn new(attribute: &str, request: &Request) -> Self {
        let mut unproposed = request.clone();

        if let Some(base) = &mut unproposed.base {
            base.proposed = None;
        }

        Self {
            attribute: attribute.to_owned(),
            expression: apply_expression(request),
            key_expression: apply_expression(&unproposed),
        }
    }

    /// The flake attribute that holds the plan.
    pub(crate) fn attribute(&self) -> &str {
        &self.attribute
    }

    /// The `--apply` expression without the base's proposal, which keys the
    /// recorded plan.
    pub(crate) fn key_expression(&self) -> &str {
        &self.key_expression
    }

    /// Runs `nix eval` and reads the plan it prints.
    ///
    /// # Errors
    ///
    /// Fails when `nix eval` fails or its answer is not a valid plan.
    pub(crate) fn run(&self) -> Result<Plan> {
        let output = process::stdout(
            Command::new("nix")
                .args(["eval", "--json", &self.attribute, "--apply"])
                .arg(&self.expression),
        )?;
        let plan: Plan = serde_json::from_slice(&output).context("cannot read the plan")?;
        plan.validate()?;

        Ok(plan)
    }
}

impl Plan {
    /// Whether the runs are the tree's own build: they inherit its base, as
    /// those of `test` without arguments, or one of them is it, as that of
    /// `clippy` without arguments.
    pub(crate) fn is_own_build(&self) -> bool {
        self.tree_base
            .as_ref()
            .is_some_and(|base| self.artifacts.as_ref() == Some(base) || self.runs.contains(base))
    }

    /// The derivations the plan names.
    pub(crate) fn derivations(&self) -> impl Iterator<Item = &Derivation> {
        self.runs
            .iter()
            .chain(&self.artifacts)
            .chain(&self.tree_base)
    }

    /// Checks each field of the plan before the binary uses it, whether the
    /// plan was evaluated or read back from a record.
    ///
    /// # Errors
    ///
    /// Fails when a field of the plan is unusable.
    pub(crate) fn validate(&self) -> Result<()> {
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

/// The flake attribute that holds the plan for `system`: that of the entry
/// `workspace` under `workspaces`, or else the top-level one.
pub(crate) fn plan_attribute(system: &str, workspace: Option<&str>) -> String {
    let entry = workspace.map_or_else(String::new, |workspace| {
        format!(
            ".workspaces.\"{}\"",
            utf8_percent_encode(workspace, ENCODED_IN_PATH)
        )
    });

    format!(".#{CRANE_CARGO}.{system}{entry}.plan")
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

/// The flake URL nix resolves for the flake in `dir`, relative to the root
/// `root` of its git working tree: `git+file://<root>`, with `?dir=<dir>`
/// below the root.
pub(crate) fn flake_url(root: &Path, dir: &Path) -> String {
    let url = format!("git+file://{}", percent_encoded(root, ENCODED_IN_PATH));

    if dir.as_os_str().is_empty() {
        url
    } else {
        format!("{url}?dir={}", percent_encoded(dir, ENCODED_IN_QUERY))
    }
}

fn percent_encoded<'a>(path: &'a Path, set: &'static AsciiSet) -> PercentEncode<'a> {
    use std::os::unix::ffi::OsStrExt;

    percent_encoding::percent_encode(path.as_os_str().as_bytes(), set)
}

/// The text `nix config show` prints.
pub(crate) fn config() -> Result<String> {
    let output = process::stdout(Command::new("nix").args(["config", "show"]))?;

    Ok(process::text(&output))
}

/// The system the plan is evaluated for: the value of the line `system = <value>`
/// in `config`, the text `nix config show` prints.
///
/// # Errors
///
/// Fails when `config` has no such line.
pub(crate) fn system_in(config: &str) -> Result<String> {
    config
        .lines()
        .find_map(|line| line.strip_prefix("system = "))
        .map(|system| system.trim().to_owned())
        .context("nix config show printed no system")
}

/// Whether an input of the flake in `dir` is a dirty git tree, which nix does
/// not lock and reads again on every evaluation. Run in `dir` with
/// `--no-write-lock-file`.
///
/// # Errors
///
/// Fails when nix fails, its answer is not JSON or it names no lock nodes.
pub(crate) fn has_unlocked_input(dir: &Path) -> Result<bool> {
    let output = process::stdout(Command::new("nix").current_dir(dir).args([
        "flake",
        "metadata",
        "--json",
        "--no-write-lock-file",
    ]))?;
    let metadata: serde_json::Value =
        serde_json::from_slice(&output).context("cannot read the flake metadata")?;

    any_dirty_input(&metadata).context("the flake metadata names no lock nodes")
}

fn any_dirty_input(metadata: &serde_json::Value) -> Option<bool> {
    let nodes = metadata["locks"]["nodes"].as_object()?;

    Some(
        nodes
            .values()
            .any(|node| node["locked"].get("dirtyRev").is_some()),
    )
}

/// Whether a flake offers crane-cargo for a system.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Offer {
    /// The flake offers crane-cargo for the system, with the names under its
    /// `workspaces` if it has that attribute.
    Offered { workspaces: Option<Vec<String>> },
    /// The flake offers no crane-cargo for the system.
    NotOffered,
    /// The flake does not evaluate; the text says so in one line.
    Unevaluated(String),
}

/// Whether the flake in `dir` offers crane-cargo for `system`, and for which
/// Cargo workspaces.
///
/// # Errors
///
/// Fails when nix cannot start or its answer cannot be read, and with nix's
/// error when the flake offers crane-cargo but what it offers does not evaluate.
pub(crate) fn offer(dir: &Path, system: &str) -> Result<Offer> {
    let system = escape_string(system);
    let answer = process::stdout(&mut on_flake(
        dir,
        &format!(
            "flake: let systems = flake.{CRANE_CARGO} or {{ }}; offered = systems.\"{system}\"; in \
             if systems ? \"{system}\" then {{ workspaces = \
             if offered ? workspaces then builtins.attrNames offered.workspaces else null; }} \
             else null"
        ),
    ));
    let error = match answer {
        Ok(answer) => return read_offer(&answer),
        Err(error) => error,
    };
    let output = process::output(&mut on_flake(
        dir,
        &format!("flake: (flake.{CRANE_CARGO} or {{ }}) ? \"{system}\""),
    ))?;

    if !output.status.success() {
        return Ok(Offer::Unevaluated(unevaluated(dir, &output.stderr)));
    }

    let offered: bool =
        serde_json::from_slice(&output.stdout).context("cannot read what the flake offers")?;

    if offered {
        Err(error)
    } else {
        Ok(Offer::NotOffered)
    }
}

fn on_flake(dir: &Path, function: &str) -> Command {
    let mut command = Command::new("nix");

    command
        .current_dir(dir)
        .args(["eval", "--json", "--no-write-lock-file", ".#.", "--apply"])
        .arg(function);

    command
}

fn read_offer(answer: &[u8]) -> Result<Offer> {
    #[derive(Deserialize)]
    struct Offered {
        workspaces: Option<Vec<String>>,
    }

    let offered: Option<Offered> =
        serde_json::from_slice(answer).context("cannot read what the flake offers")?;

    Ok(offered.map_or(Offer::NotOffered, |offered| Offer::Offered {
        workspaces: offered.workspaces,
    }))
}

fn unevaluated(dir: &Path, stderr: &[u8]) -> String {
    let text = process::text(stderr);
    let flake = format!("the flake in {} did not evaluate", dir.display());

    match text
        .lines()
        .rev()
        .find_map(|line| line.trim().strip_prefix("error: "))
    {
        Some(reason) => format!(
            "{flake}: {}",
            reason.chars().take(REASON_LIMIT).collect::<String>()
        ),
        None => flake,
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::collections::BTreeSet;
    use std::path::{Path, PathBuf};

    use serde_json::json;

    use super::{
        Evaluation, Offer, Plan, REASON_LIMIT, any_dirty_input, apply_expression, escape_string,
        flake_reference, flake_url, plan_attribute, read_offer, remember_valid, request_expression,
        system_in, unevaluated,
    };
    use crate::derivation::Derivation;
    use crate::request::{Base, Request, Subcommand};
    use crate::working_tree::Commit;

    fn request(cargo_args: Vec<String>) -> Request {
        let mut request = Request::new(Subcommand::Test, "dev".into(), cargo_args, None);

        request.base = Some(Base {
            flake: "git+file:///r?rev=1".into(),
            workspace: None,
            proposed: None,
            revision: Commit::repeating('1'),
        });

        request
    }

    #[test]
    fn a_proposal_reaches_the_expression_but_not_the_key() {
        let plain = request(Vec::new());
        let mut proposing = plain.clone();
        let derivation = Derivation::repeating('b', "x");

        if let Some(base) = &mut proposing.base {
            base.proposed = Some(derivation.clone());
        }

        let json = |request: &Request| serde_json::to_value(request).expect("a request serialises");
        let (plain_evaluation, proposing_evaluation) = (
            Evaluation::new(".#plan", &plain),
            Evaluation::new(".#plan", &proposing),
        );

        assert_eq!(json(&plain)["base"].get("proposed"), None);
        assert_eq!(json(&proposing)["base"]["proposed"], derivation.as_str());
        assert_ne!(plain_evaluation.expression, proposing_evaluation.expression);
        assert_eq!(
            plain_evaluation.key_expression,
            proposing_evaluation.key_expression
        );
        assert_eq!(plain_evaluation.key_expression, plain_evaluation.expression);
    }

    #[test]
    fn the_plan_attribute_names_the_entry_of_a_workspace_encoded_for_a_flake_fragment() {
        for (workspace, attribute) in [
            (None, ".#lib.crane-cargo.x86_64-linux.plan"),
            (
                Some("."),
                r##".#lib.crane-cargo.x86_64-linux.workspaces.".".plan"##,
            ),
            (
                Some("services/api"),
                r##".#lib.crane-cargo.x86_64-linux.workspaces."services/api".plan"##,
            ),
            (
                Some("a b/c^d%\u{fc}#"),
                r##".#lib.crane-cargo.x86_64-linux.workspaces."a%20b/c%5Ed%25%C3%BC%23".plan"##,
            ),
        ] {
            assert_eq!(plan_attribute("x86_64-linux", workspace), attribute);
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
    fn the_flake_url_names_the_root_and_a_nested_directory() {
        assert_eq!(
            flake_url(Path::new("/home/u/repo"), Path::new("")),
            "git+file:///home/u/repo"
        );
        assert_eq!(
            flake_url(Path::new("/home/u/repo"), Path::new("sub/dir")),
            "git+file:///home/u/repo?dir=sub/dir"
        );
    }

    // The expected texts are what nix 2.35 prints as `resolvedUrl` for these
    // directories.
    #[test]
    fn the_flake_url_is_percent_encoded_as_nix_encodes_it() {
        assert_eq!(
            flake_url(
                Path::new("/t/c sp+a%b ü#q?r&s=t;u'v"),
                Path::new("n d+ü%x&y=z#w?v")
            ),
            "git+file:///t/c%20sp%2Ba%25b%20%C3%BC%23q%3Fr%26s%3Dt%3Bu%27v\
             ?dir=n%20d%2B%C3%BC%25x%26y%3Dz%23w?v"
        );
        assert_eq!(
            flake_url(
                Path::new("/t/r~@:!$()*,-_.[]{}|^`\"<>\\ab"),
                Path::new("n~@:!$()*,-_.[]{}|^`\"<>\\x/y")
            ),
            "git+file:///t/r~@:%21%24%28%29%2A%2C-_.%5B%5D%7B%7D%7C%5E%60%22%3C%3E%5Cab\
             ?dir=n~@:%21%24%28%29%2A%2C-_.%5B%5D%7B%7D%7C%5E%60%22%3C%3E%5Cx/y"
        );
    }

    #[test]
    fn the_flake_url_encodes_a_path_that_is_not_utf8() {
        use std::ffi::OsStr;
        use std::os::unix::ffi::OsStrExt;

        assert_eq!(
            flake_url(
                Path::new(OsStr::from_bytes(b"/tmp/a\xff\x7fb")),
                Path::new("")
            ),
            "git+file:///tmp/a%FF%7Fb"
        );
    }

    #[test]
    fn the_offer_holds_the_names_of_the_workspaces_only_when_the_flake_has_some() {
        let read = |answer: &str| read_offer(answer.as_bytes()).expect("an offer");

        assert_eq!(read("null"), Offer::NotOffered);
        assert_eq!(
            read(r#"{"workspaces":null}"#),
            Offer::Offered { workspaces: None }
        );
        assert_eq!(
            read(r#"{"workspaces":["services/api","tools"]}"#),
            Offer::Offered {
                workspaces: Some(vec!["services/api".into(), "tools".into()])
            }
        );
        assert!(read_offer(b"true").is_err());
    }

    #[test]
    fn an_unevaluated_flake_names_the_innermost_nix_error() {
        let nested = b"error:\n       \xe2\x80\xa6 while evaluating the flake\n\n       \
                       error: syntax error, unexpected end of file\n       at /nix/store/x/flake.nix:2:1:\n";

        assert_eq!(
            unevaluated(Path::new("/r"), nested),
            "the flake in /r did not evaluate: syntax error, unexpected end of file"
        );
    }

    #[test]
    fn an_unevaluated_flake_without_an_error_line_names_no_reason() {
        assert_eq!(
            unevaluated(Path::new("/r"), b"something else\n"),
            "the flake in /r did not evaluate"
        );
    }

    #[test]
    fn the_reason_an_unevaluated_flake_gives_is_cut_to_its_limit() {
        let stderr = format!("error: {}\n", "\u{e9}".repeat(REASON_LIMIT + 1));
        let expected = format!(
            "the flake in /r did not evaluate: {}",
            "\u{e9}".repeat(REASON_LIMIT)
        );

        assert_eq!(unevaluated(Path::new("/r"), stderr.as_bytes()), expected);
    }

    #[test]
    fn installable_selects_every_output() {
        assert_eq!(
            Derivation::repeating('a', "a").installable(),
            format!("/nix/store/{}-a.drv^*", "a".repeat(32))
        );
    }

    #[test]
    fn the_system_is_the_value_of_its_line_in_the_configuration() {
        let config = "extra-system = x\nsystem = x86_64-linux\nsystem-features = kvm\n";

        assert_eq!(system_in(config).expect("a system"), "x86_64-linux");
        assert_eq!(
            system_in("sandbox = true\n")
                .expect_err("no system")
                .to_string(),
            "nix config show printed no system"
        );
    }

    #[test]
    fn an_input_locked_to_a_dirty_tree_is_unlocked() {
        let nodes = |locked: serde_json::Value| {
            let nodes = json!({"root": {"inputs": {}}, "dep": {"locked": locked}});

            json!({"locks": {"nodes": nodes}})
        };

        assert_eq!(
            any_dirty_input(&nodes(json!({"dirtyRev": "a-dirty", "type": "git"}))),
            Some(true)
        );
        assert_eq!(
            any_dirty_input(&nodes(json!({"rev": "a", "type": "git"}))),
            Some(false)
        );
        assert_eq!(any_dirty_input(&json!({})), None);
    }

    #[test]
    fn a_plan_names_its_derivations() {
        assert_eq!(Plan::sample().derivations().count(), 2);
    }

    #[test]
    fn a_good_plan_validates() {
        Plan::sample().validate().expect("valid");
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
        let mut dir = Plan::sample();
        dir.profile_dir = "../x".into();
        let mut nested = Plan::sample();
        nested.profile_dir = "a/b".into();
        let mut absolute = Plan::sample();
        absolute.source_entries.push("/etc".into());
        let mut parent = Plan::sample();
        parent.source_entries.push("a/../../b".into());
        let mut empty = Plan::sample();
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

    #[test]
    fn a_valid_answer_is_asked_once() {
        let derivation = Derivation::repeating('a', "x");
        let mut known = BTreeSet::new();
        let asked = Cell::new(0);
        let ask = || {
            asked.set(asked.get() + 1);
            true
        };

        assert!(remember_valid(&mut known, &derivation, ask));
        assert!(remember_valid(&mut known, &derivation, ask));
        assert_eq!(asked.get(), 1);
    }

    #[test]
    fn a_not_valid_answer_is_asked_again_and_a_later_valid_one_is_kept() {
        let derivation = Derivation::repeating('a', "x");
        let mut known = BTreeSet::new();
        let asked = Cell::new(0);
        let answers = [false, false, true];
        let ask = || {
            asked.set(asked.get() + 1);
            answers[asked.get() - 1]
        };

        assert!(!remember_valid(&mut known, &derivation, ask));
        assert!(!remember_valid(&mut known, &derivation, ask));
        assert!(remember_valid(&mut known, &derivation, ask));
        assert!(remember_valid(&mut known, &derivation, ask));
        assert_eq!(asked.get(), 3);
    }
}
