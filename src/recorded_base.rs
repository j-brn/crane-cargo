//! The recorded base: the last workspace base kept for a base kind and profile,
//! with the link that keeps it in the store.

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use tempfile::NamedTempFile;

use crate::nix::Derivation;
use crate::request::Subcommand;
use crate::working_tree::{Commit, WorkingTree};

/// The kind of workspace base a subcommand inherits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BaseKind {
    /// The test build, inherited by `test` and `build`.
    TestBuild,
    /// The clippy check's output, inherited by `clippy`.
    Clippy,
}

impl BaseKind {
    /// The base kind `subcommand` inherits as Nix plans it, or `None` when it
    /// takes no workspace base.
    pub(crate) fn of(subcommand: Subcommand) -> Option<Self> {
        match subcommand.planned() {
            Subcommand::Test | Subcommand::Build | Subcommand::Run => Some(Self::TestBuild),
            Subcommand::Clippy => Some(Self::Clippy),
            Subcommand::Check | Subcommand::Doc | Subcommand::LlvmCov | Subcommand::Tarpaulin => {
                None
            }
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::TestBuild => "test-build",
            Self::Clippy => "clippy",
        }
    }
}

/// The record file's content: the recorded base's revision and derivation,
/// and the revision whose base failed to build.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct BaseRecord {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    revision: Option<Commit>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    derivation: Option<Derivation>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    failed: Option<Commit>,
}

impl BaseRecord {
    fn kept(&self, revision: &Commit, derivation: &Derivation) -> Self {
        Self {
            revision: Some(revision.clone()),
            derivation: Some(derivation.clone()),
            failed: self.failed.clone().filter(|failed| failed != revision),
        }
    }

    /// The revision whose base failed to build.
    pub(crate) fn failed(&self) -> Option<&Commit> {
        self.failed.as_ref()
    }

    /// The recorded revision, when it is `HEAD` of `tree` or one of its
    /// ancestors and the derivation's outputs are in the store.
    pub(crate) fn usable(&self, tree: &WorkingTree) -> Option<&Commit> {
        let (Some(revision), Some(derivation)) = (&self.revision, &self.derivation) else {
            return None;
        };

        (tree.is_ancestor(revision).unwrap_or(false) && derivation.outputs_valid())
            .then_some(revision)
    }
}

/// The record file and the base link of one base kind and profile.
pub(crate) struct BaseFiles {
    link: PathBuf,
    file: PathBuf,
}

impl BaseFiles {
    /// The files of the recorded base of `kind` in `profile`, kept in `dir`.
    pub(crate) fn new(dir: &Path, kind: BaseKind, profile: &str) -> Self {
        let name = format!("{}-{profile}-base", kind.name());

        Self {
            link: dir.join(&name),
            file: dir.join(format!("{name}.json")),
        }
    }

    /// The out-link that keeps the recorded base in the store.
    pub(crate) fn link(&self) -> &Path {
        &self.link
    }

    /// The recorded base; an absent, unreadable or malformed record reads as
    /// empty.
    pub(crate) fn read(&self) -> BaseRecord {
        fs::read(&self.file)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    /// Whether the record names `derivation` at `revision` and no failure of
    /// `revision`.
    pub(crate) fn names(&self, revision: &Commit, derivation: &Derivation) -> bool {
        let current = self.read();

        current == current.kept(revision, derivation)
    }

    /// Records `derivation` as the base at `revision` unless the record
    /// already names it, and forgets a failure of `revision`; a failure to
    /// write only prints a warning.
    pub(crate) fn keep(&self, revision: &Commit, derivation: &Derivation) {
        let current = self.read();
        let kept = current.kept(revision, derivation);

        if current != kept {
            self.write(&kept);
        }
    }

    /// Notes that the base at `revision` failed to build, keeping the rest of
    /// the record; a failure to write only prints a warning.
    pub(crate) fn mark_failed(&self, revision: &Commit) {
        let record = BaseRecord {
            failed: Some(revision.clone()),
            ..self.read()
        };

        self.write(&record);
    }

    fn write(&self, record: &BaseRecord) {
        if let Err(error) = self.replace(record) {
            eprintln!("warning: cannot record the workspace base: {error:#}");
        }
    }

    fn replace(&self, record: &BaseRecord) -> Result<()> {
        use std::io::Write;

        let dir = self
            .file
            .parent()
            .context("the record file has no directory")?;

        fs::create_dir_all(dir).with_context(|| format!("cannot create {}", dir.display()))?;

        let mut temporary = NamedTempFile::new_in(dir)
            .with_context(|| format!("cannot write in {}", dir.display()))?;

        serde_json::to_writer(&mut temporary, record).context("cannot write the record")?;
        temporary.flush().context("cannot write the record")?;
        temporary
            .persist(&self.file)
            .map(drop)
            .with_context(|| format!("cannot replace {}", self.file.display()))
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::{BaseFiles, BaseKind, BaseRecord};
    use crate::nix::Derivation;
    use crate::request::Subcommand;
    use crate::working_tree::Commit;

    fn derivation() -> Derivation {
        Derivation::repeating('a', "x-test-build-0.1.0")
    }

    fn files() -> (tempfile::TempDir, BaseFiles) {
        let dir = tempfile::tempdir().expect("temporary directory");
        let files = BaseFiles::new(&dir.path().join("crane-cargo"), BaseKind::Clippy, "dev");

        (dir, files)
    }

    #[test]
    fn a_kept_base_reads_back_and_is_named() {
        let (dir, files) = files();

        files.keep(&Commit::repeating('1'), &derivation());

        assert!(files.names(&Commit::repeating('1'), &derivation()));
        assert!(!files.names(&Commit::repeating('2'), &derivation()));
        assert_eq!(
            files.read(),
            BaseRecord {
                revision: Some(Commit::repeating('1')),
                derivation: Some(derivation()),
                failed: None,
            }
        );
        assert!(
            dir.path()
                .join("crane-cargo/clippy-dev-base.json")
                .is_file()
        );
        assert_eq!(files.link(), dir.path().join("crane-cargo/clippy-dev-base"));
    }

    #[test]
    fn an_absent_or_malformed_record_reads_as_empty() {
        let (_dir, files) = files();

        assert_eq!(files.read(), BaseRecord::default());

        files.keep(&Commit::repeating('1'), &derivation());
        fs::write(&files.file, "{\"revision\":").expect("write the record");

        assert_eq!(files.read(), BaseRecord::default());
    }

    #[test]
    fn a_revision_must_be_a_full_hexadecimal_hash() {
        let (_dir, files) = files();
        let derivation = serde_json::to_string(&derivation()).expect("serialise");
        fs::create_dir_all(files.file.parent().expect("a parent")).expect("create directory");

        for revision in ["HEAD", &"g".repeat(40), &"A".repeat(40), &"a".repeat(39)] {
            let text = format!("{{\"revision\":\"{revision}\",\"derivation\":{derivation}}}");
            fs::write(&files.file, text).expect("write the record");

            assert_eq!(files.read(), BaseRecord::default(), "{revision}");
        }

        assert!(Commit::try_from("b".repeat(64)).is_ok());
    }

    #[test]
    fn keeping_a_base_forgets_only_a_failure_of_its_revision() {
        let (_dir, files) = files();
        let (one, two) = (Commit::repeating('1'), Commit::repeating('2'));

        files.keep(&one, &derivation());
        files.mark_failed(&two);

        let marked = files.read();

        assert_eq!(marked.failed(), Some(&two));
        assert_eq!(marked.revision, Some(one.clone()));
        assert_eq!(marked.derivation, Some(derivation()));
        assert!(files.names(&one, &derivation()));

        files.keep(&one, &derivation());
        assert_eq!(files.read().failed(), Some(&two));

        files.mark_failed(&one);
        assert!(!files.names(&one, &derivation()));

        files.keep(&one, &derivation());
        assert_eq!(files.read().failed(), None);
    }

    #[test]
    fn run_records_the_base_of_build() {
        assert_eq!(BaseKind::of(Subcommand::Run), Some(BaseKind::TestBuild));
        assert_eq!(BaseKind::of(Subcommand::Build), Some(BaseKind::TestBuild));
    }

    #[test]
    fn check_records_no_base() {
        assert_eq!(BaseKind::of(Subcommand::Check), None);
    }
}
