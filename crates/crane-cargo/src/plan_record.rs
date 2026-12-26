//! The record of the plans on disk: the format of `plans.json`, and finding and
//! keeping plans in it.

use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::derivation::Derivation;
use crate::nix::Plan;
use crate::record_file;
use crate::terminal;
use crate::tree_bases::{TreeBase, TreeBases};
use crate::working_tree::Content;

const FILE_NAME: &str = "plans.json";
const LIMIT: usize = 32;
// A plan is read back without the checks that decided whether to record it.
// When those rules or the way a content is named change, raise this so entries
// recorded under the old ones stop being used.
const RULES: u32 = 2;

/// What one evaluation asks: the flake directory relative to the root, the
/// attribute and the expression without the base's proposal.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Key {
    pub(crate) flake_dir: PathBuf,
    pub(crate) attribute: String,
    pub(crate) expression: String,
}

/// A recorded plan with the content of the working tree it was evaluated for.
#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Entry {
    pub(crate) content: Content,
    #[serde(flatten)]
    pub(crate) key: Key,
    pub(crate) plan: Plan,
    /// Whether the flake was asked for its `workspaces` with this content before
    /// the plan was recorded. Older versions did not ask and wrote no such field.
    #[serde(default)]
    pub(crate) looked_for_workspaces: bool,
}

/// What the file holds: the entries, newest first, and the tree bases.
#[derive(Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PlanRecord {
    nix_config: String,
    pub(crate) plans: Vec<Entry>,
    #[serde(default)]
    pub(crate) tree_bases: TreeBases,
}

fn digest(config: &str) -> String {
    let mut hasher = DefaultHasher::new();

    RULES.hash(&mut hasher);
    config.hash(&mut hasher);

    format!("{:016x}", hasher.finish())
}

/// The file of the recorded plans, if the call has one, and the header it is
/// valid under. It is read again on each lookup and each record.
pub(crate) struct PlansFile {
    path: Option<PathBuf>,
    header: String,
}

impl PlansFile {
    /// The file in the record directory `dir`, if the call has one, valid for
    /// the Nix configuration `config`.
    pub(crate) fn new(dir: Option<&Path>, config: &str) -> Self {
        Self {
            path: dir.map(|dir| dir.join(FILE_NAME)),
            header: digest(config),
        }
    }

    /// The record; an absent, unreadable or malformed file and one under
    /// another header read as empty.
    pub(crate) fn read(&self) -> PlanRecord {
        let record: PlanRecord = record_file::read_or_default(self.path.as_deref());

        if record.nix_config == self.header {
            return record;
        }

        PlanRecord {
            nix_config: self.header.clone(),
            ..PlanRecord::default()
        }
    }

    /// The plan recorded for `content` and `key`, if it is valid and `exists`
    /// holds for each of its derivations.
    pub(crate) fn find(
        &self,
        content: &Content,
        key: &Key,
        exists: impl Fn(&Derivation) -> bool,
    ) -> Option<Plan> {
        self.read()
            .plans
            .into_iter()
            .find(|entry| entry.key == *key && entry.content == *content)
            .map(|entry| entry.plan)
            .filter(|plan| plan.validate().is_ok())
            .filter(|plan| plan.derivations().all(exists))
    }

    /// Puts `entry` in front in place of the one with the same key, drops the
    /// oldest beyond the limit and keeps `tree_base`. A failure to write only
    /// prints a warning.
    pub(crate) fn keep(&self, entry: Entry, tree_base: Option<TreeBase>) {
        let mut record = self.read();

        if let Some(tree_base) = tree_base {
            record.tree_bases.keep(tree_base);
        }

        record.plans.retain(|stored| stored.key != entry.key);
        record.plans.insert(0, entry);
        record.plans.truncate(LIMIT);

        if let Err(error) = record_file::replace(self.path.as_deref(), &record) {
            terminal::warning(&format!("cannot record the plan: {error:#}"));
        }
    }
}

#[cfg(test)]
pub(crate) mod fixture {
    use std::path::{Path, PathBuf};

    use super::{Entry, Key, PlansFile};
    use crate::nix::Plan;
    use crate::working_tree::Content;

    pub(crate) fn content(digit: char, tree: Option<char>) -> Content {
        Content::repeating(digit, tree.map(|digit| digit.to_string().repeat(40)))
    }

    pub(crate) fn key(expression: &str) -> Key {
        Key {
            flake_dir: PathBuf::new(),
            attribute: ".#lib.crane-cargo.x.plan".into(),
            expression: expression.into(),
        }
    }

    pub(crate) fn entry(content: Content, expression: &str, plan: Plan) -> Entry {
        Entry {
            content,
            key: key(expression),
            plan,
            looked_for_workspaces: true,
        }
    }

    pub(crate) fn noted() -> Plan {
        Plan {
            notes: vec!["a note".into()],
            ..Plan::sample()
        }
    }

    pub(crate) fn path(file: &PlansFile) -> &Path {
        file.path.as_deref().expect("a record file")
    }

    pub(crate) fn found(file: &PlansFile, content: &Content, key: &Key) -> Option<Plan> {
        file.find(content, key, |_| true)
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::PathBuf;

    use serde_json::json;

    use super::fixture::{content, entry, found, key, noted, path};
    use super::{LIMIT, PlanRecord, PlansFile, digest};
    use crate::nix::Plan;
    use crate::record_file;

    fn plans() -> (tempfile::TempDir, PlansFile) {
        let dir = tempfile::tempdir().expect("temporary directory");
        let plans = PlansFile::new(Some(&dir.path().join("crane-cargo")), "config");

        (dir, plans)
    }

    #[test]
    fn a_kept_plan_is_found_by_its_whole_key() {
        let (_dir, plans) = plans();
        let one = content('1', None);

        plans.keep(entry(one.clone(), "e", noted()), None);

        let back = found(&plans, &one, &key("e")).expect("a hit");

        assert_eq!(back.profile_dir, "debug");
        assert_eq!(back.notes, ["a note"]);
        assert!(found(&plans, &content('2', None), &key("e")).is_none());
        assert!(found(&plans, &content('1', Some('3')), &key("e")).is_none());
        assert!(found(&plans, &one, &key("other")).is_none());

        let mut other = key("e");
        other.flake_dir = PathBuf::from("sub");
        assert!(found(&plans, &one, &other).is_none());

        let mut other = key("e");
        other.attribute = ".#other".into();
        assert!(found(&plans, &one, &other).is_none());
    }

    #[test]
    fn keeping_replaces_the_entry_of_the_same_request_shape() {
        let (_dir, plans) = plans();

        plans.keep(entry(content('1', None), "e", Plan::sample()), None);
        plans.keep(entry(content('1', None), "f", Plan::sample()), None);
        plans.keep(
            entry(
                content('2', None),
                "e",
                Plan {
                    profile_dir: "release".into(),
                    ..Plan::sample()
                },
            ),
            None,
        );

        assert!(found(&plans, &content('1', None), &key("e")).is_none());
        assert!(found(&plans, &content('1', None), &key("f")).is_some());
        assert_eq!(
            found(&plans, &content('2', None), &key("e"))
                .expect("a hit")
                .profile_dir,
            "release"
        );
    }

    #[test]
    fn the_33rd_request_shape_drops_the_oldest() {
        let (_dir, plans) = plans();

        for number in 0..LIMIT + 1 {
            plans.keep(
                entry(content('1', None), &number.to_string(), Plan::sample()),
                None,
            );
        }

        assert!(found(&plans, &content('1', None), &key("0")).is_none());
        assert!(found(&plans, &content('1', None), &key("1")).is_some());
        assert!(found(&plans, &content('1', None), &key(&LIMIT.to_string())).is_some());
    }

    #[test]
    fn a_bad_file_reads_as_empty_and_keeping_writes_the_current_header() {
        let (_dir, plans) = plans();
        let one = content('1', None);
        let good = entry(one.clone(), "e", Plan::sample());
        let write = |text: String| {
            fs::create_dir_all(path(&plans).parent().expect("a parent")).expect("create directory");
            fs::write(path(&plans), text).expect("write the file");
        };
        let whole = |header: &str, entries: serde_json::Value| {
            json!({"nixConfig": header, "plans": entries}).to_string()
        };
        let entries = json!([good]);
        let bad_head = json!([{"content": {"head": "x"}, "flakeDir": "", "attribute": "a",
            "expression": "e", "plan": Plan::sample()}]);

        for text in [
            "{\"nixConfig\":".to_owned(),
            whole(&digest("other"), entries.clone()),
            whole(&plans.header, bad_head),
        ] {
            write(text);

            assert!(found(&plans, &one, &key("e")).is_none());

            plans.keep(entry(content('2', None), "f", Plan::sample()), None);
            let file: PlanRecord = record_file::read_or_default(Some(path(&plans)));

            assert_eq!(file.nix_config, plans.header);
            assert_eq!(file.plans.len(), 1);
        }

        write(whole(&plans.header, entries));

        assert!(found(&plans, &one, &key("e")).is_some());
    }

    #[test]
    fn a_plan_with_a_bad_profile_dir_or_a_missing_derivation_is_not_found() {
        let (_dir, plans) = plans();
        let one = content('1', None);

        plans.keep(
            entry(
                one.clone(),
                "bad",
                Plan {
                    profile_dir: "a/b".into(),
                    ..Plan::sample()
                },
            ),
            None,
        );
        plans.keep(entry(one.clone(), "e", Plan::sample()), None);

        assert!(found(&plans, &one, &key("bad")).is_none());
        assert!(plans.find(&one, &key("e"), |_| false).is_none());
        assert!(plans.find(&one, &key("e"), |_| true).is_some());
    }

    #[test]
    fn an_entry_is_written_flat() {
        let written = serde_json::to_value(entry(content('1', None), "e", Plan::sample()))
            .expect("an entry as JSON");
        let mut names: Vec<_> = written.as_object().expect("an object").keys().collect();

        names.sort();

        assert_eq!(
            names,
            [
                "attribute",
                "content",
                "expression",
                "flakeDir",
                "lookedForWorkspaces",
                "plan"
            ]
        );
        assert_eq!(written["flakeDir"], "");
    }

    #[test]
    fn an_entry_that_does_not_say_it_looked_for_workspaces_is_still_found() {
        let (_dir, plans) = plans();
        let one = content('1', None);

        plans.keep(entry(one.clone(), "e", Plan::sample()), None);

        let text = fs::read_to_string(path(&plans)).expect("read the file");
        let older = text.replace(",\"lookedForWorkspaces\":true", "");

        assert_ne!(older, text);
        fs::write(path(&plans), older).expect("write the file");

        assert!(!plans.read().plans[0].looked_for_workspaces);
        assert!(found(&plans, &one, &key("e")).is_some());
    }
}
