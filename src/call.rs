//! The sequence of one call: plan, build and what follows the runs.

use std::env;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Result, bail};

use crate::after_run::AfterRun;
use crate::base_choice::{self, Chosen};
use crate::cargo_args::{Parsed, Rejected};
use crate::cli::{BaseFlag, OwnFlags};
use crate::filter::Changed;
use crate::install::{self, Installed};
use crate::nix::{self, Derivation, Evaluation, Mode, Offer, OutLink, Plan};
use crate::process;
use crate::real_cargo::{self, Reason};
use crate::recorded_base::{BaseFiles, BaseKind};
use crate::recorded_plan::{Key, Live, RecordedPlans};
use crate::request::{Base, Request, Subcommand};
use crate::run_lock;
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
    crane_cargo_dir: PathBuf,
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

    let Some(project) = project()? else {
        return real_cargo::hand_over(Reason::NotAProject);
    };
    let call = Call::open(subcommand, own, parsed?, project)?;
    let (request, chosen) = call.plan_with_untracked()?;

    for note in &chosen.plan.notes {
        eprintln!("note: {}", printable(note));
    }

    match call.execute(&request, chosen)? {
        Some(mut program) => process::replace(&mut program),
        None => Ok(()),
    }
}

struct Project {
    tree: WorkingTree,
    flake_dir: FlakeDir,
    system: String,
    crane_cargo_dir: PathBuf,
    plans: RecordedPlans,
}

fn project() -> Result<Option<Project>> {
    let Some(tree) = WorkingTree::open()? else {
        return Ok(None);
    };
    let Some(flake_dir) = tree.flake_dir(&env::current_dir()?) else {
        return Ok(None);
    };
    let config = nix::config()?;
    let system = nix::system_in(&config)?;

    match nix::offer(flake_dir.path(), &system)? {
        Offer::Offered => {
            let crane_cargo_dir = tree.crane_cargo_dir()?;

            Ok(Some(Project {
                plans: RecordedPlans::new(&crane_cargo_dir, &config),
                crane_cargo_dir,
                tree,
                flake_dir,
                system,
            }))
        }
        Offer::NotOffered => Ok(None),
        Offer::Unevaluated(reason) => {
            eprintln!("warning: running the real cargo: {}", printable(&reason));

            Ok(None)
        }
    }
}

fn resolve_base(tree: &WorkingTree, revision: &str) -> Result<Base> {
    let revision = tree.resolve(revision)?;

    Ok(base_choice::base_at(&nix::resolved_url()?, &revision))
}

fn changed_revision(base: &BaseFlag<Base>) -> &str {
    match base {
        BaseFlag::Revision(base) => base.revision.as_str(),
        BaseFlag::Automatic | BaseFlag::None => "HEAD",
    }
}

fn printable(text: &str) -> String {
    text.chars()
        .map(|c| {
            if c.is_control() {
                c.escape_default().to_string()
            } else {
                c.to_string()
            }
        })
        .collect()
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
                BaseFlag::Revision(resolve_base(&project.tree, &revision)?)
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
            crane_cargo_dir: project.crane_cargo_dir,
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
        let files = BaseFiles::new(&self.crane_cargo_dir, kind, &request.profile);

        match &self.own.base {
            BaseFlag::Revision(base) => base_choice::explicit(&self.tree, files, base, evaluate),
            BaseFlag::Automatic => {
                base_choice::automatic(&self.tree, self.flake_dir.files(), files, evaluate)
            }
            BaseFlag::None => base_choice::without(evaluate),
        }
    }

    fn evaluate(&self, request: &Request, base: Option<&Base>) -> Result<Plan> {
        let mut request = request.clone();

        request.base = base.cloned();

        let evaluation = Evaluation::new(&self.system, &request);
        let key = Key::new(&self.flake_dir, &evaluation);

        self.plans.evaluate(
            &Live::new(&self.tree, &self.flake_dir),
            &key,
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
            &self.crane_cargo_dir,
            self.subcommand,
            &self.parsed.profile,
            |base| self.evaluate(request, base),
        )?;
        let plan = &chosen.plan;
        let program = match AfterRun::of(self.subcommand) {
            AfterRun::CachedPass => self.run_cached(plan).map(|()| None),
            AfterRun::Binaries => self.print_installed_binaries(plan).map(|()| None),
            AfterRun::Program => self.program(plan).map(Some),
            AfterRun::Directory { from, to, print } => {
                self.install_directory(plan, from, to, print).map(|()| None)
            }
        }?;

        chosen.keep_tree_base();

        Ok(program)
    }

    fn run_cached(&self, plan: &Plan) -> Result<()> {
        let rerun = self.own.rerun;

        if !rerun && plan.runs.iter().all(Derivation::outputs_valid) {
            println!("cached pass");

            return Ok(());
        }

        // Testing again under the lock lets a call that waited for another call
        // of the same run report its output instead of building it without a log.
        let _locks = run_lock::lock(&plan.runs)?;
        let (valid, missing): (Vec<Derivation>, Vec<Derivation>) = plan
            .runs
            .iter()
            .cloned()
            .partition(Derivation::outputs_valid);

        if missing.is_empty() && !rerun {
            println!("cached pass");

            return Ok(());
        }

        if rerun && !valid.is_empty() {
            nix::build(&valid, Mode::Rebuild, &OutLink::None)?;
        }
        if !missing.is_empty() {
            nix::build(&missing, Mode::Build, &OutLink::None)?;
        }

        Ok(())
    }

    fn install_binaries(&self, plan: &Plan) -> Result<Vec<Installed>> {
        let target = &self.workspace.target_directory;
        let mut installed = Vec::new();

        for output in nix::build(&plan.runs, Mode::Build, &OutLink::None)? {
            installed.extend(install::binaries(&output, &plan.profile_dir, target)?);
        }

        Ok(installed)
    }

    fn print_installed_binaries(&self, plan: &Plan) -> Result<()> {
        for installed in self.install_binaries(plan)? {
            println!(
                "installed {}",
                printable(&installed.path.display().to_string())
            );
        }

        Ok(())
    }

    fn program(&self, plan: &Plan) -> Result<Command> {
        let binary = self
            .binary
            .as_ref()
            .expect("Call::open chooses the binary of every run call");
        let installed = self.install_binaries(plan)?;
        let mut program = Command::new(install::binary(&installed, &binary.name)?);

        program
            .args(&self.parsed.program_args)
            .envs(binary.environment(&real_cargo::path()?));

        Ok(program)
    }

    fn install_directory(
        &self,
        plan: &Plan,
        from: Option<&str>,
        to: &str,
        print: Option<&str>,
    ) -> Result<()> {
        let target = &self.workspace.target_directory;
        let outputs = nix::build(&plan.runs, Mode::Build, &OutLink::None)?;
        let [output] = outputs.as_slice() else {
            bail!("the plan has {} runs, expected one", outputs.len());
        };
        let installed = install::directory(output, from, to, target)?;

        println!("installed {}", printable(&installed.display().to_string()));

        if let Some(file) = print {
            for line in install::read(&installed, file)?.lines() {
                println!("{}", printable(line));
            }
        }

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::{changed_revision, printable};
    use crate::cli::BaseFlag;
    use crate::request::Base;
    use crate::working_tree::Commit;

    #[test]
    fn control_characters_are_escaped() {
        assert_eq!(printable("a\u{1b}[31m\nb\tc"), "a\\u{1b}[31m\\nb\\tc");
        assert_eq!(printable("plain é"), "plain é");
    }

    #[test]
    fn changed_sees_only_an_explicit_revision() {
        let revision = Commit::repeating('a');
        let base = BaseFlag::Revision(Base {
            flake: "path:/x?rev=aaa".into(),
            revision: revision.clone(),
        });

        assert_eq!(changed_revision(&base), revision.as_str());
        assert_eq!(changed_revision(&BaseFlag::Automatic), "HEAD");
        assert_eq!(changed_revision(&BaseFlag::None), "HEAD");
    }
}
