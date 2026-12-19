//! The sequence of one call: plan, build and what follows the runs.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};

use crate::after_run::AfterRun;
use crate::cargo_args::Parsed;
use crate::cli::OwnFlags;
use crate::filter::Changed;
use crate::install;
use crate::nix::{self, Derivation, Mode, OutLink, Plan};
use crate::request::{Base, Request, Subcommand};
use crate::working_tree::{self, WorkingTree};
use crate::workspace::Workspace;

struct Call {
    subcommand: Subcommand,
    own: OwnFlags,
    parsed: Parsed,
    tree: WorkingTree,
    workspace: Workspace,
    system: String,
    base: Option<Base>,
}

/// Runs `subcommand` with its own flags and the arguments for cargo.
///
/// # Errors
///
/// Fails when the arguments are rejected, an untracked source file is not
/// added, or a command it relies on fails.
pub(crate) fn run(subcommand: Subcommand, own: OwnFlags, args: &[String]) -> Result<()> {
    let tree = WorkingTree::open()?;
    let workspace = Workspace::load(Path::new("."))?;
    let mut parsed = Parsed::parse(subcommand, args)?;

    if own.changed {
        parsed.reject_filterset()?;
    }

    if let Some(member) = workspace.member_at(&env::current_dir()?) {
        parsed.default_package(&member.name);
    }

    let base = resolve_base(&tree, own.base.as_deref())?;
    let call = Call {
        subcommand,
        own,
        parsed,
        tree,
        workspace,
        system: nix::system()?,
        base,
    };
    let plan = call.plan_with_untracked()?;

    for note in &plan.notes {
        eprintln!("note: {}", printable(note));
    }

    call.execute(&plan)
}

fn resolve_base(tree: &WorkingTree, revision: Option<&str>) -> Result<Option<Base>> {
    let Some(revision) = revision else {
        return Ok(None);
    };
    let revision = tree.resolve(revision)?;
    let flake = nix::flake_reference(&nix::resolved_url()?, &revision);

    Ok(Some(Base { flake, revision }))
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
    fn plan_with_untracked(&self) -> Result<Plan> {
        let plan = self.plan()?;
        let untracked = working_tree::seen_by_build(&self.tree.untracked()?, &plan.source_entries);
        if untracked.is_empty() {
            return Ok(plan);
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

    fn plan(&self) -> Result<Plan> {
        let mut parsed = self.parsed.clone();
        let mut notes = Vec::new();

        if self.own.changed {
            self.add_changed_filterset(&mut parsed)?;
        }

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
                | Subcommand::Doc
                | Subcommand::LlvmCov
                | Subcommand::Tarpaulin,
                _,
            ) => None,
        };
        let mut request = Request {
            subcommand: self.subcommand,
            profile: parsed.profile,
            cargo_args: parsed.cargo_args,
            doctest_args,
            base: self.base.clone(),
        };

        let mut plan = match Plan::evaluate(&self.system, &request) {
            Err(error) if request.base.is_some() => {
                let reason = error.to_string();
                let last = reason.lines().rfind(|line| !line.trim().is_empty());
                notes.push(format!(
                    "the workspace base is unavailable ({}); using the dependency base",
                    last.unwrap_or_default().trim()
                ));
                request.base = None;

                Plan::evaluate(&self.system, &request)?
            }
            result => result?,
        };
        notes.append(&mut plan.notes);
        plan.notes = notes;

        Ok(plan)
    }

    fn add_changed_filterset(&self, parsed: &mut Parsed) -> Result<()> {
        let revision = self
            .base
            .as_ref()
            .map_or("HEAD", |base| base.revision.as_str());
        let files = self.tree.changed_since(revision)?;
        if files.is_empty() {
            bail!("no files changed since {revision}");
        }

        let members = self.workspace.nested_members();
        if let Changed::Filterset(filterset) =
            Changed::from_files(&members, self.tree.root(), &files)
        {
            parsed.add_filterset(&filterset);
        }

        Ok(())
    }

    fn execute(&self, plan: &Plan) -> Result<()> {
        if let Some(artifacts) = &plan.artifacts {
            let link = self.artifacts_link()?;

            nix::build(
                std::slice::from_ref(artifacts),
                Mode::Build,
                &OutLink::Root(link),
            )?;
        }

        match AfterRun::of(self.subcommand) {
            AfterRun::CachedPass => self.run_cached(plan),
            AfterRun::Binaries => self.install_binaries(plan),
            AfterRun::Directory { from, to, print } => {
                self.install_directory(plan, from, to, print)
            }
        }
    }

    fn artifacts_link(&self) -> Result<PathBuf> {
        let name = format!(
            "{}-{}-artifacts",
            self.subcommand.name(),
            self.parsed.profile
        );

        Ok(self.tree.git_dir()?.join("crane-cargo").join(name))
    }

    fn run_cached(&self, plan: &Plan) -> Result<()> {
        let rerun = self.own.rerun;

        if !rerun && plan.runs.iter().all(Derivation::outputs_valid) {
            println!("cached pass");

            return Ok(());
        }

        // Testing again under the lock lets a call that waited for another call
        // of the same run report its output instead of building it without a log.
        let _locks = nix::lock(&plan.runs)?;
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

    fn install_binaries(&self, plan: &Plan) -> Result<()> {
        let target = &self.workspace.target_directory;
        let destination = target.join(&plan.profile_dir);

        for output in nix::build(&plan.runs, Mode::Build, &OutLink::None)? {
            for installed in install::binaries(&output, &destination, target)? {
                println!("installed {}", printable(&installed.display().to_string()));
            }
        }

        Ok(())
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
        let installed = install::directory(
            &from.map_or_else(|| output.clone(), |from| output.join(from)),
            &target.join(to),
            target,
        )?;

        println!("installed {}", printable(&installed.display().to_string()));

        if let Some(file) = print {
            let summary = installed.join(file);
            let text = fs::read_to_string(&summary)
                .with_context(|| format!("cannot read {}", summary.display()))?;

            for line in text.lines() {
                println!("{}", printable(line));
            }
        }

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::printable;

    #[test]
    fn control_characters_are_escaped() {
        assert_eq!(printable("a\u{1b}[31m\nb\tc"), "a\\u{1b}[31m\\nb\\tc");
        assert_eq!(printable("plain é"), "plain é");
    }
}
