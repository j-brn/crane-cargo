//! The recorded plans: the plan of each evaluation, kept per content of the
//! working tree and reused when the content, the flake directory, the
//! attribute and the expression without the base's proposal are the same.

use std::cell::RefCell;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};

use anyhow::Result;
use serde::{Deserialize, Serialize};

use crate::derivation::Derivation;
use crate::nix::{self, Evaluation, Plan};
use crate::record_file;
use crate::recorded_base::BaseKind;
use crate::terminal;
use crate::tree_bases::{TreeBase, TreeBases};
use crate::working_tree::{Content, FlakeDir, WorkingTree};

const FILE_NAME: &str = "plans.json";
const LIMIT: usize = 32;
// A plan is read back without the checks that decided whether to record it.
// When those rules change, raise this so entries recorded under the old ones
// stop being used.
const RULES: u32 = 1;

/// What one evaluation asks: the flake directory relative to the root, the
/// attribute and the expression without the base's proposal.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Key {
    flake_dir: PathBuf,
    attribute: String,
    expression: String,
}

impl Key {
    /// The key of `evaluation` in `flake_dir`.
    pub(crate) fn new(flake_dir: &FlakeDir, evaluation: &Evaluation) -> Self {
        Self {
            flake_dir: flake_dir.relative().to_path_buf(),
            attribute: evaluation.attribute().to_owned(),
            expression: evaluation.key_expression().to_owned(),
        }
    }
}

/// What an evaluation with the record asks of the working tree, nix and the store.
pub(crate) trait Checks {
    /// The content now, or `None` when none can be taken.
    fn content(&self) -> Option<Content>;
    /// Whether git tracks the flake's `flake.lock`.
    fn lock_tracked(&self) -> Result<bool>;
    /// Whether an input of the flake is read live from a dirty tree.
    fn has_unlocked_input(&self) -> Result<bool>;
    /// Whether the derivation file is in the store.
    fn exists(&self, derivation: &Derivation) -> bool;
}

/// The checks against the working tree, nix and the store.
pub(crate) struct Live<'a> {
    tree: &'a WorkingTree,
    flake_dir: &'a FlakeDir,
}

impl<'a> Live<'a> {
    /// The checks for the flake in `flake_dir` of `tree`.
    pub(crate) fn new(tree: &'a WorkingTree, flake_dir: &'a FlakeDir) -> Self {
        Self { tree, flake_dir }
    }
}

impl Checks for Live<'_> {
    fn content(&self) -> Option<Content> {
        self.tree.content()
    }

    fn lock_tracked(&self) -> Result<bool> {
        self.tree.tracks(self.flake_dir.lock())
    }

    fn has_unlocked_input(&self) -> Result<bool> {
        nix::has_unlocked_input(self.flake_dir.path())
    }

    fn exists(&self, derivation: &Derivation) -> bool {
        derivation.exists()
    }
}

#[derive(Debug, Serialize, Deserialize)]
struct Entry {
    content: Content,
    #[serde(flatten)]
    key: Key,
    plan: Plan,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PlanRecord {
    nix_config: String,
    plans: Vec<Entry>,
    #[serde(default)]
    tree_bases: TreeBases,
}

fn digest(config: &str) -> String {
    let mut hasher = DefaultHasher::new();

    RULES.hash(&mut hasher);
    config.hash(&mut hasher);

    format!("{:016x}", hasher.finish())
}

// Cheapest check first; the metadata query runs only when the rest holds.
fn recordable(
    before: &Content,
    after: Option<&Content>,
    lock_tracked: impl FnOnce() -> bool,
    has_unlocked_input: impl FnOnce() -> bool,
) -> bool {
    after == Some(before) && lock_tracked() && !has_unlocked_input()
}

/// The recorded plans of one call: the file, read again on each lookup and
/// each record, the answer about unlocked inputs with the content it was
/// asked for, and the content of the call, taken once and kept until
/// forgotten.
pub(crate) struct RecordedPlans {
    file: Option<PathBuf>,
    header: String,
    has_unlocked_input: RefCell<Option<(Content, bool)>>,
    content: RefCell<Option<Option<Content>>>,
}

impl RecordedPlans {
    /// The plans kept in the record directory `dir`, if the call has one,
    /// valid for the Nix configuration `config`.
    pub(crate) fn new(dir: Option<&Path>, config: &str) -> Self {
        Self {
            file: dir.map(|dir| dir.join(FILE_NAME)),
            header: digest(config),
            has_unlocked_input: RefCell::new(None),
            content: RefCell::new(None),
        }
    }

    /// The plan of the evaluation `key` names for the content of the call. A
    /// hit answers from the record and runs nothing. Otherwise `evaluation`
    /// runs and, when the content now is still the content of the call and
    /// the flake's inputs are locked, the plan is
    /// recorded, with its tree base under `kind_and_profile`. `force` skips
    /// the lookup. A failure to record only prints a warning.
    ///
    /// # Errors
    ///
    /// Fails when `evaluation` fails.
    pub(crate) fn evaluate(
        &self,
        checks: &impl Checks,
        key: &Key,
        kind_and_profile: Option<(BaseKind, &str)>,
        force: bool,
        evaluation: impl FnOnce() -> Result<Plan>,
    ) -> Result<Plan> {
        let before = self.content(checks);

        if !force
            && let Some(content) = &before
            && let Some(plan) = self.find(content, key, |derivation| checks.exists(derivation))
        {
            return Ok(plan);
        }

        let plan = evaluation()?;

        if let Some(before) = before
            && recordable(
                &before,
                checks.content().as_ref(),
                || checks.lock_tracked().unwrap_or(false),
                || self.unlocked(checks, &before),
            )
        {
            let tree_base = kind_and_profile.zip(plan.tree_base.clone()).map(
                |((kind, profile), derivation)| TreeBase {
                    content: before.clone(),
                    flake_dir: key.flake_dir.clone(),
                    kind,
                    profile: profile.to_owned(),
                    derivation,
                },
            );
            let entry = Entry {
                content: before,
                key: key.clone(),
                plan: plan.clone(),
            };

            self.keep(entry, tree_base);
        }

        Ok(plan)
    }

    /// Whether a plan of the flake in `flake_dir`, relative to the root, is
    /// recorded for the content of the call, which means the flake offered
    /// crane-cargo for that content. The content is taken only when the flake
    /// has a recorded plan at all.
    pub(crate) fn holds_plan_for_content(&self, checks: &impl Checks, flake_dir: &Path) -> bool {
        let entries: Vec<Entry> = self
            .read()
            .plans
            .into_iter()
            .filter(|entry| entry.key.flake_dir == flake_dir)
            .collect();

        !entries.is_empty()
            && self
                .content(checks)
                .is_some_and(|content| entries.iter().any(|entry| entry.content == content))
    }

    /// The recorded tree bases.
    pub(crate) fn tree_bases(&self) -> TreeBases {
        self.read().tree_bases
    }

    /// Forgets the content taken, after the call changed the index.
    pub(crate) fn forget_content(&self) {
        *self.content.borrow_mut() = None;
    }

    // Taking the content costs several git calls, so a call takes it once.
    fn content(&self, checks: &impl Checks) -> Option<Content> {
        self.content
            .borrow_mut()
            .get_or_insert_with(|| checks.content())
            .clone()
    }

    // A failure of the query counts as an unlocked input. The answer is asked
    // again for another content, since an edit can change the flake's inputs.
    fn unlocked(&self, checks: &impl Checks, content: &Content) -> bool {
        let mut answer = self.has_unlocked_input.borrow_mut();

        match &*answer {
            Some((asked_for, unlocked)) if asked_for == content => *unlocked,
            _ => {
                let unlocked = checks.has_unlocked_input().unwrap_or(true);

                *answer = Some((content.clone(), unlocked));

                unlocked
            }
        }
    }

    fn read(&self) -> PlanRecord {
        let record: PlanRecord = record_file::read_or_default(self.file.as_deref());

        if record.nix_config == self.header {
            return record;
        }

        PlanRecord {
            nix_config: self.header.clone(),
            ..PlanRecord::default()
        }
    }

    fn find(
        &self,
        content: &Content,
        key: &Key,
        exists: impl Fn(&Derivation) -> bool,
    ) -> Option<Plan> {
        self.read()
            .plans
            .into_iter()
            .find(|entry| entry.key == *key && entry.content == *content)
            .map(|entry| entry.plan)
            .filter(|plan| plan.validate().is_ok())
            .filter(|plan| plan.derivations().all(exists))
    }

    fn keep(&self, entry: Entry, tree_base: Option<TreeBase>) {
        let mut file = self.read();

        if let Some(tree_base) = tree_base {
            file.tree_bases.keep(tree_base);
        }

        file.plans.retain(|stored| stored.key != entry.key);
        file.plans.insert(0, entry);
        file.plans.truncate(LIMIT);

        if let Err(error) = record_file::replace(self.file.as_deref(), &file) {
            terminal::warning(&format!("cannot record the plan: {error:#}"));
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};
    use std::collections::VecDeque;
    use std::fs;
    use std::path::{Path, PathBuf};

    use anyhow::{Result, bail};
    use serde_json::json;

    use super::{Checks, Entry, Key, LIMIT, PlanRecord, RecordedPlans, digest, recordable};
    use crate::derivation::Derivation;
    use crate::nix::Plan;
    use crate::record_file;
    use crate::working_tree::Content;

    fn content(digit: char, tree: Option<char>) -> Content {
        serde_json::from_value(json!({
            "head": digit.to_string().repeat(40),
            "tree": tree.map(|digit| digit.to_string().repeat(40)),
        }))
        .expect("a content")
    }

    fn key(expression: &str) -> Key {
        Key {
            flake_dir: PathBuf::new(),
            attribute: ".#lib.crane-cargo.x.plan".into(),
            expression: expression.into(),
        }
    }

    fn entry(content: Content, expression: &str, plan: Plan) -> Entry {
        Entry {
            content,
            key: key(expression),
            plan,
        }
    }

    fn noted() -> Plan {
        Plan {
            notes: vec!["a note".into()],
            ..Plan::sample()
        }
    }

    fn file(plans: &RecordedPlans) -> &Path {
        plans.file.as_deref().expect("a record file")
    }

    fn plans() -> (tempfile::TempDir, RecordedPlans) {
        let dir = tempfile::tempdir().expect("temporary directory");
        let plans = RecordedPlans::new(Some(&dir.path().join("crane-cargo")), "config");

        (dir, plans)
    }

    fn found(plans: &RecordedPlans, content: &Content, key: &Key) -> Option<Plan> {
        plans.find(content, key, |_| true)
    }

    struct Fake {
        contents: RefCell<VecDeque<Option<Content>>>,
        lock_tracked: bool,
        unlocked: Option<bool>,
        asked: Cell<usize>,
        exists: bool,
    }

    impl Fake {
        fn steady(content: Content) -> Self {
            Self::sequence([Some(content)])
        }

        fn sequence<const N: usize>(contents: [Option<Content>; N]) -> Self {
            Self {
                contents: RefCell::new(contents.into()),
                lock_tracked: true,
                unlocked: Some(false),
                asked: Cell::new(0),
                exists: true,
            }
        }
    }

    impl Checks for Fake {
        fn content(&self) -> Option<Content> {
            let mut contents = self.contents.borrow_mut();

            if contents.len() > 1 {
                contents.pop_front().flatten()
            } else {
                contents.front().cloned().flatten()
            }
        }

        fn lock_tracked(&self) -> Result<bool> {
            Ok(self.lock_tracked)
        }

        fn has_unlocked_input(&self) -> Result<bool> {
            self.asked.set(self.asked.get() + 1);

            match self.unlocked {
                Some(unlocked) => Ok(unlocked),
                None => bail!("nix failed"),
            }
        }

        fn exists(&self, _: &Derivation) -> bool {
            self.exists
        }
    }

    fn evaluated(
        plans: &RecordedPlans,
        checks: &Fake,
        force: bool,
        evaluations: &Cell<usize>,
    ) -> Result<Plan> {
        plans.evaluate(checks, &key("e"), None, force, || {
            evaluations.set(evaluations.get() + 1);

            Ok(noted())
        })
    }

    #[test]
    fn a_plan_for_the_content_in_the_flake_directory_under_the_header_is_held() {
        let (dir, plans) = plans();
        let one = content('1', Some('2'));
        let root = Path::new("");
        let held = |config: &str, checks: &Fake, flake_dir: &Path| {
            RecordedPlans::new(Some(&dir.path().join("crane-cargo")), config)
                .holds_plan_for_content(checks, flake_dir)
        };

        assert!(!held("config", &Fake::steady(one.clone()), root));

        plans.keep(entry(one.clone(), "e", Plan::sample()), None);

        assert!(held("config", &Fake::steady(one.clone()), root));
        assert!(!held("config", &Fake::steady(content('1', None)), root));
        assert!(!held("config", &Fake::sequence([None]), root));
        assert!(!held(
            "config",
            &Fake::steady(one.clone()),
            Path::new("sub")
        ));
        assert!(!held("other", &Fake::steady(one), root));
    }

    #[test]
    fn the_content_is_taken_once_until_forgotten() {
        let (_dir, plans) = plans();
        let one = content('1', Some('2'));
        let checks = Fake::sequence([Some(one.clone()), Some(content('1', Some('3')))]);
        let evaluations = Cell::new(0);

        plans.keep(entry(one, "e", Plan::sample()), None);

        assert!(plans.holds_plan_for_content(&checks, Path::new("")));
        evaluated(&plans, &checks, false, &evaluations).expect("a plan");
        assert_eq!(evaluations.get(), 0);

        plans.forget_content();
        evaluated(&plans, &checks, false, &evaluations).expect("a plan");
        assert_eq!(evaluations.get(), 1);
    }

    #[test]
    fn a_kept_plan_is_found_by_its_whole_key() {
        let (_dir, plans) = plans();
        let one = content('1', None);

        plans.keep(entry(one.clone(), "e", noted()), None);

        let back = found(&plans, &one, &key("e")).expect("a hit");

        assert_eq!(back.profile_dir, "debug");
        assert_eq!(back.notes, ["a note"]);
        assert!(found(&plans, &content('2', None), &key("e")).is_none());
        assert!(found(&plans, &content('1', Some('3')), &key("e")).is_none());
        assert!(found(&plans, &one, &key("other")).is_none());

        let mut other = key("e");
        other.flake_dir = PathBuf::from("sub");
        assert!(found(&plans, &one, &other).is_none());

        let mut other = key("e");
        other.attribute = ".#other".into();
        assert!(found(&plans, &one, &other).is_none());
    }

    #[test]
    fn keeping_replaces_the_entry_of_the_same_request_shape() {
        let (_dir, plans) = plans();

        plans.keep(entry(content('1', None), "e", Plan::sample()), None);
        plans.keep(entry(content('1', None), "f", Plan::sample()), None);
        plans.keep(
            entry(
                content('2', None),
                "e",
                Plan {
                    profile_dir: "release".into(),
                    ..Plan::sample()
                },
            ),
            None,
        );

        assert!(found(&plans, &content('1', None), &key("e")).is_none());
        assert!(found(&plans, &content('1', None), &key("f")).is_some());
        assert_eq!(
            found(&plans, &content('2', None), &key("e"))
                .expect("a hit")
                .profile_dir,
            "release"
        );
    }

    #[test]
    fn the_33rd_request_shape_drops_the_oldest() {
        let (_dir, plans) = plans();

        for number in 0..LIMIT + 1 {
            plans.keep(
                entry(content('1', None), &number.to_string(), Plan::sample()),
                None,
            );
        }

        assert!(found(&plans, &content('1', None), &key("0")).is_none());
        assert!(found(&plans, &content('1', None), &key("1")).is_some());
        assert!(found(&plans, &content('1', None), &key(&LIMIT.to_string())).is_some());
    }

    #[test]
    fn a_bad_file_reads_as_empty_and_keeping_writes_the_current_header() {
        let (_dir, plans) = plans();
        let one = content('1', None);
        let good = entry(one.clone(), "e", Plan::sample());
        let write = |text: String| {
            fs::create_dir_all(file(&plans).parent().expect("a parent")).expect("create directory");
            fs::write(file(&plans), text).expect("write the file");
        };
        let whole = |header: &str, entries: serde_json::Value| {
            json!({"nixConfig": header, "plans": entries}).to_string()
        };
        let entries = json!([good]);
        let bad_head = json!([{"content": {"head": "x"}, "flakeDir": "", "attribute": "a",
            "expression": "e", "plan": Plan::sample()}]);

        for text in [
            "{\"nixConfig\":".to_owned(),
            whole(&digest("other"), entries.clone()),
            whole(&plans.header, bad_head),
        ] {
            write(text);

            assert!(found(&plans, &one, &key("e")).is_none());

            plans.keep(entry(content('2', None), "f", Plan::sample()), None);
            let file: PlanRecord = record_file::read_or_default(Some(file(&plans)));

            assert_eq!(file.nix_config, plans.header);
            assert_eq!(file.plans.len(), 1);
        }

        write(whole(&plans.header, entries));

        assert!(found(&plans, &one, &key("e")).is_some());
    }

    #[test]
    fn a_plan_with_a_bad_profile_dir_or_a_missing_derivation_is_not_found() {
        let (_dir, plans) = plans();
        let one = content('1', None);

        plans.keep(
            entry(
                one.clone(),
                "bad",
                Plan {
                    profile_dir: "a/b".into(),
                    ..Plan::sample()
                },
            ),
            None,
        );
        plans.keep(entry(one.clone(), "e", Plan::sample()), None);

        assert!(found(&plans, &one, &key("bad")).is_none());
        assert!(plans.find(&one, &key("e"), |_| false).is_none());
        assert!(plans.find(&one, &key("e"), |_| true).is_some());
    }

    #[test]
    fn recording_needs_the_same_content_a_tracked_lock_and_locked_inputs() {
        let one = content('1', None);
        let two = content('2', None);

        assert!(recordable(&one, Some(&one), || true, || false));
        assert!(!recordable(&one, Some(&two), || true, || false));
        assert!(!recordable(&one, None, || true, || false));
        assert!(!recordable(&one, Some(&one), || false, || false));
        assert!(!recordable(&one, Some(&one), || true, || true));
        assert!(!recordable(
            &one,
            Some(&two),
            || panic!("asked"),
            || panic!("asked")
        ));
        assert!(!recordable(&one, Some(&one), || false, || panic!("asked")));
    }

    #[test]
    fn a_hit_runs_no_evaluation_and_writes_nothing() {
        let (_dir, plans) = plans();
        let checks = Fake::steady(content('1', None));
        let evaluations = Cell::new(0);

        evaluated(&plans, &checks, false, &evaluations).expect("a plan");
        let written = fs::read(file(&plans)).expect("a file");
        let again = evaluated(&plans, &checks, false, &evaluations).expect("a plan");

        assert_eq!(evaluations.get(), 1);
        assert_eq!(again.notes, ["a note"]);
        assert_eq!(fs::read(file(&plans)).expect("a file"), written);
        assert_eq!(checks.asked.get(), 1);
    }

    #[test]
    fn a_miss_records_and_a_missing_derivation_evaluates_again() {
        let (_dir, plans) = plans();
        let checks = Fake::steady(content('1', Some('2')));
        let evaluations = Cell::new(0);

        evaluated(&plans, &checks, false, &evaluations).expect("a plan");

        assert!(found(&plans, &content('1', Some('2')), &key("e")).is_some());

        let gone = Fake {
            exists: false,
            ..Fake::steady(content('1', Some('2')))
        };

        evaluated(&plans, &gone, false, &evaluations).expect("a plan");

        assert_eq!(evaluations.get(), 2);
    }

    #[test]
    fn an_evaluation_error_records_nothing() {
        let (_dir, plans) = plans();
        let checks = Fake::steady(content('1', None));

        let result = plans.evaluate(&checks, &key("e"), None, false, || bail!("nix eval failed"));

        assert!(result.is_err());
        assert!(!file(&plans).exists());
    }

    #[test]
    fn nothing_is_recorded_when_the_content_differs_afterwards() {
        let evaluations = Cell::new(0);

        for contents in [
            [Some(content('1', None)), Some(content('1', Some('2')))],
            [Some(content('1', None)), None],
            [None, None],
        ] {
            let (_dir, plans) = plans();
            let checks = Fake::sequence(contents);

            evaluated(&plans, &checks, false, &evaluations).expect("a plan");

            assert!(!file(&plans).exists());
        }

        assert_eq!(evaluations.get(), 3);
    }

    #[test]
    fn nothing_is_recorded_without_a_tracked_lock_or_with_an_unlocked_input() {
        let (_dir, plans) = plans();
        let evaluations = Cell::new(0);
        let steady = || Fake::steady(content('1', None));

        for checks in [
            Fake {
                lock_tracked: false,
                ..steady()
            },
            Fake {
                unlocked: Some(true),
                ..steady()
            },
            Fake {
                unlocked: None,
                ..steady()
            },
        ] {
            evaluated(&plans, &checks, false, &evaluations).expect("a plan");
        }

        assert!(!file(&plans).exists());
    }

    #[test]
    fn the_query_for_unlocked_inputs_runs_once_per_content() {
        let (_dir, plans) = plans();
        let one = || Some(content('1', None));
        let checks = Fake::sequence([one(), one(), one(), Some(content('2', None))]);
        let evaluations = Cell::new(0);
        let evaluate = |expression| {
            plans
                .evaluate(&checks, &key(expression), None, false, || {
                    evaluations.set(evaluations.get() + 1);

                    Ok(Plan::sample())
                })
                .expect("a plan");
        };

        evaluate("a");
        evaluate("b");
        plans.forget_content();
        evaluate("c");

        assert_eq!(evaluations.get(), 3);
        assert_eq!(checks.asked.get(), 2);
        assert!(found(&plans, &content('2', None), &key("c")).is_some());
    }

    #[test]
    fn force_skips_the_lookup_and_replaces_the_entry() {
        let (_dir, plans) = plans();
        let checks = Fake::steady(content('1', None));
        let evaluations = Cell::new(0);

        evaluated(&plans, &checks, false, &evaluations).expect("a plan");

        let replaced = plans
            .evaluate(&checks, &key("e"), None, true, || {
                evaluations.set(evaluations.get() + 1);

                Ok(Plan {
                    profile_dir: "release".into(),
                    ..Plan::sample()
                })
            })
            .expect("a plan");

        assert_eq!(replaced.profile_dir, "release");
        assert_eq!(evaluations.get(), 2);
        assert_eq!(
            found(&plans, &content('1', None), &key("e"))
                .expect("a hit")
                .profile_dir,
            "release"
        );
    }

    #[test]
    fn a_failure_to_write_still_returns_the_plan() {
        let (_dir, plans) = plans();
        let checks = Fake::steady(content('1', None));
        let evaluations = Cell::new(0);

        fs::create_dir_all(file(&plans)).expect("a directory in place of the file");

        let plan = evaluated(&plans, &checks, false, &evaluations).expect("a plan");

        assert_eq!(plan.profile_dir, "debug");
    }

    #[test]
    fn an_entry_is_written_flat() {
        let written = serde_json::to_value(entry(content('1', None), "e", Plan::sample()))
            .expect("an entry as JSON");
        let mut names: Vec<_> = written.as_object().expect("an object").keys().collect();

        names.sort();

        assert_eq!(
            names,
            ["attribute", "content", "expression", "flakeDir", "plan"]
        );
        assert_eq!(written["flakeDir"], "");
    }
}
