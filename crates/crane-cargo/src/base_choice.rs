//! Which workspace base a call of `test`, `build`, `clippy` or `run` uses, and
//! what it keeps as the recorded base.

use std::path::Path;
use std::{fs, io, mem};

use anyhow::Result;

use crate::base_candidates::{self, Candidate, Search};
use crate::derivation::Derivation;
use crate::nix::Plan;
use crate::nix_build;
use crate::recorded_base::{BaseFiles, BaseKind, BaseRecord};
use crate::request::{Base, Subcommand};
use crate::terminal;
use crate::working_tree::{Commit, WorkingTree};

/// The plan a call runs and what it keeps as its recorded base.
pub(crate) struct Chosen {
    pub(crate) plan: Plan,
    /// Why the base of `--base <rev>` is not used.
    pub(crate) warning: Option<String>,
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
        warning: None,
        keep: Keep::Nothing,
    })
}

/// The plan on the workspace base of `--base <rev>`, or on the dependency base
/// and with a warning when that base cannot be used. The base is recorded when
/// the revision is `HEAD`.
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
    let base =
        base_candidates::with_proposal(base.clone(), files.read().derivation_at(&base.revision));
    let (plan, warning) = match evaluate(Some(&base)) {
        Ok(plan) if plan.workspace_base => (plan, None),
        Ok(mut plan) => {
            let reasons = mem::take(&mut plan.notes).join("; ");

            (plan, Some(reasons))
        }
        Err(error) => (
            evaluate(None)?,
            Some(format!(
                "the workspace base is unavailable ({}); using the dependency base",
                base_candidates::last_line(&error)
            )),
        ),
    };
    let keep = match tree.head()? {
        Some(head) if plan.workspace_base && head == base.revision => {
            Keep::Explicit { files, head }
        }
        Some(_) | None => Keep::Nothing,
    };

    Ok(Chosen {
        plan,
        warning,
        keep,
    })
}

/// The plan on a workspace base the call picks itself. A clean tree runs
/// without one when its runs are built or they are the tree's own build.
/// Otherwise the first base that is accepted is taken: the one at `HEAD` when
/// it is in the store, the recorded one, the recorded ones of other worktrees,
/// and the one at `HEAD` built, unless its build failed. On a clean tree only
/// a package base outside the release profile is built. Else the call runs
/// without one.
///
/// # Errors
///
/// Fails when git cannot be read or the plan without a base cannot be
/// evaluated.
pub(crate) fn automatic(
    search: Search<'_>,
    evaluate: impl FnMut(Option<&Base>) -> Result<Plan>,
) -> Result<Chosen> {
    let Some(head) = search.tree.head()? else {
        return without(evaluate);
    };

    if search.tree.is_clean()? {
        on_clean_tree(search, head, evaluate)
    } else {
        on_dirty_tree(search, head, evaluate)
    }
}

fn on_clean_tree(
    search: Search<'_>,
    head: Commit,
    mut evaluate: impl FnMut(Option<&Base>) -> Result<Plan>,
) -> Result<Chosen> {
    let mut plan = evaluate(None)?;

    if !plan.is_own_build() && !plan.runs.iter().all(Derivation::outputs_valid) {
        let record = search.files.read();
        let own = record.usable(search.tree).map(Candidate::from);
        let at_head = plan.tree_base.clone().filter(Derivation::outputs_valid);
        // A release build without a base is the derivation of `checks.package`.
        let build = (search.kind == BaseKind::Package && search.profile != "release")
            .then(|| base_to_build(&record, &head, plan.tree_base.clone()));

        match search.accepted(&head, at_head, own, build, &mut evaluate) {
            Ok((picked, revision)) => {
                return Ok(Chosen::picked(picked, search.files, revision, head, true));
            }
            Err(Some(reason)) => plan.notes.push(format!("no workspace base: {reason}")),
            Err(None) => {}
        }
    }

    Ok(Chosen {
        plan,
        warning: None,
        keep: Keep::TreeBase {
            files: search.files,
            head,
        },
    })
}

fn on_dirty_tree(
    search: Search<'_>,
    head: Commit,
    mut evaluate: impl FnMut(Option<&Base>) -> Result<Plan>,
) -> Result<Chosen> {
    let record = search.files.read();
    let own = record.usable(search.tree).map(Candidate::from);
    let known = if own.as_ref().is_some_and(|own| own.revision == head) {
        None
    } else {
        search.known_at(&head)
    };
    let at_head = known.clone().filter(Derivation::outputs_valid);
    let build = base_to_build(&record, &head, known);

    match search.accepted(&head, at_head, own, Some(build), &mut evaluate) {
        Ok((plan, revision)) => Ok(Chosen::picked(plan, search.files, revision, head, false)),
        Err(reason) => {
            let mut plan = evaluate(None)?;

            if let Some(reason) = reason {
                plan.notes.push(format!("no workspace base: {reason}"));
            }

            Ok(Chosen {
                plan,
                warning: None,
                keep: Keep::Nothing,
            })
        }
    }
}

// The base at `head` to build, or why there is none. `known` is what its
// derivation is expected to be.
fn base_to_build(
    record: &BaseRecord,
    head: &Commit,
    known: Option<Derivation>,
) -> Result<Candidate, String> {
    if record.failed() == Some(head) {
        return Err(format!(
            "its build at {} failed; --base HEAD tries again",
            head.short()
        ));
    }

    Ok(Candidate {
        revision: head.clone(),
        proposed: known.or_else(|| record.derivation_at(head).cloned()),
    })
}

// A link left at the old artifacts would keep them from being collected.
fn unlink(link: &Path) {
    if let Err(error) = fs::remove_file(link)
        && error.kind() != io::ErrorKind::NotFound
    {
        terminal::warning(&format!("cannot remove {}: {error}", link.display()));
    }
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
            warning: None,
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
                nix_build::build_base(artifacts, files.link())?;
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

                let Err(error) = nix_build::build_base(artifacts, files.link()) else {
                    files.keep(revision, artifacts);
                    terminal::note(&format!(
                        "{action} the workspace base at {}",
                        revision.short()
                    ));
                    unlink(&link);

                    return Ok(self);
                };

                files.mark_failed(revision);
                nix_build::print_unexplained(&error);
                terminal::warning(&format!(
                    "building the workspace base at {} failed; going on without one",
                    revision.short()
                ));

                self.without_base(evaluate)?
            }
            (Keep::Explicit { .. } | Keep::Picked { .. }, None)
            | (Keep::Nothing | Keep::TreeBase { .. }, _) => self,
        };

        if let Some(artifacts) = &chosen.plan.artifacts {
            nix_build::build_base(artifacts, &link)?;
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
            warning: None,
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

        match nix_build::build_base(derivation, files.link()) {
            Ok(()) => files.keep(head, derivation),
            Err(error) => {
                nix_build::print_unexplained(&error);
                terminal::warning(&format!("cannot link the workspace base: {error:#}"));
            }
        }
    }
}
