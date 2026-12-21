//! Which workspace base a call of `test`, `build` or `clippy` uses, and what
//! it keeps as the recorded base.

use std::path::{Path, PathBuf};
use std::{fs, io, slice};

use anyhow::{Error, Result};

use crate::nix::{self, Derivation, Mode, OutLink, Plan};
use crate::recorded_base::{BaseFiles, BaseRecord};
use crate::request::{Base, Subcommand};
use crate::working_tree::{Commit, WorkingTree};

/// The plan a call runs and what it keeps as its recorded base.
pub(crate) struct Chosen {
    pub(crate) plan: Plan,
    keep: Keep,
}

enum Keep {
    Nothing,
    Explicit {
        files: BaseFiles,
        head: Commit,
    },
    Picked {
        files: BaseFiles,
        revision: Commit,
        head: Commit,
        on_clean_tree: bool,
    },
    TreeBase {
        files: BaseFiles,
        head: Commit,
    },
}

/// The plan without a workspace base.
///
/// # Errors
///
/// Fails when the plan cannot be evaluated.
pub(crate) fn without(evaluate: impl FnOnce(Option<&Base>) -> Result<Plan>) -> Result<Chosen> {
    Ok(Chosen {
        plan: evaluate(None)?,
        keep: Keep::Nothing,
    })
}

/// The plan on the workspace base of `--base <rev>`, or without one and with
/// a note when that plan cannot be evaluated. The base is recorded when the
/// revision is `HEAD`.
///
/// # Errors
///
/// Fails when the plan without a base cannot be evaluated or `HEAD` cannot
/// be read.
pub(crate) fn explicit(
    tree: &WorkingTree,
    files: BaseFiles,
    base: &Base,
    mut evaluate: impl FnMut(Option<&Base>) -> Result<Plan>,
) -> Result<Chosen> {
    let base = with_proposal(base.clone(), files.read().derivation_at(&base.revision));
    let plan = match evaluate(Some(&base)) {
        Ok(plan) => plan,
        Err(error) => {
            let mut plan = evaluate(None)?;

            plan.notes.insert(
                0,
                format!(
                    "the workspace base is unavailable ({}); using the dependency base",
                    last_line(&error)
                ),
            );
            plan
        }
    };
    let keep = match tree.head()? {
        Some(head) if plan.workspace_base && head == base.revision => {
            Keep::Explicit { files, head }
        }
        Some(_) | None => Keep::Nothing,
    };

    Ok(Chosen { plan, keep })
}

/// The plan on a workspace base the call picks itself. A clean tree runs
/// without one when its runs are built or the plan's artifacts are its own
/// built base, takes the base at `HEAD` when that is built, and otherwise
/// tries the recorded base. A dirty tree tries the recorded base, then the
/// base at `HEAD`, skipping a revision whose base failed to build, then none.
///
/// # Errors
///
/// Fails when git cannot be read or the plan without a base cannot be
/// evaluated.
pub(crate) fn automatic(
    tree: &WorkingTree,
    flake_files: &[PathBuf],
    files: BaseFiles,
    evaluate: impl FnMut(Option<&Base>) -> Result<Plan>,
) -> Result<Chosen> {
    let Some(head) = tree.head()? else {
        return without(evaluate);
    };

    if tree.is_clean()? {
        on_clean_tree(tree, flake_files, files, head, evaluate)
    } else {
        on_dirty_tree(tree, flake_files, files, head, evaluate)
    }
}

fn on_clean_tree(
    tree: &WorkingTree,
    flake_files: &[PathBuf],
    files: BaseFiles,
    head: Commit,
    mut evaluate: impl FnMut(Option<&Base>) -> Result<Plan>,
) -> Result<Chosen> {
    let mut plan = evaluate(None)?;
    let tree_base_built = plan
        .tree_base
        .as_ref()
        .is_some_and(Derivation::outputs_valid);
    let record = files.read();
    let candidate = if tree_base_built {
        Some(&head)
    } else {
        record
            .usable(tree)
            .filter(|revision| record.failed() != Some(revision))
    };

    if let Some(candidate) = candidate
        && !(tree_base_built && plan.artifacts == plan.tree_base)
        && !plan.runs.iter().all(Derivation::outputs_valid)
    {
        match first_accepted(
            tree,
            flake_files,
            &[candidate],
            |revision| proposal(revision, &head, plan.tree_base.as_ref(), &record),
            &mut evaluate,
        ) {
            Ok((picked, revision)) => {
                return Ok(Chosen::picked(picked, files, revision, head, true));
            }
            Err(reason) => plan.notes.push(format!("no workspace base: {reason}")),
        }
    }

    Ok(Chosen {
        plan,
        keep: Keep::TreeBase { files, head },
    })
}

fn on_dirty_tree(
    tree: &WorkingTree,
    flake_files: &[PathBuf],
    files: BaseFiles,
    head: Commit,
    mut evaluate: impl FnMut(Option<&Base>) -> Result<Plan>,
) -> Result<Chosen> {
    let record = files.read();
    let attempt = match candidates(record.usable(tree), &head, record.failed()).as_slice() {
        [] => Err(format!(
            "its build at {} failed; --base HEAD tries again",
            head.short()
        )),
        candidates => first_accepted(
            tree,
            flake_files,
            candidates,
            |revision| proposal(revision, &head, None, &record),
            &mut evaluate,
        ),
    };

    match attempt {
        Ok((plan, revision)) => Ok(Chosen::picked(plan, files, revision, head, false)),
        Err(reason) => {
            let mut plan = evaluate(None)?;

            plan.notes.push(format!("no workspace base: {reason}"));

            Ok(Chosen {
                plan,
                keep: Keep::Nothing,
            })
        }
    }
}

fn candidates<'a>(
    recorded: Option<&'a Commit>,
    head: &'a Commit,
    failed: Option<&Commit>,
) -> Vec<&'a Commit> {
    let mut candidates: Vec<&Commit> = recorded
        .into_iter()
        .chain([head])
        .filter(|revision| Some(*revision) != failed)
        .collect();

    candidates.dedup();
    candidates
}

// A candidate whose flake files differ from the working tree's is skipped
// unevaluated, so an edited flake never has the committed one evaluated.
fn first_accepted<'p>(
    tree: &WorkingTree,
    flake_files: &[PathBuf],
    candidates: &[&Commit],
    proposal_of: impl Fn(&Commit) -> Option<&'p Derivation>,
    evaluate: &mut impl FnMut(Option<&Base>) -> Result<Plan>,
) -> Result<(Plan, Commit), String> {
    let mut url = None;
    let mut reason = String::new();

    for revision in candidates {
        reason = match tree.differs(revision, flake_files) {
            Ok(false) => {
                let url = match &url {
                    Some(url) => url,
                    None => url.insert(nix::resolved_url().map_err(|error| last_line(&error))?),
                };

                let base = with_proposal(base_at(url, revision), proposal_of(revision));

                match evaluate(Some(&base)) {
                    Ok(plan) if plan.workspace_base => return Ok((plan, (*revision).clone())),
                    Ok(plan) => plan.notes.join("; "),
                    Err(error) => last_line(&error),
                }
            }
            Ok(true) => format!("flake.nix or flake.lock differ from {}", revision.short()),
            Err(error) => last_line(&error),
        };
    }

    Err(reason)
}

/// The base of `revision` at the flake `url`.
pub(crate) fn base_at(url: &str, revision: &Commit) -> Base {
    Base {
        flake: nix::flake_reference(url, revision.as_str()),
        proposed: None,
        revision: revision.clone(),
    }
}

// The clean tree's own base is what the base at `HEAD` evaluates to, and the
// recorded derivation is what the base at its revision evaluated to before.
fn proposal<'a>(
    revision: &Commit,
    head: &Commit,
    tree_base: Option<&'a Derivation>,
    record: &'a BaseRecord,
) -> Option<&'a Derivation> {
    tree_base
        .filter(|_| revision == head)
        .or_else(|| record.derivation_at(revision))
}

fn with_proposal(base: Base, proposal: Option<&Derivation>) -> Base {
    Base {
        proposed: proposal.map(|derivation| derivation.as_str().to_owned()),
        ..base
    }
}

fn last_line(error: &Error) -> String {
    let text = error.to_string();

    text.lines()
        .rfind(|line| !line.trim().is_empty())
        .unwrap_or_default()
        .trim()
        .to_owned()
}

// A link left at the old artifacts would keep them from being collected.
fn unlink(link: &Path) {
    if let Err(error) = fs::remove_file(link)
        && error.kind() != io::ErrorKind::NotFound
    {
        eprintln!("warning: cannot remove {}: {error}", link.display());
    }
}

fn build(derivation: &Derivation, link: &Path) -> Result<()> {
    nix::build(
        slice::from_ref(derivation),
        Mode::Build,
        &OutLink::Root(link.to_owned()),
    )
    .map(drop)
}

impl Chosen {
    fn picked(
        plan: Plan,
        files: BaseFiles,
        revision: Commit,
        head: Commit,
        on_clean_tree: bool,
    ) -> Self {
        Self {
            plan,
            keep: Keep::Picked {
                files,
                revision,
                head,
                on_clean_tree,
            },
        }
    }

    /// Builds the plan's artifacts and keeps its base. A base the call records
    /// is linked as the recorded base, other artifacts at
    /// `<directory>/<subcommand>-<profile>-artifacts`.
    /// The artifacts link is removed when the call links the artifacts as the
    /// recorded base.
    /// When an automatic base fails to build, the call goes on with the plan
    /// `evaluate` gives without a base. A picked base is named in a note.
    ///
    /// # Errors
    ///
    /// Fails when the artifacts the call goes on with cannot be built.
    pub(crate) fn build_artifacts(
        self,
        directory: &Path,
        subcommand: Subcommand,
        profile: &str,
        evaluate: impl FnOnce(Option<&Base>) -> Result<Plan>,
    ) -> Result<Self> {
        let link = directory.join(format!(
            "{}-{profile}-artifacts",
            subcommand.planned().name()
        ));
        let chosen = match (&self.keep, &self.plan.artifacts) {
            (Keep::Explicit { files, head }, Some(artifacts)) => {
                build(artifacts, files.link())?;
                files.keep(head, artifacts);
                unlink(&link);

                return Ok(self);
            }
            (
                Keep::Picked {
                    files, revision, ..
                },
                Some(artifacts),
            ) => {
                let action = if artifacts.outputs_valid() {
                    "using"
                } else {
                    "built"
                };

                if build(artifacts, files.link()).is_ok() {
                    files.keep(revision, artifacts);
                    eprintln!("note: {action} the workspace base at {}", revision.short());
                    unlink(&link);

                    return Ok(self);
                }

                files.mark_failed(revision);
                eprintln!(
                    "note: no workspace base: building it at {} failed",
                    revision.short()
                );

                self.without_base(evaluate)?
            }
            (Keep::Explicit { .. } | Keep::Picked { .. }, None)
            | (Keep::Nothing | Keep::TreeBase { .. }, _) => self,
        };

        if let Some(artifacts) = &chosen.plan.artifacts {
            build(artifacts, &link)?;
        }

        chosen.keep_tree_base();

        Ok(chosen)
    }

    fn without_base(self, evaluate: impl FnOnce(Option<&Base>) -> Result<Plan>) -> Result<Self> {
        let keep = match self.keep {
            Keep::Picked {
                files,
                head,
                on_clean_tree: true,
                ..
            } => Keep::TreeBase { files, head },
            Keep::Nothing | Keep::Explicit { .. } | Keep::Picked { .. } | Keep::TreeBase { .. } => {
                Keep::Nothing
            }
        };

        Ok(Self {
            plan: evaluate(None)?,
            keep,
        })
    }

    /// Records the working tree's own base at `HEAD` once its outputs are
    /// valid, for a plan without a workspace base on a clean tree, and links it
    /// again when its link is gone.
    pub(crate) fn keep_tree_base(&self) {
        let (Keep::TreeBase { files, head }, Some(derivation)) = (&self.keep, &self.plan.tree_base)
        else {
            return;
        };

        if !derivation.outputs_valid() || (files.names(head, derivation) && files.link().exists()) {
            return;
        }

        match build(derivation, files.link()) {
            Ok(()) => files.keep(head, derivation),
            Err(error) => eprintln!("warning: cannot link the workspace base: {error:#}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{candidates, proposal};
    use crate::nix::Derivation;
    use crate::recorded_base::BaseRecord;
    use crate::working_tree::Commit;

    #[test]
    fn head_is_proposed_the_tree_base_and_the_recorded_revision_its_derivation() {
        let (recorded, head, other) = (
            Commit::repeating('1'),
            Commit::repeating('2'),
            Commit::repeating('3'),
        );
        let (tree_base, kept) = (
            Derivation::repeating('a', "x-test-build-0.1.0"),
            Derivation::repeating('b', "x-test-build-0.1.0"),
        );
        let record_at = |revision: &Commit| -> BaseRecord {
            serde_json::from_value(json!({"revision": revision, "derivation": kept}))
                .expect("a record")
        };
        let (at_recorded, at_head) = (record_at(&recorded), record_at(&head));
        let empty = BaseRecord::default();

        assert_eq!(
            proposal(&head, &head, Some(&tree_base), &empty),
            Some(&tree_base)
        );
        assert_eq!(
            proposal(&head, &head, Some(&tree_base), &at_head),
            Some(&tree_base)
        );
        assert_eq!(proposal(&head, &head, None, &at_head), Some(&kept));
        assert_eq!(
            proposal(&recorded, &head, Some(&tree_base), &at_recorded),
            Some(&kept)
        );
        assert_eq!(proposal(&head, &head, None, &at_recorded), None);
        assert_eq!(
            proposal(&other, &head, Some(&tree_base), &at_recorded),
            None
        );
        assert_eq!(proposal(&head, &head, None, &empty), None);
    }

    #[test]
    fn a_dirty_tree_tries_the_recorded_base_then_head_unless_it_failed() {
        let (recorded, head, other) = (
            Commit::repeating('1'),
            Commit::repeating('2'),
            Commit::repeating('3'),
        );

        assert_eq!(candidates(None, &head, None), [&head]);
        assert_eq!(candidates(None, &head, Some(&other)), [&head]);
        assert!(candidates(None, &head, Some(&head)).is_empty());
        assert_eq!(candidates(Some(&recorded), &head, None), [&recorded, &head]);
        assert_eq!(candidates(Some(&recorded), &head, Some(&head)), [&recorded]);
        assert_eq!(candidates(Some(&recorded), &head, Some(&recorded)), [&head]);
        assert_eq!(candidates(Some(&head), &head, None), [&head]);
        assert!(candidates(Some(&head), &head, Some(&head)).is_empty());
    }
}
