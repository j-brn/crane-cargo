//! The content of a working tree: what identifies the tree nix would read.

use std::env;
use std::ffi::OsStr;
use std::fs::{self, File};
use std::path::Path;

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

use super::tree::{Commit, WorkingTree};
use crate::process;

const INDEX_FILE: &str = "GIT_INDEX_FILE";
// The commands on the throwaway index must not run the user's hooks or wait
// for a sync.
const ISOLATED: [&str; 6] = [
    "-c",
    "core.hooksPath=/dev/null",
    "-c",
    "core.fsmonitor=false",
    "-c",
    "core.fsync=none",
];

/// What identifies the tree nix would read: the `HEAD` commit and, on a dirty
/// tree, the tree hash of the tracked work-tree content.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Content {
    head: Commit,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    tree: Option<String>,
}

impl Content {
    /// Whether this is what the commit `head` with the tree `head_tree` holds:
    /// a clean tree on that commit, or tracked files that make up that tree.
    pub(crate) fn is_content_of(&self, head: &Commit, head_tree: &str) -> bool {
        match &self.tree {
            None => self.head == *head,
            Some(tree) => tree == head_tree,
        }
    }
}

#[cfg(test)]
impl Content {
    /// The content of a tree whose `HEAD` hash repeats `digit`.
    pub(crate) fn repeating(digit: char, tree: Option<String>) -> Self {
        Self {
            head: Commit::repeating(digit),
            tree,
        }
    }
}

impl WorkingTree {
    /// The content, or `None` when none can be taken: there is no `HEAD`, the
    /// root has a `.gitmodules`, `GIT_INDEX_FILE` names another index than the
    /// default, or git fails. Taking it leaves the user's index and object
    /// store unchanged.
    pub(crate) fn content(&self) -> Option<Content> {
        let index_file = env::var_os(INDEX_FILE);

        self.content_with(index_file.as_deref()).ok().flatten()
    }

    fn content_with(&self, index_file: Option<&OsStr>) -> Result<Option<Content>> {
        if self.root().join(".gitmodules").exists() {
            return Ok(None);
        }

        // The variable would make git answer with the index it names.
        let output = process::output(
            self.command([
                "rev-parse",
                "--path-format=absolute",
                "HEAD^{commit}",
                "--git-path",
                "index",
                "--git-path",
                "objects",
            ])
            .env_remove(INDEX_FILE),
        )?;

        if !output.status.success() {
            return Ok(None);
        }

        let text = process::text(&output.stdout);
        let lines: Vec<_> = text.lines().collect();
        let [head, index, objects] = lines[..] else {
            bail!("git printed {} lines, not three", lines.len());
        };

        if index_file.is_some_and(|named| self.root().join(named) != Path::new(index)) {
            return Ok(None);
        }

        let tree = if self.is_clean()? {
            None
        } else {
            Some(self.tree_of_changes(Path::new(index), Path::new(objects))?)
        };

        Ok(Some(Content {
            head: Commit::try_from(head.to_owned())?,
            tree,
        }))
    }

    // `add -u` and `write-tree` run on a copy of the index with an empty
    // object directory in front of the user's, so nothing of the user's
    // repository changes.
    fn tree_of_changes(&self, index: &Path, objects: &Path) -> Result<String> {
        let scratch = tempfile::tempdir().context("cannot create a temporary directory")?;
        let copy = scratch.path().join("index");
        let scratch_objects = scratch.path().join("objects");

        // Git rereads entries that are not older than their index, so the copy
        // must not look newer. Read first, the time is never too new.
        let modified = fs::metadata(index)
            .and_then(|metadata| metadata.modified())
            .context("cannot read the modification time of the index")?;

        fs::copy(index, &copy).context("cannot copy the index")?;
        File::open(&copy)
            .and_then(|copy| copy.set_modified(modified))
            .context("cannot set the modification time of the copied index")?;
        fs::create_dir(&scratch_objects).context("cannot create an object directory")?;

        let isolated = |args: &[&str]| {
            let mut command = self.command(ISOLATED.iter().chain(args));
            command
                .env(INDEX_FILE, &copy)
                .env("GIT_OBJECT_DIRECTORY", &scratch_objects)
                .env("GIT_ALTERNATE_OBJECT_DIRECTORIES", objects);
            command
        };

        process::stdout(&mut isolated(&["add", "-u"]))?;
        let tree = process::stdout(&mut isolated(&["write-tree"]))?;

        Ok(process::text(&tree))
    }
}

#[cfg(test)]
mod tests {
    use std::env;
    use std::fs::{self, File};
    use std::path::Path;
    use std::time::{Duration, SystemTime};

    use super::super::fixture::{commit, git, initialised, object_count, tracked_file};
    use super::{Content, INDEX_FILE, WorkingTree};

    fn tree_of(tree: &WorkingTree) -> Option<String> {
        tree.content_with(None)
            .expect("read the content")
            .expect("a content")
            .tree
    }

    #[test]
    fn a_clean_tree_has_the_head_and_no_tree_and_untracked_files_change_nothing() {
        let (dir, tree) = tracked_file();

        fs::write(dir.path().join("new.rs"), "").expect("write a file");

        let content = tree.content_with(None).expect("read").expect("a content");

        assert_eq!(Some(content.head), tree.head().expect("read HEAD"));
        assert_eq!(content.tree, None);
    }

    #[test]
    fn a_commit_is_named_by_its_clean_tree_and_by_the_content_it_was_made_from() {
        let (dir, tree) = tracked_file();
        let content = || tree.content_with(None).expect("read").expect("a content");
        let names_head = |content: &Content| {
            let head = tree.head().expect("read HEAD").expect("a commit");

            content.is_content_of(&head, &tree.head_tree().expect("read the tree"))
        };
        let clean = content();

        assert!(names_head(&clean));

        fs::write(dir.path().join("a.rs"), "two").expect("write a file");
        let edited = content();

        assert!(!names_head(&edited));

        commit(&tree, "second");

        assert!(names_head(&edited));
        assert!(!names_head(&clean));
        assert!(names_head(&content()));
    }

    #[test]
    fn the_content_follows_the_process_environment() {
        let (_dir, tree) = tracked_file();
        let index_file = env::var_os(INDEX_FILE);

        assert_eq!(
            tree.content(),
            tree.content_with(index_file.as_deref()).ok().flatten()
        );
    }

    #[test]
    fn the_tree_follows_the_work_tree_content_and_not_the_staging() {
        let (dir, tree) = tracked_file();
        let file = dir.path().join("a.rs");

        fs::write(&file, "two").expect("write a file");
        let two = tree_of(&tree);

        assert!(two.is_some());

        git(&tree, &["add", "a.rs"]);

        assert_eq!(tree_of(&tree), two);

        fs::write(&file, "three").expect("write a file");

        assert_ne!(tree_of(&tree), two);

        fs::remove_file(&file).expect("remove a file");
        let deleted = tree_of(&tree);

        assert!(deleted.is_some());
        assert_ne!(deleted, two);

        git(&tree, &["reset", "--quiet", "--hard"]);

        assert_eq!(tree_of(&tree), None);
    }

    #[test]
    fn a_staged_file_edited_afterwards_has_the_tree_of_the_same_unstaged_edit() {
        let (dir, tree) = tracked_file();
        let file = dir.path().join("a.rs");

        fs::write(&file, "staged").expect("write a file");
        git(&tree, &["add", "a.rs"]);
        fs::write(&file, "two").expect("write a file");
        let staged_then_edited = tree_of(&tree);
        git(&tree, &["reset", "--quiet", "a.rs"]);

        assert!(staged_then_edited.is_some());
        assert_eq!(tree_of(&tree), staged_then_edited);
    }

    #[test]
    fn a_same_size_edit_in_the_tick_of_the_index_write_changes_the_content() {
        let (dir, tree) = tracked_file();
        let file = dir.path().join("a.rs");
        let tick = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000_000);
        let set_to_tick = |path: &Path| {
            File::options()
                .write(true)
                .open(path)
                .and_then(|file| file.set_modified(tick))
                .expect("set the modification time");
        };

        git(&tree, &["config", "core.trustctime", "false"]);
        set_to_tick(&file);
        git(&tree, &["update-index", "--refresh"]);
        set_to_tick(&dir.path().join(".git/index"));
        fs::write(&file, "two").expect("write a file");
        set_to_tick(&file);

        let edited = tree_of(&tree);

        assert!(edited.is_some());
        assert_ne!(edited, Some(tree.head_tree().expect("read the tree")));
    }

    #[test]
    fn an_intent_to_add_file_changes_the_content() {
        let (dir, tree) = tracked_file();

        fs::write(dir.path().join("new.rs"), "").expect("write a file");
        git(&tree, &["add", "-N", "new.rs"]);

        assert!(tree_of(&tree).is_some());
    }

    #[test]
    fn a_mode_change_changes_the_content() {
        let (_dir, tree) = tracked_file();

        git(&tree, &["update-index", "--chmod=+x", "a.rs"]);

        assert!(tree_of(&tree).is_some());
    }

    #[test]
    fn reading_the_content_leaves_the_index_and_the_objects_alone() {
        let (dir, tree) = tracked_file();

        fs::write(dir.path().join("a.rs"), "two").expect("write a file");
        fs::write(dir.path().join("b.rs"), "new").expect("write a file");
        git(&tree, &["add", "-N", "b.rs"]);

        let index = fs::read(dir.path().join(".git/index")).expect("read the index");
        let counted = object_count(&tree);

        assert!(tree_of(&tree).is_some());
        assert_eq!(
            fs::read(dir.path().join(".git/index")).expect("read the index"),
            index
        );
        assert_eq!(object_count(&tree), counted);
    }

    #[test]
    fn a_repository_without_commits_or_with_submodules_has_no_content() {
        let (dir, tree) = initialised();

        assert_eq!(tree.content_with(None).expect("read"), None);

        fs::write(dir.path().join("a.rs"), "").expect("write a file");
        commit(&tree, "first");

        assert!(tree.content_with(None).expect("read").is_some());

        fs::write(dir.path().join(".gitmodules"), "").expect("write a file");

        assert_eq!(tree.content_with(None).expect("read"), None);
    }

    #[test]
    fn only_the_default_index_gives_a_content() {
        let (dir, tree) = tracked_file();
        let default = dir.path().join(".git/index");
        let other = dir.path().join("other-index");
        let content = |index: Option<&Path>| {
            tree.content_with(index.map(Path::as_os_str))
                .expect("read the content")
        };

        fs::copy(&default, &other).expect("copy the index");

        assert!(content(None).is_some());
        assert!(content(Some(&default)).is_some());
        assert!(content(Some(Path::new(".git/index"))).is_some());
        assert_eq!(content(Some(&other)), None);
        assert_eq!(content(Some(Path::new("other-index"))), None);
    }

    #[test]
    fn a_linked_worktree_has_its_own_index_and_leaves_the_main_objects_alone() {
        let (dir, main) = tracked_file();

        git(&main, &["worktree", "add", "--quiet", "linked"]);

        let linked = WorkingTree {
            root: dir.path().join("linked"),
        };
        let index = dir.path().join(".git/worktrees/linked/index");
        let counted = object_count(&main);

        fs::write(linked.root().join("a.rs"), "two").expect("write a file");

        assert!(tree_of(&linked).is_some());
        assert!(
            linked
                .content_with(Some(index.as_os_str()))
                .expect("read the content")
                .is_some()
        );
        assert_eq!(object_count(&main), counted);
    }
}
