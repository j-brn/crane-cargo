//! The revisions a call that picks its own base tries, in their order, and the
//! first of them that is accepted.

use std::path::PathBuf;
use std::{iter, slice};

use anyhow::{Error, Result};

use crate::cache_dir::RecordRoot;
use crate::derivation::Derivation;
use crate::nix::{self, Plan};
use crate::recorded_base::{BaseFiles, BaseKind};
use crate::recorded_plan::RecordedPlans;
use crate::request::Base;
use crate::working_tree::{Commit, FlakeDir, WorkingTree};

// Each one costs an evaluation; the base to build comes on top.
const EVALUATED: usize = 5;

/// A revision to take the base of, with the derivation that base is expected
/// to have.
pub(crate) struct Candidate {
    pub(crate) revision: Commit,
    pub(crate) proposed: Option<Derivation>,
}

impl From<(Commit, Derivation)> for Candidate {
    fn from((revision, derivation): (Commit, Derivation)) -> Self {
        Self {
            revision,
            proposed: Some(derivation),
        }
    }
}

// What a candidate is taken for: its base as the store has it, or a base to
// build.
#[derive(Clone, Copy, PartialEq)]
enum Taken {
    FromStore,
    ToBuild,
}

// The candidates in the order they are tried. An error in `build` says why
// there is no base to build.
struct Order<O> {
    at_head: Option<Candidate>,
    own: Option<Candidate>,
    others: O,
    build: Option<Result<Candidate, String>>,
}

/// What a call that picks its own base looks at.
pub(crate) struct Search<'a> {
    pub(crate) tree: &'a WorkingTree,
    pub(crate) flake_dir: &'a FlakeDir,
    /// The name under `workspaces` of the call's Cargo workspace, when the
    /// flake's entry there gives the bases.
    pub(crate) workspace: Option<&'a str>,
    /// The `Cargo.lock` of the workspace.
    pub(crate) cargo_lock: PathBuf,
    pub(crate) plans: &'a RecordedPlans,
    /// Where the other worktrees keep their recorded bases.
    pub(crate) record_root: &'a RecordRoot,
    pub(crate) kind: BaseKind,
    pub(crate) profile: &'a str,
    /// The recorded base of this worktree.
    pub(crate) files: BaseFiles,
}

impl Search<'_> {
    /// The tree base an earlier call recorded for what `HEAD` now holds, a
    /// hint of what the base at `head` is.
    pub(crate) fn known_at(&self, head: &Commit) -> Option<Derivation> {
        let head_tree = self.tree.head_tree().ok()?;

        self.plans
            .tree_bases()
            .at(
                self.flake_dir.relative(),
                self.kind,
                self.profile,
                head,
                &head_tree,
            )
            .cloned()
    }

    /// The plan on the first accepted base and its revision. It tries `head`
    /// when `at_head` names its built base, then `own`, the usable record of
    /// this worktree, then those of the other worktrees and then `build`, the
    /// only one that need not be in the store. An error in `build` says why
    /// there is none. Worktrees and records that cannot be read give no base,
    /// so the call goes on without them.
    ///
    /// # Errors
    ///
    /// Gives the reason the last one was rejected, or `None` when there was
    /// nothing to try.
    pub(crate) fn accepted(
        &self,
        head: &Commit,
        at_head: Option<Derivation>,
        own: Option<Candidate>,
        build: Option<Result<Candidate, String>>,
        evaluate: &mut impl FnMut(Option<&Base>) -> Result<Plan>,
    ) -> Result<(Plan, Commit), Option<String>> {
        let tree = self.tree;
        let own_revision = own.as_ref().map(|own| own.revision.clone());
        let others = iter::once_with(|| {
            let dirs: Vec<PathBuf> = tree
                .worktree_git_dirs()
                .unwrap_or_default()
                .iter()
                .filter_map(|git_dir| self.record_root.dir(git_dir).ok())
                .collect();

            self.files.usable_in(&dirs, tree, own_revision.as_ref())
        })
        .flatten()
        .map(Candidate::from);
        let order = Order {
            at_head: at_head.map(|derivation| (head.clone(), derivation).into()),
            own,
            others,
            build,
        };
        let url = nix::flake_url(tree.root(), self.flake_dir.relative());

        first_accepted(
            order,
            |revision, taken| {
                let differs = |paths| tree.differs(revision, paths).map_err(|e| last_line(&e));

                if differs(self.flake_dir.files())? {
                    return Err(format!(
                        "flake.nix or flake.lock differ from {}",
                        revision.short()
                    ));
                }

                // Another lock file gives another dependency base, which Nix
                // rejects. The base to build is left to Nix, for its note.
                if taken == Taken::FromStore && differs(slice::from_ref(&self.cargo_lock))? {
                    return Err(format!("Cargo.lock differs from {}", revision.short()));
                }

                Ok(())
            },
            |candidate| {
                let base = base_at(
                    &url,
                    self.workspace,
                    &candidate.revision,
                    candidate.proposed.as_ref(),
                );

                match evaluate(Some(&base)) {
                    Ok(plan) if plan.workspace_base => Ok(plan),
                    Ok(plan) => Err(plan.notes.join("; ")),
                    Err(error) => Err(last_line(&error)),
                }
            },
            Derivation::outputs_valid,
        )
    }
}

/// The base of `revision` at the flake `url`, from the entry of `workspace` under
/// `workspaces` if there is one, with `proposed` as the derivation it is expected
/// to have.
pub(crate) fn base_at(
    url: &str,
    workspace: Option<&str>,
    revision: &Commit,
    proposed: Option<&Derivation>,
) -> Base {
    Base {
        flake: nix::flake_reference(url, revision.as_str()),
        workspace: workspace.map(ToOwned::to_owned),
        proposed: proposed.cloned(),
        revision: revision.clone(),
    }
}

/// The last line of `error` that says something, for a note.
pub(crate) fn last_line(error: &Error) -> String {
    let text = error.to_string();

    text.lines()
        .rfind(|line| !line.trim().is_empty())
        .unwrap_or_default()
        .trim()
        .to_owned()
}

// A revision is evaluated once: an accepted base at the revision to build that
// is not in the store is kept for the end.
fn first_accepted(
    order: Order<impl IntoIterator<Item = Candidate>>,
    allowed: impl Fn(&Commit, Taken) -> Result<(), String>,
    mut plan_on: impl FnMut(&Candidate) -> Result<Plan, String>,
    in_store: impl Fn(&Derivation) -> bool,
) -> Result<(Plan, Commit), Option<String>> {
    let build = order.build;
    let stored = order
        .at_head
        .into_iter()
        .chain(order.own)
        .chain(order.others);
    let to_build = build
        .as_ref()
        .and_then(|build| build.as_ref().ok())
        .map(|build| build.revision.clone());
    let mut tried: Vec<Commit> = Vec::new();
    let mut unbuilt = None;
    let mut reason = None;

    for candidate in stored {
        if tried.contains(&candidate.revision) {
            continue;
        }

        if let Err(why) = allowed(&candidate.revision, Taken::FromStore) {
            reason = Some(why);
            continue;
        }

        tried.push(candidate.revision.clone());

        match plan_on(&candidate) {
            Ok(plan) if plan.artifacts.as_ref().is_some_and(&in_store) => {
                return Ok((plan, candidate.revision));
            }
            Ok(plan) => {
                reason = Some(format!(
                    "the base at {} is not in the store",
                    candidate.revision.short()
                ));

                if to_build.as_ref() == Some(&candidate.revision) {
                    unbuilt = Some(plan);
                }
            }
            Err(why) => reason = Some(why),
        }

        if tried.len() == EVALUATED {
            break;
        }
    }

    match build {
        None => Err(reason),
        Some(Err(why)) => Err(Some(why)),
        Some(Ok(build)) => {
            if let Some(plan) = unbuilt {
                return Ok((plan, build.revision));
            }

            if tried.contains(&build.revision) {
                return Err(reason);
            }

            allowed(&build.revision, Taken::ToBuild)
                .and_then(|()| plan_on(&build))
                .map(|plan| (plan, build.revision))
                .map_err(Some)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Candidate, Order, Taken, first_accepted};
    use crate::derivation::Derivation;
    use crate::nix::Plan;
    use crate::working_tree::Commit;

    fn candidate(digit: char) -> Candidate {
        Candidate {
            revision: Commit::repeating(digit),
            proposed: None,
        }
    }

    // The base at revision `n` is built when `n` is in `built`, rejected when it
    // is in `rejected`, and ruled out before that when it is in `differing`.
    struct Fake {
        built: &'static str,
        rejected: &'static str,
        differing: &'static str,
    }

    impl Fake {
        fn run(
            &self,
            stored: &str,
            build: Option<Result<char, String>>,
        ) -> (Result<char, Option<String>>, String) {
            self.run_in_order(Order {
                at_head: None,
                own: None,
                others: stored.chars().map(candidate).collect(),
                build: build.map(|build| build.map(candidate)),
            })
        }

        fn run_in_order(
            &self,
            order: Order<Vec<Candidate>>,
        ) -> (Result<char, Option<String>>, String) {
            let digit = |revision: &Commit| revision.as_str().chars().next().expect("a digit");
            let mut evaluated = String::new();
            let result = first_accepted(
                order,
                |revision, taken| {
                    if taken == Taken::FromStore && self.differing.contains(digit(revision)) {
                        Err(format!("{} differs", digit(revision)))
                    } else {
                        Ok(())
                    }
                },
                |candidate| {
                    let revision = digit(&candidate.revision);

                    evaluated.push(revision);

                    if self.rejected.contains(revision) {
                        return Err(format!("{revision} is rejected"));
                    }

                    Ok(Plan {
                        artifacts: Some(Derivation::repeating(revision, "x-test-build-0.1.0")),
                        ..Plan::sample()
                    })
                },
                |derivation| self.built.contains(&derivation.file_name()[..1]),
            );

            (result.map(|(_, revision)| digit(&revision)), evaluated)
        }
    }

    #[test]
    fn the_first_accepted_built_base_in_order_is_taken() {
        let fake = Fake {
            built: "234",
            rejected: "2",
            differing: "1",
        };

        assert_eq!(fake.run("1234", None), (Ok('3'), "23".into()));
        assert_eq!(fake.run("12", Some(Ok('9'))), (Ok('9'), "29".into()));
        assert_eq!(
            fake.run("56", None),
            (
                Err(Some("the base at 6666666 is not in the store".into())),
                "56".into()
            )
        );
        assert_eq!(fake.run("", None), (Err(None), String::new()));
    }

    #[test]
    fn the_reason_is_that_of_the_last_one_or_why_nothing_is_built() {
        let fake = Fake {
            built: "",
            rejected: "29",
            differing: "1",
        };
        let rejected = |text: &str| Err(Some(text.to_owned()));

        assert_eq!(fake.run("21", None).0, rejected("1 differs"));
        assert_eq!(fake.run("2", Some(Ok('9'))).0, rejected("9 is rejected"));
        assert_eq!(
            fake.run("2", Some(Err("failed".into()))).0,
            rejected("failed")
        );
    }

    #[test]
    fn the_revision_to_build_is_evaluated_once() {
        let fake = Fake {
            built: "",
            rejected: "2",
            differing: "3",
        };

        assert_eq!(fake.run("11", Some(Ok('1'))), (Ok('1'), "1".into()));
        assert_eq!(
            fake.run("2", Some(Ok('2'))),
            (Err(Some("2 is rejected".into())), "2".into())
        );
        assert_eq!(fake.run("3", Some(Ok('3'))), (Ok('3'), "3".into()));
    }

    #[test]
    fn head_comes_before_the_own_record_the_others_and_the_base_to_build() {
        let fake = Fake {
            built: "",
            rejected: "1234",
            differing: "",
        };
        let order = Order {
            at_head: Some(candidate('1')),
            own: Some(candidate('2')),
            others: vec![candidate('3')],
            build: Some(Ok(candidate('4'))),
        };

        assert_eq!(fake.run_in_order(order).1, "1234");
    }

    #[test]
    fn only_evaluated_candidates_count_against_the_limit() {
        let fake = Fake {
            built: "7",
            rejected: "89abcd",
            differing: "123456",
        };

        assert_eq!(fake.run("123456112", None).1, "");
        assert_eq!(fake.run("1234561127", None), (Ok('7'), "7".into()));
        assert_eq!(fake.run("89abc7", None).1, "89abc");
        assert_eq!(
            fake.run("89abcd", Some(Ok('0'))),
            (Ok('0'), "89abc0".into())
        );
    }
}
