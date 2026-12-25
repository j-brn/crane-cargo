//! The packages a call selects, as the flags that name them.

use std::ops::Range;

use crane_cargo_members::Member;

use crate::filter::SelectionPart;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Selection {
    pub(super) args: Vec<String>,
    pub(super) packages: Vec<String>,
    excludes: Vec<String>,
    pub(super) workspace: bool,
    features: bool,
    pub(super) cargo_arg_positions: Vec<usize>,
}

impl Selection {
    pub(super) fn add_package(
        &mut self,
        cargo_args: &mut Vec<String>,
        flag: Vec<String>,
        name: String,
    ) {
        self.packages.push(name);
        self.add_removable(cargo_args, flag);
    }

    pub(super) fn add_exclude(
        &mut self,
        cargo_args: &mut Vec<String>,
        flag: Vec<String>,
        name: String,
    ) {
        self.excludes.push(name);
        self.add_removable(cargo_args, flag);
    }

    pub(super) fn add_workspace(&mut self, cargo_args: &mut Vec<String>, flag: Vec<String>) {
        self.workspace = true;
        self.add_removable(cargo_args, flag);
    }

    pub(super) fn add_feature_flag(&mut self, cargo_args: &mut Vec<String>, flag: Vec<String>) {
        self.features = true;
        self.args.extend(flag.iter().cloned());
        cargo_args.extend(flag);
    }

    fn add_removable(&mut self, cargo_args: &mut Vec<String>, flag: Vec<String>) {
        self.args.extend(flag.iter().cloned());
        self.cargo_arg_positions
            .extend(insert_before_separator(cargo_args, flag));
    }

    // Feature flags resolve features per selected package, and a value that is
    // not a member name, such as `name@version`, has no filterset.
    pub(super) fn keeps_flags(&self, members: &[Member]) -> bool {
        let is_member = |name: &String| members.iter().any(|member| member.name == *name);

        self.features
            || !self.packages.iter().all(is_member)
            || !self.excludes.iter().all(is_member)
            || (!self.excludes.is_empty() && !self.workspace)
    }

    // Cargo ignores `-p` beside `--workspace` and takes `--exclude` only with it.
    pub(super) fn filterset_part(&self) -> Option<SelectionPart<'_>> {
        match (
            self.workspace,
            self.packages.is_empty(),
            self.excludes.is_empty(),
        ) {
            (true, _, false) => Some(SelectionPart::AllBut(&self.excludes)),
            (false, false, _) => Some(SelectionPart::Packages(&self.packages)),
            (true, _, true) | (false, true, _) => None,
        }
    }
}

pub(super) fn insert_before_separator(args: &mut Vec<String>, tokens: Vec<String>) -> Range<usize> {
    let at = args
        .iter()
        .position(|arg| arg == "--")
        .unwrap_or(args.len());
    let positions = at..at + tokens.len();

    args.splice(at..at, tokens);

    positions
}
