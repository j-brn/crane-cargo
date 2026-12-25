//! The sequence of one call: plan, build and what follows the runs.

use std::env;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Result, bail};

use crate::after_run::{self, AfterRun};
use crate::base_candidates::{self, Search};
use crate::base_choice::{self, Chosen};
use crate::cache_dir::RecordRoot;
use crate::cargo_args::{Parsed, Rejected};
use crate::cli::{BaseFlag, OwnFlags};
use crate::filter::Changed;
use crate::nix::{self, Evaluation, Offer, Plan};
use crate::process;
use crate::real_cargo::{self, Reason};
use crate::recorded_base::{BaseFiles, BaseKind};
use crate::recorded_plan::{self, Live, RecordedPlans};
use crate::request::{Base, Request, Subcommand};
use crate::terminal::{self, printable};
use crate::working_tree::{self, FlakeDir, WorkingTree};
use crate::workspace::{Binary, Workspace};

struct Call {
    subcommand: Subcommand,
    own: OwnFlags<Base>,
    parsed: Parsed,
    tree: WorkingTree,
    flake_dir: FlakeDir,
    workspace: Workspace,
    system: String,
    link_dir: PathBuf,
    record_root: RecordRoot,
    record_dir: Option<PathBuf>,
    plans: RecordedPlans,
    binary: Option<Binary>,
}

/// Runs `subcommand` with its own flags and the arguments for cargo, or hands
/// the call to the real cargo: when invoked as `cargo` with a rejected
/// argument, before looking for a project, and outside a crane-cargo project
/// under both names, whatever the arguments.
///
/// A `run` call ends by replacing this process with the program it built.
///
/// # Errors
///
/// Fails when the arguments are rejected in a crane-cargo project, an
/// untracked source file is not added, or a command it relies on fails.
pub(crate) fn run(subcommand: Subcommand, own: OwnFlags, args: &[String]) -> Result<()> {
    let parsed = Parsed::parse(subcommand, args);

    if let Err(error) = &parsed
        && error.is::<Rejected>()
    {
        real_cargo::hand_over(Reason::RejectedArguments)?;
    }

    terminal::set_verbose(parsed.as_ref().is_ok_and(|parsed| parsed.verbose));

    let Some(project) = project(own.evaluate)? else {
        return real_cargo::hand_over(Reason::NotAProject);
    };
    let call = Call::open(subcommand, own, parsed?, project)?;
    let (request, chosen) = call.plan_with_untracked()?;

    for note in &chosen.plan.notes {
        terminal::note(note);
    }

    if let Some(warning) = &chosen.warning {
        terminal::warning(warning);
    }

    match call.execute(&request, chosen)? {
        Some(mut program) => {
            terminal::announce("Running", &program.get_program().to_string_lossy());

            process::replace(&mut program)
        }
        None => Ok(()),
    }
}

struct Project {
    tree: WorkingTree,
    flake_dir: FlakeDir,
    system: String,
    link_dir: PathBuf,
    record_root: RecordRoot,
    record_dir: Option<PathBuf>,
    plans: RecordedPlans,
}

// A plan recorded for the content now was evaluated from the same flake, so
// the flake still offers crane-cargo and is not asked again.
fn project(force: bool) -> Result<Option<Project>> {
    let Some(tree) = WorkingTree::open()? else {
        return Ok(None);
    };
    let Some(flake_dir) = tree.flake_dir(&env::current_dir()?) else {
        return Ok(None);
    };

    terminal::status("Evaluating", "the flake");

    let config = nix::config()?;
    let system = nix::system_in(&config)?;
    let git_dir = tree.git_dir()?;
    let record_root = RecordRoot::of_user();
    let record_dir = record_root.dir(&git_dir);
    let plans = RecordedPlans::new(record_dir.as_deref().ok(), &config);
    let live = Live::new(&tree, &flake_dir);
    let offer = if !force && plans.holds_plan_for_content(&live, flake_dir.relative()) {
        Offer::Offered
    } else {
        nix::offer(flake_dir.path(), &system)?
    };

    match offer {
        Offer::Offered => Ok(Some(Project {
            plans,
            link_dir: git_dir.join("crane-cargo"),
            record_root,
            record_dir: record_dir
                .inspect_err(|error| {
                    terminal::warning(&format!("running without records: {error:#}"));
                })
                .ok(),
            tree,
            flake_dir,
            system,
        })),
        Offer::NotOffered => Ok(None),
        Offer::Unevaluated(reason) => {
            terminal::warning(&format!("running the real cargo: {reason}"));

            Ok(None)
        }
    }
}

fn resolve_base(tree: &WorkingTree, flake_dir: &FlakeDir, revision: &str) -> Result<Base> {
    let revision = tree.resolve(revision)?;

    Ok(base_candidates::base_at(
        &nix::flake_url(tree.root(), flake_dir.relative()),
        &revision,
    ))
}

fn changed_revision(base: &BaseFlag<Base>) -> &str {
    match base {
        BaseFlag::Revision(base) => base.revision.as_str(),
        BaseFlag::Automatic | BaseFlag::None => "HEAD",
    }
}

impl Call {
    fn open(
        subcommand: Subcommand,
        own: OwnFlags,
        mut parsed: Parsed,
        project: Project,
    ) -> Result<Self> {
        let workspace = Workspace::load(Path::new("."))?;
        let binary = match subcommand {
            Subcommand::Run => {
                let package = parsed.packages().first().map(String::as_str);
                let binary = workspace.binary_to_run(package, parsed.bins())?.clone();

                parsed.select_binary(&binary);

                Some(binary)
            }
            Subcommand::Test
            | Subcommand::Build
            | Subcommand::Clippy
            | Subcommand::Check
            | Subcommand::Doc
            | Subcommand::LlvmCov
            | Subcommand::Tarpaulin => {
                if let Some(member) = workspace.member_at(&env::current_dir()?) {
                    parsed.default_package(&member.name);
                }

                None
            }
        };
        let base = match own.base {
            BaseFlag::Automatic => BaseFlag::Automatic,
            BaseFlag::None => BaseFlag::None,
            BaseFlag::Revision(revision) => {
                BaseFlag::Revision(resolve_base(&project.tree, &project.flake_dir, &revision)?)
            }
        };

        Ok(Self {
            subcommand,
            own: OwnFlags {
                base,
                changed: own.changed,
                rerun: own.rerun,
                add_untracked: own.add_untracked,
                evaluate: own.evaluate,
            },
            parsed,
            tree: project.tree,
            flake_dir: project.flake_dir,
            workspace,
            system: project.system,
            link_dir: project.link_dir,
            record_root: project.record_root,
            record_dir: project.record_dir,
            plans: project.plans,
            binary,
        })
    }

    fn plan_with_untracked(&self) -> Result<(Request, Chosen)> {
        let planned = self.plan()?;
        let untracked = working_tree::seen_by_build(
            &self
                .tree
                .untracked_outside(&self.workspace.target_directory)?,
            &planned.1.plan.source_entries,
        );
        if untracked.is_empty() {
            return Ok(planned);
        }

        if !self.own.add_untracked {
            let list: Vec<String> = untracked
                .iter()
                .map(|path| printable(&path.display().to_string()))
                .collect();

            bail!(
                "untracked files the build may need:\n  {}\nrun git add -N on them or pass --add-untracked",
                list.join("\n  ")
            );
        }

        self.tree.add_intent(&untracked)?;
        self.plans.forget_content();

        self.plan()
    }

    fn plan(&self) -> Result<(Request, Chosen)> {
        let (request, mut notes) = self.request()?;
        let mut chosen = self.choose(&request)?;

        notes.append(&mut chosen.plan.notes);
        chosen.plan.notes = notes;

        Ok((request, chosen))
    }

    fn request(&self) -> Result<(Request, Vec<String>)> {
        let changed_filterset = if self.own.changed {
            self.changed_filterset()?
        } else {
            None
        };
        let parsed = self
            .parsed
            .clone()
            .with_filterset(&self.workspace.members, changed_filterset.as_deref());
        let mut notes = Vec::new();
        let doctest_args = match (
            self.subcommand,
            parsed.doctest_args(&self.workspace.members),
        ) {
            (Subcommand::Test, Ok(args)) => Some(args),
            (Subcommand::Test, Err(reason)) => {
                notes.push(format!("doctests skipped: {reason}"));
                None
            }
            (
                Subcommand::Build
                | Subcommand::Clippy
                | Subcommand::Check
                | Subcommand::Doc
                | Subcommand::LlvmCov
                | Subcommand::Tarpaulin
                | Subcommand::Run,
                _,
            ) => None,
        };
        let request = Request::new(
            self.subcommand,
            parsed.profile,
            parsed.cargo_args,
            doctest_args,
        );

        Ok((request, notes))
    }

    fn choose(&self, request: &Request) -> Result<Chosen> {
        let evaluate = |base: Option<&Base>| self.evaluate(request, base);
        let Some(kind) = BaseKind::of(self.subcommand) else {
            return base_choice::without(evaluate);
        };
        let files = BaseFiles::new(
            &self.link_dir,
            self.record_dir.as_deref(),
            kind,
            &request.profile,
        );

        match &self.own.base {
            BaseFlag::Revision(base) => base_choice::explicit(&self.tree, files, base, evaluate),
            BaseFlag::Automatic => base_choice::automatic(
                Search {
                    tree: &self.tree,
                    flake_dir: &self.flake_dir,
                    cargo_lock: self.workspace.root.join("Cargo.lock"),
                    plans: &self.plans,
                    record_root: &self.record_root,
                    kind,
                    profile: &request.profile,
                    files,
                },
                evaluate,
            ),
            BaseFlag::None => base_choice::without(evaluate),
        }
    }

    fn evaluate(&self, request: &Request, base: Option<&Base>) -> Result<Plan> {
        let mut request = request.clone();

        request.base = base.cloned();

        let evaluation = Evaluation::new(&self.system, &request);
        let key = recorded_plan::key_of(&self.flake_dir, &evaluation);

        let kind_and_profile =
            BaseKind::of(self.subcommand).map(|kind| (kind, request.profile.as_str()));

        self.plans.evaluate(
            &Live::new(&self.tree, &self.flake_dir),
            &key,
            kind_and_profile,
            self.own.evaluate,
            || evaluation.run(),
        )
    }

    fn changed_filterset(&self) -> Result<Option<String>> {
        let revision = changed_revision(&self.own.base);
        let files = self.tree.changed_since(revision)?;
        if files.is_empty() {
            bail!("no files changed since {revision}");
        }

        let members = self.workspace.nested_members();
        let filterset = match Changed::from_files(&members, self.tree.root(), &files) {
            Changed::Filterset(filterset) => Some(filterset),
            Changed::Workspace => None,
        };

        Ok(filterset)
    }

    fn execute(&self, request: &Request, chosen: Chosen) -> Result<Option<Command>> {
        let chosen = chosen.build_artifacts(
            &self.link_dir,
            self.subcommand,
            &self.parsed.profile,
            |base| self.evaluate(request, base),
        )?;
        let plan = &chosen.plan;
        let target = &self.workspace.target_directory;
        let program = match AfterRun::of(self.subcommand) {
            AfterRun::CachedPass => after_run::run_cached(self.own.rerun, plan).map(|()| None),
            AfterRun::Binaries => after_run::install_binaries(target, plan).map(|()| None),
            AfterRun::Program => {
                let binary = self
                    .binary
                    .as_ref()
                    .expect("Call::open chooses the binary of every run call");

                after_run::program(target, binary, &self.parsed.program_args, plan).map(Some)
            }
            AfterRun::Directory { from, to, print } => {
                after_run::install_directory(target, plan, from, to, print).map(|()| None)
            }
        }?;

        chosen.keep_tree_base();

        Ok(program)
    }
}

#[cfg(test)]
mod tests {
    use super::changed_revision;
    use crate::cli::BaseFlag;
    use crate::request::Base;
    use crate::working_tree::Commit;

    #[test]
    fn changed_sees_only_an_explicit_revision() {
        let revision = Commit::repeating('a');
        let base = BaseFlag::Revision(Base {
            flake: "path:/x?rev=aaa".into(),
            proposed: None,
            revision: revision.clone(),
        });

        assert_eq!(changed_revision(&base), revision.as_str());
        assert_eq!(changed_revision(&BaseFlag::Automatic), "HEAD");
        assert_eq!(changed_revision(&BaseFlag::None), "HEAD");
    }
}
