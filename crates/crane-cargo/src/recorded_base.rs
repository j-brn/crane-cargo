//! The recorded base: the last workspace base kept for a base kind and profile,
//! with the link that keeps it in the store.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::derivation::Derivation;
use crate::record_file;
use crate::request::Subcommand;
use crate::terminal;
use crate::working_tree::{Commit, WorkingTree};

/// The kind of workspace base a subcommand inherits.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum BaseKind {
    /// The test build, inherited by `test`.
    TestBuild,
    /// The output of a plain `cargo build`, inherited by `build` and `run`.
    Package,
    /// The clippy check's output, inherited by `clippy`.
    Clippy,
}

impl BaseKind {
    /// The base kind `subcommand` inherits as Nix plans it, or `None` when it
    /// takes no workspace base.
    pub(crate) fn of(subcommand: Subcommand) -> Option<Self> {
        match subcommand.planned() {
            Subcommand::Test => Some(Self::TestBuild),
            Subcommand::Build | Subcommand::Run => Some(Self::Package),
            Subcommand::Clippy => Some(Self::Clippy),
            Subcommand::Check | Subcommand::Doc | Subcommand::LlvmCov | Subcommand::Tarpaulin => {
                None
            }
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::TestBuild => "test-build",
            Self::Package => "package",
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

    /// The recorded derivation, when the record names it as the base at
    /// `revision`.
    pub(crate) fn derivation_at(&self, revision: &Commit) -> Option<&Derivation> {
        self.derivation
            .as_ref()
            .filter(|_| self.revision.as_ref() == Some(revision))
    }

    /// The recorded revision and derivation, when the revision is `HEAD` of
    /// `tree` or one of its ancestors and the derivation's outputs are in the
    /// store.
    pub(crate) fn usable(&self, tree: &WorkingTree) -> Option<(Commit, Derivation)> {
        usable_records(vec![self.clone()], tree).next()
    }
}

// The one rule of which records can be used. A revision git cannot compare
// with `HEAD` is not used.
fn usable_records(
    records: Vec<BaseRecord>,
    tree: &WorkingTree,
) -> impl Iterator<Item = (Commit, Derivation)> + use<> {
    nearest_first(
        records,
        &|revision| tree.commits_since(revision).ok().flatten(),
        Derivation::outputs_valid,
    )
}

// `commits_since` gives none for a revision that is not `HEAD` or an ancestor,
// and `in_store` is asked of a record only when its turn comes.
fn nearest_first<F: Fn(&Derivation) -> bool>(
    records: Vec<BaseRecord>,
    commits_since: &dyn Fn(&Commit) -> Option<u64>,
    in_store: F,
) -> impl Iterator<Item = (Commit, Derivation)> + use<F> {
    let mut near: Vec<(u64, Commit, Derivation)> = records
        .into_iter()
        .filter_map(|record| Some((record.revision?, record.derivation?)))
        .filter_map(|(revision, derivation)| {
            Some((commits_since(&revision)?, revision, derivation))
        })
        .collect();

    near.sort_by_key(|(commits, ..)| *commits);

    near.into_iter()
        .map(|(_, revision, derivation)| (revision, derivation))
        .filter(move |(_, derivation)| in_store(derivation))
}

/// The record file and the base link of one base kind and profile.
pub(crate) struct BaseFiles {
    link: PathBuf,
    file_name: String,
    file: Option<PathBuf>,
}

impl BaseFiles {
    /// The files of the recorded base of `kind` in `profile`: the link in
    /// `link_dir` and the record in `record_dir`, when the call has one.
    pub(crate) fn new(
        link_dir: &Path,
        record_dir: Option<&Path>,
        kind: BaseKind,
        profile: &str,
    ) -> Self {
        let name = format!("{}-{profile}-base", kind.name());
        let file_name = format!("{name}.json");

        Self {
            link: link_dir.join(name),
            file: record_dir.map(|dir| dir.join(&file_name)),
            file_name,
        }
    }

    /// The out-link that keeps the recorded base in the store.
    pub(crate) fn link(&self) -> &Path {
        &self.link
    }

    /// The recorded base; an absent, unreadable or malformed record reads as
    /// empty.
    pub(crate) fn read(&self) -> BaseRecord {
        record_file::read_or_default(self.file.as_deref())
    }

    /// The usable records of this base kind and profile in the record
    /// directories `dirs`, without those at `known`, nearest to `HEAD` of
    /// `tree` first. It only reads them, and asks the store about one when it
    /// is taken.
    pub(crate) fn usable_in(
        &self,
        dirs: &[PathBuf],
        tree: &WorkingTree,
        known: Option<&Commit>,
    ) -> impl Iterator<Item = (Commit, Derivation)> + use<> {
        let records = dirs
            .iter()
            .map(|dir| dir.join(&self.file_name))
            .map(|file| record_file::read_or_default::<BaseRecord>(Some(&file)))
            .filter(|record| record.revision.as_ref() != known)
            .collect();

        usable_records(records, tree)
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
        if let Err(error) = record_file::replace(self.file.as_deref(), record) {
            terminal::warning(&format!("cannot record the workspace base: {error:#}"));
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::fs;
    use std::path::Path;

    use super::{BaseFiles, BaseKind, BaseRecord, nearest_first};
    use crate::derivation::Derivation;
    use crate::request::Subcommand;
    use crate::working_tree::Commit;

    fn derivation() -> Derivation {
        Derivation::repeating('a', "x-test-build-0.1.0")
    }

    fn files() -> (tempfile::TempDir, BaseFiles) {
        let dir = tempfile::tempdir().expect("temporary directory");
        let files = BaseFiles::new(
            &dir.path().join("links"),
            Some(&dir.path().join("records")),
            BaseKind::Clippy,
            "dev",
        );

        (dir, files)
    }

    fn file(files: &BaseFiles) -> &Path {
        files.file.as_deref().expect("a record file")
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
        assert!(dir.path().join("records/clippy-dev-base.json").is_file());
        assert_eq!(files.link(), dir.path().join("links/clippy-dev-base"));
    }

    #[test]
    fn a_record_gives_its_derivation_only_for_its_revision() {
        let (_dir, files) = files();

        assert_eq!(files.read().derivation_at(&Commit::repeating('1')), None);

        files.keep(&Commit::repeating('1'), &derivation());

        let record = files.read();

        assert_eq!(
            record.derivation_at(&Commit::repeating('1')),
            Some(&derivation())
        );
        assert_eq!(record.derivation_at(&Commit::repeating('2')), None);
    }

    #[test]
    fn an_absent_or_malformed_record_reads_as_empty() {
        let (_dir, files) = files();

        assert_eq!(files.read(), BaseRecord::default());

        files.keep(&Commit::repeating('1'), &derivation());
        fs::write(file(&files), "{\"revision\":").expect("write the record");

        assert_eq!(files.read(), BaseRecord::default());
    }

    #[test]
    fn a_revision_must_be_a_full_hexadecimal_hash() {
        let (_dir, files) = files();
        let derivation = serde_json::to_string(&derivation()).expect("serialise");
        fs::create_dir_all(file(&files).parent().expect("a parent")).expect("create directory");

        for revision in ["HEAD", &"g".repeat(40), &"A".repeat(40), &"a".repeat(39)] {
            let text = format!("{{\"revision\":\"{revision}\",\"derivation\":{derivation}}}");
            fs::write(file(&files), text).expect("write the record");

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
    fn records_come_nearest_first_and_the_store_is_asked_one_at_a_time() {
        let derivation_of = |digit| Derivation::repeating(digit, "x-test-build-0.1.0");
        let record = |digit: char| {
            BaseRecord::default().kept(&Commit::repeating(digit), &derivation_of(digit))
        };
        let asked = Cell::new(0);
        let records = "987654321"
            .chars()
            .map(record)
            .chain([BaseRecord::default()])
            .collect();
        let mut usable = nearest_first(
            records,
            &|revision| {
                revision.as_str()[..1]
                    .parse()
                    .ok()
                    .filter(|commits| *commits != 1)
            },
            |derivation| {
                asked.set(asked.get() + 1);

                *derivation == derivation_of('8')
            },
        );

        assert_eq!(asked.get(), 0);
        assert_eq!(
            usable.next(),
            Some((Commit::repeating('8'), derivation_of('8')))
        );
        assert_eq!(asked.get(), 7);
    }

    #[test]
    fn run_records_the_base_of_build() {
        assert_eq!(BaseKind::of(Subcommand::Run), Some(BaseKind::Package));
        assert_eq!(BaseKind::of(Subcommand::Build), Some(BaseKind::Package));
    }

    #[test]
    fn check_records_no_base() {
        assert_eq!(BaseKind::of(Subcommand::Check), None);
    }
}
