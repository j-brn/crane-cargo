//! The evaluation with the recorded plans: a plan is recorded per content of
//! the working tree and reused when the content, the flake directory, the
//! attribute and the expression without the base's proposal are the same.

use std::cell::RefCell;
use std::path::Path;

use anyhow::Result;

use crate::derivation::Derivation;
use crate::nix::{self, Evaluation, Plan};
use crate::plan_record::{Entry, Key, PlansFile};
use crate::recorded_base::BaseKind;
use crate::tree_bases::{TreeBase, TreeBases};
use crate::working_tree::{Content, FlakeDir, WorkingTree};

/// The key of `evaluation` in `flake_dir`.
pub(crate) fn key_of(flake_dir: &FlakeDir, evaluation: &Evaluation) -> Key {
    Key {
        flake_dir: flake_dir.relative().to_path_buf(),
        attribute: evaluation.attribute().to_owned(),
        expression: evaluation.key_expression().to_owned(),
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

// Cheapest check first; the metadata query runs only when the rest holds.
fn recordable(
    before: &Content,
    after: Option<&Content>,
    lock_tracked: impl FnOnce() -> bool,
    has_unlocked_input: impl FnOnce() -> bool,
) -> bool {
    after == Some(before) && lock_tracked() && !has_unlocked_input()
}

/// The recorded plans of one call: their file, the answer about unlocked
/// inputs with the content it was asked for, the content of the call, kept
/// until forgotten, and the content the flake was asked what it offers for.
pub(crate) struct RecordedPlans {
    file: PlansFile,
    has_unlocked_input: RefCell<Option<(Content, bool)>>,
    content: RefCell<Option<Option<Content>>>,
    offered_for: Option<Content>,
}

impl RecordedPlans {
    /// The plans kept in the record directory `dir`, if the call has one,
    /// valid for the Nix configuration `config`. `content` is the content of the
    /// call, if one can be taken, from before the flake is asked what it offers.
    pub(crate) fn new(dir: Option<&Path>, config: &str, content: Option<Content>) -> Self {
        Self {
            file: PlansFile::new(dir, config),
            has_unlocked_input: RefCell::new(None),
            content: RefCell::new(content.clone().map(Some)),
            offered_for: content,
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
            && let Some(plan) = self
                .file
                .find(content, key, |derivation| checks.exists(derivation))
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
                looked_for_workspaces: self.offered_for.as_ref() == Some(&before),
                content: before,
                key: key.clone(),
                plan: plan.clone(),
            };

            self.file.keep(entry, tree_base);
        }

        Ok(plan)
    }

    /// Whether a plan of `attribute` of the flake in `flake_dir`, relative to the
    /// root, is recorded for the content of the call, which means the flake
    /// offered that attribute for that content. A plan recorded without looking
    /// for `workspaces` in the flake does not count.
    pub(crate) fn holds_plan_for_content(&self, flake_dir: &Path, attribute: &str) -> bool {
        self.offered_for.as_ref().is_some_and(|content| {
            self.file.read().plans.iter().any(|entry| {
                entry.looked_for_workspaces
                    && entry.key.flake_dir == flake_dir
                    && entry.key.attribute == attribute
                    && entry.content == *content
            })
        })
    }

    /// The recorded tree bases.
    pub(crate) fn tree_bases(&self) -> TreeBases {
        self.file.read().tree_bases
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
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};
    use std::collections::VecDeque;
    use std::fs;
    use std::path::Path;

    use anyhow::{Result, bail};

    use super::{Checks, RecordedPlans, recordable};
    use crate::derivation::Derivation;
    use crate::nix::Plan;
    use crate::plan_record::Entry;
    use crate::plan_record::fixture::{content, entry, found, key, noted, path};
    use crate::working_tree::Content;

    fn plans() -> (tempfile::TempDir, RecordedPlans) {
        plans_for(None)
    }

    fn plans_for(content: Option<Content>) -> (tempfile::TempDir, RecordedPlans) {
        let dir = tempfile::tempdir().expect("temporary directory");
        let plans = RecordedPlans::new(Some(&dir.path().join("crane-cargo")), "config", content);

        (dir, plans)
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
        let held = |config: &str, content: Option<Content>, flake_dir: &Path| {
            RecordedPlans::new(Some(&dir.path().join("crane-cargo")), config, content)
                .holds_plan_for_content(flake_dir, &key("e").attribute)
        };

        assert!(!held("config", Some(one.clone()), root));

        plans
            .file
            .keep(entry(one.clone(), "e", Plan::sample()), None);

        assert!(held("config", Some(one.clone()), root));
        assert!(!held("config", Some(content('1', None)), root));
        assert!(!held("config", None, root));
        assert!(!held("config", Some(one.clone()), Path::new("sub")));
        assert!(!held("other", Some(one), root));
    }

    #[test]
    fn only_a_plan_of_the_attribute_that_looked_for_workspaces_is_held() {
        let (_dir, plans) = plans_for(Some(content('1', None)));
        let held = |attribute: &str| plans.holds_plan_for_content(Path::new(""), attribute);
        let recorded = || entry(content('1', None), "e", Plan::sample());
        let attribute = key("e").attribute;

        plans.file.keep(recorded(), None);

        assert!(held(&attribute));
        assert!(!held(".#lib.crane-cargo.x.workspaces.\"tools\".plan"));

        plans.file.keep(
            Entry {
                looked_for_workspaces: false,
                ..recorded()
            },
            None,
        );

        assert!(!held(&attribute));
    }

    #[test]
    fn the_content_handed_over_is_used_until_forgotten() {
        let one = content('1', Some('2'));
        let (_dir, plans) = plans_for(Some(one.clone()));
        let checks = Fake::steady(content('1', Some('3')));
        let evaluations = Cell::new(0);

        plans.file.keep(entry(one, "e", Plan::sample()), None);

        evaluated(&plans, &checks, false, &evaluations).expect("a plan");
        assert_eq!(evaluations.get(), 0);

        plans.forget_content();
        evaluated(&plans, &checks, false, &evaluations).expect("a plan");
        assert_eq!(evaluations.get(), 1);
    }

    #[test]
    fn only_a_plan_for_the_content_the_flake_was_asked_for_looked_for_workspaces() {
        let one = content('1', None);
        let two = content('1', Some('2'));
        let (_dir, plans) = plans_for(Some(one.clone()));
        let evaluations = Cell::new(0);
        let recorded = || {
            let entry = plans.file.read().plans.remove(0);

            (entry.content, entry.looked_for_workspaces)
        };

        evaluated(&plans, &Fake::steady(one.clone()), false, &evaluations).expect("a plan");
        assert_eq!(recorded(), (one, true));

        plans.forget_content();
        evaluated(&plans, &Fake::steady(two.clone()), false, &evaluations).expect("a plan");
        assert_eq!(recorded(), (two, false));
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
        let written = fs::read(path(&plans.file)).expect("a file");
        let again = evaluated(&plans, &checks, false, &evaluations).expect("a plan");

        assert_eq!(evaluations.get(), 1);
        assert_eq!(again.notes, ["a note"]);
        assert_eq!(fs::read(path(&plans.file)).expect("a file"), written);
        assert_eq!(checks.asked.get(), 1);
    }

    #[test]
    fn a_miss_records_and_a_missing_derivation_evaluates_again() {
        let (_dir, plans) = plans();
        let checks = Fake::steady(content('1', Some('2')));
        let evaluations = Cell::new(0);

        evaluated(&plans, &checks, false, &evaluations).expect("a plan");

        assert!(found(&plans.file, &content('1', Some('2')), &key("e")).is_some());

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
        assert!(!path(&plans.file).exists());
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

            assert!(!path(&plans.file).exists());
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

        assert!(!path(&plans.file).exists());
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
        assert!(found(&plans.file, &content('2', None), &key("c")).is_some());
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
            found(&plans.file, &content('1', None), &key("e"))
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

        fs::create_dir_all(path(&plans.file)).expect("a directory in place of the file");

        let plan = evaluated(&plans, &checks, false, &evaluations).expect("a plan");

        assert_eq!(plan.profile_dir, "debug");
    }
}
