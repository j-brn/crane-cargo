//! The cargo workspace of a directory: its members, binaries and target
//! directory, and which binary `cargo run` starts.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, anyhow, bail};
use cargo_metadata::semver::Version;
use cargo_metadata::{MetadataCommand, PackageId};
use serde::{Deserialize, Serialize};

use crate::real_cargo;

/// A workspace member.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Member {
    pub(crate) id: PackageId,
    pub(crate) name: String,
    pub(crate) dir: PathBuf,
    pub(crate) has_library: bool,
}

impl Member {
    /// The member with package id `id` called `name` whose manifest sits in `dir`.
    pub(crate) fn new(id: PackageId, name: &str, dir: PathBuf, has_library: bool) -> Self {
        Self {
            id,
            name: name.to_owned(),
            dir,
            has_library,
        }
    }

    #[cfg(test)]
    pub(crate) fn fixture(name: &str, dir: impl Into<PathBuf>, has_library: bool) -> Self {
        Self::new(package_id(name), name, dir.into(), has_library)
    }
}

/// A package id whose text is `repr`.
#[cfg(test)]
pub(crate) fn package_id(repr: &str) -> PackageId {
    PackageId {
        repr: repr.to_owned(),
    }
}

/// A binary target of a workspace member.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Binary {
    pub(crate) name: String,
    pub(crate) package: String,
    pub(crate) version: Version,
    pub(crate) manifest_dir: PathBuf,
    /// Whether its package names it as `default-run`.
    pub(crate) default_run: bool,
}

impl Binary {
    #[cfg(test)]
    pub(crate) fn fixture(name: &str, package: &str, default_run: bool) -> Self {
        Self {
            name: name.to_owned(),
            package: package.to_owned(),
            version: Version::new(0, 1, 0),
            manifest_dir: PathBuf::from("/r").join(package),
            default_run,
        }
    }

    /// Some of the variables cargo sets for a program it runs: `CARGO`, which is
    /// `cargo`, `CARGO_MANIFEST_DIR`, `CARGO_PKG_NAME`, `CARGO_PKG_VERSION` and
    /// `CARGO_BIN_NAME`.
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "unused until the command has a run subcommand")
    )]
    pub(crate) fn environment(&self, cargo: &Path) -> [(&'static str, OsString); 5] {
        [
            ("CARGO", cargo.into()),
            ("CARGO_MANIFEST_DIR", self.manifest_dir.clone().into()),
            ("CARGO_PKG_NAME", self.package.clone().into()),
            ("CARGO_PKG_VERSION", self.version.to_string().into()),
            ("CARGO_BIN_NAME", self.name.clone().into()),
        ]
    }
}

/// What `cargo metadata` says about the workspace.
#[derive(Debug)]
pub(crate) struct Workspace {
    pub(crate) root: PathBuf,
    pub(crate) target_directory: PathBuf,
    pub(crate) members: Vec<Member>,
    pub(crate) binaries: Vec<Binary>,
    /// The names of the packages a call that selects none covers.
    pub(crate) default_members: Vec<String>,
}

impl Workspace {
    /// Reads the workspace that contains `dir` with the real cargo's
    /// `cargo metadata --offline --no-deps`.
    ///
    /// # Errors
    ///
    /// Fails when the real cargo is unknown or `cargo metadata` fails.
    pub(crate) fn load(dir: &Path) -> Result<Self> {
        let metadata = MetadataCommand::new()
            .cargo_path(real_cargo::path()?)
            .no_deps()
            .other_options(["--offline".to_owned()])
            .current_dir(dir)
            .exec()
            .with_context(|| format!("cannot read the cargo workspace in {}", dir.display()))?;
        let packages = metadata.workspace_packages();
        let (members, binaries): (Vec<Member>, Vec<Vec<Binary>>) = packages
            .iter()
            .map(|package| {
                let dir = package
                    .manifest_path
                    .parent()
                    .with_context(|| format!("{} has no manifest directory", package.name))?
                    .as_std_path();
                let has_library = package.targets.iter().any(|target| {
                    target.doctest
                        && (target.is_lib() || target.is_proc_macro() || target.is_rlib())
                });
                let binaries: Vec<Binary> = package
                    .targets
                    .iter()
                    .filter(|target| target.is_bin())
                    .map(|target| Binary {
                        name: target.name.clone(),
                        package: package.name.to_string(),
                        version: package.version.clone(),
                        manifest_dir: dir.to_path_buf(),
                        default_run: package.default_run.as_deref() == Some(target.name.as_str()),
                    })
                    .collect();
                let member = Member::new(
                    package.id.clone(),
                    &package.name,
                    dir.to_path_buf(),
                    has_library,
                );

                Ok((member, binaries))
            })
            .collect::<Result<Vec<_>>>()?
            .into_iter()
            .unzip();
        // Cargo before 1.71 does not report the default members.
        let default_packages = if metadata.workspace_default_members.is_available() {
            metadata.workspace_default_packages()
        } else {
            packages
        };
        let default_members: Vec<String> = default_packages
            .iter()
            .map(|package| package.name.to_string())
            .collect();

        Ok(Self {
            root: metadata.workspace_root.into_std_path_buf(),
            target_directory: metadata.target_directory.into_std_path_buf(),
            members,
            binaries: binaries.into_iter().flatten().collect(),
            default_members,
        })
    }

    /// The member whose directory holds `dir`, as cargo would select it from
    /// there. A package at the workspace root is selected only when the
    /// workspace has other members; alone, it is what an unselected run covers.
    pub(crate) fn member_at(&self, dir: &Path) -> Option<&Member> {
        longest_prefix(self.members.iter(), dir)
            .filter(|member| member.dir != self.root || self.members.len() > 1)
    }

    /// The binary `cargo run` starts for a call that selects the package
    /// `package` and the binaries `bins`. The candidates are `package`, else
    /// the default members. Among their binaries the choice is the one named in
    /// `bins`, else the `default-run` when exactly one candidate sets one, else
    /// the only one.
    ///
    /// # Errors
    ///
    /// Fails, worded as cargo does, when `package` is not a member or the
    /// choice leaves no binary or several.
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "unused until the command has a run subcommand")
    )]
    pub(crate) fn binary_to_run(&self, package: Option<&str>, bins: &[String]) -> Result<&Binary> {
        let candidates: Vec<&str> = match package {
            Some(name) if !self.members.iter().any(|member| member.name == name) => bail!(
                "package(s) `{name}` not found in workspace `{}`",
                self.root.display()
            ),
            Some(name) => vec![name],
            None => self.default_members.iter().map(String::as_str).collect(),
        };
        let binaries: Vec<&Binary> = self
            .binaries
            .iter()
            .filter(|binary| candidates.contains(&binary.package.as_str()))
            .collect();
        let marked: Vec<&Binary> = binaries
            .iter()
            .copied()
            .filter(|binary| binary.default_run)
            .collect();
        let chosen: Vec<&Binary> = match (bins, marked.as_slice()) {
            ([], [default_run]) => vec![*default_run],
            ([], _) => binaries.clone(),
            (names, _) => binaries
                .iter()
                .copied()
                .filter(|binary| names.contains(&binary.name))
                .collect(),
        };
        let mut names: Vec<&str> = binaries.iter().map(|binary| binary.name.as_str()).collect();

        names.sort_unstable();

        match (bins, chosen.as_slice()) {
            (_, [binary]) => Ok(*binary),
            ([], []) => Err(anyhow!("a bin target must be available for `cargo run`")),
            ([], _) => Err(anyhow!(
                "`cargo run` could not determine which binary to run. Use the `--bin` option \
                 to specify a binary, or the `default-run` manifest key.\navailable binaries: {}",
                names.join(", ")
            )),
            ([name, ..], []) => {
                let place = match package {
                    Some(package) => format!("`{package}` package"),
                    None => "default-run packages".to_owned(),
                };
                let list: String = names
                    .iter()
                    .map(|listed| format!("\n    {listed}"))
                    .collect();

                Err(anyhow!(
                    "no bin target named `{name}` in {place}\nhelp: available bin targets:{list}"
                ))
            }
            (_, _) => Err(anyhow!(
                "`cargo run` can run at most one executable, but multiple were specified"
            )),
        }
    }

    /// The members that live below the workspace root directory.
    pub(crate) fn nested_members(&self) -> Vec<&Member> {
        self.members
            .iter()
            .filter(|member| member.dir != self.root)
            .collect()
    }
}

/// The member with the longest directory that is a prefix of `path`.
pub(crate) fn longest_prefix<'a>(
    members: impl Iterator<Item = &'a Member>,
    path: &Path,
) -> Option<&'a Member> {
    members
        .filter(|member| path.starts_with(&member.dir))
        .max_by_key(|member| member.dir.components().count())
}

#[cfg(test)]
mod tests {
    use std::ffi::OsString;
    use std::path::Path;

    use cargo_metadata::semver::Version;

    use super::{Binary, Member, Workspace, longest_prefix};

    fn workspace(members: Vec<Member>) -> Workspace {
        Workspace {
            root: "/r".into(),
            target_directory: "/r/target".into(),
            members,
            binaries: Vec::new(),
            default_members: Vec::new(),
        }
    }

    fn with_binaries(
        packages: &[(&str, &[&str])],
        default_runs: &[(&str, &str)],
        default_members: &[&str],
    ) -> Workspace {
        Workspace {
            members: packages
                .iter()
                .map(|(name, _)| Member::fixture(name, format!("/r/{name}"), false))
                .collect(),
            binaries: packages
                .iter()
                .flat_map(|(package, names)| {
                    names.iter().map(|name| {
                        Binary::fixture(name, package, default_runs.contains(&(package, name)))
                    })
                })
                .collect(),
            default_members: default_members
                .iter()
                .map(|name| (*name).to_owned())
                .collect(),
            ..workspace(Vec::new())
        }
    }

    fn chosen(workspace: &Workspace, package: Option<&str>, bins: &[&str]) -> String {
        let bins: Vec<String> = bins.iter().map(|name| (*name).to_owned()).collect();

        workspace.binary_to_run(package, &bins).map_or_else(
            |error| error.to_string(),
            |binary| format!("{}/{}", binary.package, binary.name),
        )
    }

    const TWO_PACKAGES: &[(&str, &[&str])] = &[("a", &["a", "a2"]), ("b", &["b"])];

    #[test]
    fn a_lone_root_package_runs_its_binary() {
        let lone = with_binaries(&[("top", &["top"])], &[], &["top"]);

        assert_eq!(chosen(&lone, None, &[]), "top/top");
    }

    #[test]
    fn a_virtual_root_runs_from_its_default_members() {
        let virtual_root = with_binaries(TWO_PACKAGES, &[], &["b"]);

        assert_eq!(chosen(&virtual_root, None, &[]), "b/b");
    }

    #[test]
    fn the_package_comes_before_the_default_members() {
        let virtual_root = with_binaries(TWO_PACKAGES, &[], &["a"]);
        let root_package = with_binaries(&[("top", &["top"]), ("m", &["m"])], &[], &["m"]);

        assert_eq!(chosen(&virtual_root, Some("b"), &[]), "b/b");
        assert_eq!(chosen(&root_package, None, &[]), "m/m");
        assert_eq!(chosen(&root_package, Some("top"), &[]), "top/top");
    }

    #[test]
    fn a_package_outside_the_workspace_is_not_found() {
        let virtual_root = with_binaries(TWO_PACKAGES, &[], &["a", "b"]);

        assert_eq!(
            chosen(&virtual_root, Some("zzz"), &[]),
            "package(s) `zzz` not found in workspace `/r`"
        );
        assert_eq!(
            chosen(&virtual_root, Some("a@0.1.0"), &[]),
            "package(s) `a@0.1.0` not found in workspace `/r`"
        );
    }

    #[test]
    fn two_binaries_need_a_default_run() {
        let without = with_binaries(TWO_PACKAGES, &[], &["a"]);
        let with = with_binaries(TWO_PACKAGES, &[("a", "a2")], &["a", "b"]);

        assert_eq!(
            chosen(&without, None, &[]),
            "`cargo run` could not determine which binary to run. Use the `--bin` option to \
             specify a binary, or the `default-run` manifest key.\navailable binaries: a, a2"
        );
        assert_eq!(chosen(&with, Some("a"), &[]), "a/a2");
        assert_eq!(chosen(&with, None, &[]), "a/a2");
    }

    #[test]
    fn two_candidates_with_a_default_run_each_need_a_choice() {
        let both = with_binaries(TWO_PACKAGES, &[("a", "a2"), ("b", "b")], &["a", "b"]);

        assert!(chosen(&both, None, &[]).ends_with("available binaries: a, a2, b"));
        assert_eq!(chosen(&both, Some("b"), &[]), "b/b");
    }

    #[test]
    fn bin_chooses_among_the_candidates_without_a_package() {
        let virtual_root = with_binaries(TWO_PACKAGES, &[("a", "a")], &["a", "b"]);

        assert_eq!(chosen(&virtual_root, None, &["a2"]), "a/a2");
        assert_eq!(chosen(&virtual_root, None, &["b"]), "b/b");
        assert_eq!(
            chosen(&virtual_root, None, &["nope"]),
            "no bin target named `nope` in default-run packages\n\
             help: available bin targets:\n    a\n    a2\n    b"
        );
        assert!(
            chosen(&virtual_root, Some("b"), &["a"])
                .starts_with("no bin target named `a` in `b` package\n")
        );
        assert_eq!(
            chosen(&virtual_root, None, &["a", "b"]),
            "`cargo run` can run at most one executable, but multiple were specified"
        );
    }

    #[test]
    fn a_package_without_binaries_has_nothing_to_run() {
        let library = with_binaries(&[("lib", &[]), ("b", &["b"])], &[], &["lib", "b"]);

        assert_eq!(
            chosen(&library, Some("lib"), &[]),
            "a bin target must be available for `cargo run`"
        );
    }

    #[test]
    fn the_program_learns_its_binary_and_the_real_cargo() {
        let binary = Binary {
            version: Version::new(1, 2, 3),
            ..Binary::fixture("app", "pkg", false)
        };
        let expected: [(&str, OsString); 5] = [
            ("CARGO", "/bin/cargo".into()),
            ("CARGO_MANIFEST_DIR", "/r/pkg".into()),
            ("CARGO_PKG_NAME", "pkg".into()),
            ("CARGO_PKG_VERSION", "1.2.3".into()),
            ("CARGO_BIN_NAME", "app".into()),
        ];

        assert_eq!(binary.environment(Path::new("/bin/cargo")), expected);
    }

    #[test]
    fn longest_directory_wins() {
        let members = [
            Member::fixture("outer", "/r/a", true),
            Member::fixture("inner", "/r/a/b", true),
        ];

        let found = longest_prefix(members.iter(), Path::new("/r/a/b/src/lib.rs"));

        assert_eq!(found.map(|m| m.name.as_str()), Some("inner"));
    }

    #[test]
    fn prefix_is_by_component() {
        let members = [Member::fixture("a", "/r/a", true)];

        assert!(longest_prefix(members.iter(), Path::new("/r/ab/x.rs")).is_none());
    }

    #[test]
    fn root_package_is_selected_only_beside_other_members() {
        let alone = workspace(vec![Member::fixture("top", "/r", true)]);
        let beside = workspace(vec![
            Member::fixture("top", "/r", true),
            Member::fixture("sub", "/r/sub", true),
        ]);

        assert!(alone.member_at(Path::new("/r")).is_none());
        assert!(alone.member_at(Path::new("/r/src")).is_none());
        assert_eq!(
            beside.member_at(Path::new("/r")).map(|m| m.name.as_str()),
            Some("top")
        );
        assert_eq!(
            beside
                .member_at(Path::new("/r/sub/src"))
                .map(|m| m.name.as_str()),
            Some("sub")
        );
    }

    #[test]
    fn nested_members_leave_out_the_root_package() {
        let beside = workspace(vec![
            Member::fixture("top", "/r", true),
            Member::fixture("sub", "/r/sub", true),
        ]);

        let names: Vec<_> = beside
            .nested_members()
            .iter()
            .map(|m| m.name.as_str())
            .collect();

        assert_eq!(names, ["sub"]);
    }
}
