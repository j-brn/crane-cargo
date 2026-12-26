//! The sequence of one call: plan, build and what follows the runs.

use std::env;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Result, bail};

use crate::after_run::{self, AfterRun};
use crate::base_candidates::{self, Search};
use crate::base_choice::{self, Chosen};
use crate::cache_dir::{self, RecordRoot};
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
    project: Project,
    workspace: Workspace,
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

    let Some((project, workspace)) = project(own.evaluate)? else {
        return real_cargo::hand_over(Reason::NotAProject);
    };
    let call = Call::open(subcommand, own, parsed?, project, workspace?)?;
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
    source: Source,
}

// The plan that answers a call, with where its records and links are.
struct Source {
    // The name of its entry under `workspaces`, or none for the top-level plan.
    workspace: Option<String>,
    attribute: String,
    link_dir: PathBuf,
    record_root: RecordRoot,
    record_dir: Result<PathBuf>,
    plans: RecordedPlans,
}

impl Source {
    fn new(
        workspace: Option<String>,
        part: &Path,
        git_dir: &Path,
        system: &str,
        plans: impl FnOnce(Option<&Path>) -> RecordedPlans,
    ) -> Self {
        let record_root = RecordRoot::of_user(part);
        let record_dir = record_root.dir(git_dir);

        Self {
            attribute: nix::plan_attribute(system, workspace.as_deref()),
            workspace,
            link_dir: git_dir.join(cache_dir::DIR_NAME).join(part),
            record_root,
            plans: plans(record_dir.as_deref().ok()),
            record_dir,
        }
    }
}

// The name under `workspaces` of the Cargo workspace at `root`. Nix cannot
// quote a `"` in an attribute path and would read the name as another entry's.
fn name_in_flake(flake_dir: &Path, root: &Path) -> Option<String> {
    match root.strip_prefix(flake_dir).ok()?.to_str()? {
        "" => Some(".".to_owned()),
        relative => (!relative.contains('"')).then(|| relative.to_owned()),
    }
}

// A plan recorded for the content now was evaluated from the same flake, so
// the flake still offers it and is not asked again. A call outside every Cargo
// workspace fails only when the flake offers crane-cargo, so the error of
// loading the workspace is returned with the project. The content is taken
// before the flake is asked, so that an edit in between is not recorded as what
// the flake was asked for.
fn project(force: bool) -> Result<Option<(Project, Result<Workspace>)>> {
    let Some(tree) = WorkingTree::open()? else {
        return Ok(None);
    };
    let Some(flake_dir) = tree.flake_dir(&env::current_dir()?) else {
        return Ok(None);
    };

    terminal::status("Evaluating", "the flake");

    let workspace = Workspace::load(Path::new("."));
    let config = nix::config()?;
    let system = nix::system_in(&config)?;
    let git_dir = tree.git_dir()?;
    let content = workspace.as_ref().ok().and_then(|_| tree.content());
    let source = |name, part: &Path| {
        Source::new(name, part, &git_dir, &system, |dir| {
            RecordedPlans::new(dir, &config, content.clone())
        })
    };
    let named = workspace.as_ref().ok().and_then(|workspace| {
        let name = name_in_flake(flake_dir.path(), &workspace.root)?;
        // Not relative to the flake, since two flakes may use the same name.
        let directory = workspace.root.strip_prefix(tree.root()).ok()?;

        Some(source(Some(name), &Path::new("workspaces").join(directory)))
    });
    let top_level = source(None, Path::new(""));
    let recorded = |source: &Source| {
        !force
            && source
                .plans
                .holds_plan_for_content(flake_dir.relative(), &source.attribute)
    };
    let source = if named.as_ref().is_some_and(recorded) {
        named
    } else if recorded(&top_level) {
        Some(top_level)
    } else {
        match nix::offer(flake_dir.path(), &system)? {
            Offer::Offered {
                workspaces: Some(names),
            } if workspace.is_ok() => named.filter(|named| {
                named
                    .workspace
                    .as_ref()
                    .is_some_and(|name| names.contains(name))
            }),
            Offer::Offered { .. } => Some(top_level),
            Offer::NotOffered => None,
            Offer::Unevaluated(reason) => {
                terminal::warning(&format!("running the real cargo: {reason}"));

                None
            }
        }
    };
    let Some(source) = source else {
        return Ok(None);
    };

    if let Err(error) = &source.record_dir {
        terminal::warning(&format!("running without records: {error:#}"));
    }

    Ok(Some((
        Project {
            tree,
            flake_dir,
            source,
        },
        workspace,
    )))
}

fn resolve_base(project: &Project, revision: &str) -> Result<Base> {
    let revision = project.tree.resolve(revision)?;

    Ok(base_candidates::base_at(
        &nix::flake_url(project.tree.root(), project.flake_dir.relative()),
        project.source.workspace.as_deref(),
        &revision,
        None,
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
        workspace: Workspace,
    ) -> Result<Self> {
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
            BaseFlag::Revision(revision) => BaseFlag::Revision(resolve_base(&project, &revision)?),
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
            project,
            workspace,
            binary,
        })
    }

    fn plan_with_untracked(&self) -> Result<(Request, Chosen)> {
        let planned = self.plan()?;
        let untracked = working_tree::seen_by_build(
            &self
                .project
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

        self.project.tree.add_intent(&untracked)?;
        self.project.source.plans.forget_content();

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
            &self.project.source.link_dir,
            self.project.source.record_dir.as_deref().ok(),
            kind,
            &request.profile,
        );

        match &self.own.base {
            BaseFlag::Revision(base) => {
                base_choice::explicit(&self.project.tree, files, base, evaluate)
            }
            BaseFlag::Automatic => base_choice::automatic(
                Search {
                    tree: &self.project.tree,
                    flake_dir: &self.project.flake_dir,
                    workspace: self.project.source.workspace.as_deref(),
                    cargo_lock: self.workspace.root.join("Cargo.lock"),
                    plans: &self.project.source.plans,
                    record_root: &self.project.source.record_root,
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

        let evaluation = Evaluation::new(&self.project.source.attribute, &request);
        let key = recorded_plan::key_of(&self.project.flake_dir, &evaluation);

        let kind_and_profile =
            BaseKind::of(self.subcommand).map(|kind| (kind, request.profile.as_str()));

        self.project.source.plans.evaluate(
            &Live::new(&self.project.tree, &self.project.flake_dir),
            &key,
            kind_and_profile,
            self.own.evaluate,
            || evaluation.run(),
        )
    }

    fn changed_filterset(&self) -> Result<Option<String>> {
        let revision = changed_revision(&self.own.base);
        let files = self.project.tree.changed_since(revision)?;
        if files.is_empty() {
            bail!("no files changed since {revision}");
        }

        let members = self.workspace.nested_members();
        let filterset = match Changed::from_files(&members, self.project.tree.root(), &files) {
            Changed::Filterset(filterset) => Some(filterset),
            Changed::Workspace => None,
        };

        Ok(filterset)
    }

    fn execute(&self, request: &Request, chosen: Chosen) -> Result<Option<Command>> {
        let chosen = chosen.build_artifacts(
            &self.project.source.link_dir,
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
    use std::path::Path;

    use super::{changed_revision, name_in_flake};
    use crate::cli::BaseFlag;
    use crate::request::Base;
    use crate::working_tree::Commit;

    #[test]
    fn a_workspace_is_named_by_its_directory_below_the_flake() {
        let name = |root: &str| name_in_flake(Path::new("/r/sub"), Path::new(root));

        assert_eq!(name("/r/sub").as_deref(), Some("."));
        assert_eq!(name("/r/sub/services/api").as_deref(), Some("services/api"));
        assert_eq!(name("/r"), None);
        assert_eq!(name("/r/subject"), None);
        assert_eq!(name("/r/sub/a\".b.\"c"), None);
    }

    #[test]
    fn changed_sees_only_an_explicit_revision() {
        let revision = Commit::repeating('a');
        let base = BaseFlag::Revision(Base {
            flake: "path:/x?rev=aaa".into(),
            workspace: None,
            proposed: None,
            revision: revision.clone(),
        });

        assert_eq!(changed_revision(&base), revision.as_str());
        assert_eq!(changed_revision(&BaseFlag::Automatic), "HEAD");
        assert_eq!(changed_revision(&BaseFlag::None), "HEAD");
    }
}
