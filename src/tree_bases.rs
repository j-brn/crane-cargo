//! The tree bases: the base each content of the working tree gave, which tells
//! what the base at a later commit is.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::derivation::Derivation;
use crate::recorded_base::BaseKind;
use crate::working_tree::{Commit, Content};

const LIMIT: usize = 256;

/// The working tree's own base of `content`, for the flake in `flake_dir`,
/// relative to the root.
#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TreeBase {
    pub(crate) content: Content,
    pub(crate) flake_dir: PathBuf,
    pub(crate) kind: BaseKind,
    pub(crate) profile: String,
    pub(crate) derivation: Derivation,
}

/// The kept tree bases, newest first, one per content, flake directory, base
/// kind and profile.
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(transparent)]
pub(crate) struct TreeBases(Vec<TreeBase>);

impl TreeBases {
    /// Puts `base` in front and drops the oldest beyond the limit.
    pub(crate) fn keep(&mut self, base: TreeBase) {
        self.0.retain(|stored| {
            stored.content != base.content
                || !stored.is_for(&base.flake_dir, base.kind, &base.profile)
        });
        self.0.insert(0, base);
        self.0.truncate(LIMIT);
    }

    /// The tree base kept for what the commit `head` with the tree
    /// `head_tree` holds. The base at `head` is expected to be it, which the
    /// caller has to check.
    pub(crate) fn at(
        &self,
        flake_dir: &Path,
        kind: BaseKind,
        profile: &str,
        head: &Commit,
        head_tree: &str,
    ) -> Option<&Derivation> {
        self.0
            .iter()
            .find(|base| {
                base.is_for(flake_dir, kind, profile) && base.content.is_content_of(head, head_tree)
            })
            .map(|base| &base.derivation)
    }
}

impl TreeBase {
    fn is_for(&self, flake_dir: &Path, kind: BaseKind, profile: &str) -> bool {
        self.flake_dir == flake_dir && self.kind == kind && self.profile == profile
    }
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use serde_json::json;

    use super::{LIMIT, TreeBase, TreeBases};
    use crate::derivation::Derivation;
    use crate::recorded_base::BaseKind;
    use crate::working_tree::{Commit, Content};

    fn content(head: char, tree: Option<usize>) -> Content {
        serde_json::from_value(json!({
            "head": head.to_string().repeat(40),
            "tree": tree.map(|number| format!("{number:040}")),
        }))
        .expect("a content")
    }

    fn derivation(digit: char) -> Derivation {
        Derivation::repeating(digit, "x-test-build-0.1.0")
    }

    fn keep(bases: &mut TreeBases, content: Content, digit: char) {
        bases.keep(TreeBase {
            content,
            flake_dir: PathBuf::new(),
            kind: BaseKind::TestBuild,
            profile: "dev".into(),
            derivation: derivation(digit),
        });
    }

    // `HEAD` is commit 1 with tree 9.
    fn at_head<'a>(bases: &'a TreeBases, kind: BaseKind, profile: &str) -> Option<&'a Derivation> {
        let head_tree = format!("{:040}", 9);

        bases.at(
            Path::new(""),
            kind,
            profile,
            &Commit::repeating('1'),
            &head_tree,
        )
    }

    #[test]
    fn the_tree_base_at_head_is_that_of_its_clean_tree_or_of_its_tree() {
        let mut bases = TreeBases::default();

        keep(&mut bases, content('2', None), 'a');
        keep(&mut bases, content('2', Some(8)), 'b');

        assert_eq!(at_head(&bases, BaseKind::TestBuild, "dev"), None);

        keep(&mut bases, content('2', Some(9)), 'c');

        assert_eq!(
            at_head(&bases, BaseKind::TestBuild, "dev"),
            Some(&derivation('c'))
        );
        assert_eq!(at_head(&bases, BaseKind::Clippy, "dev"), None);
        assert_eq!(at_head(&bases, BaseKind::TestBuild, "release"), None);

        keep(&mut bases, content('1', None), 'd');

        assert_eq!(
            at_head(&bases, BaseKind::TestBuild, "dev"),
            Some(&derivation('d'))
        );
    }

    #[test]
    fn one_base_is_kept_per_content_and_the_oldest_beyond_the_limit_is_dropped() {
        let mut bases = TreeBases::default();

        keep(&mut bases, content('1', None), 'a');
        keep(&mut bases, content('1', None), 'b');

        assert_eq!(bases.0.len(), 1);

        for number in 100..99 + LIMIT {
            keep(&mut bases, content('1', Some(number)), 'c');
        }

        assert_eq!(bases.0.len(), LIMIT);
        assert_eq!(
            at_head(&bases, BaseKind::TestBuild, "dev"),
            Some(&derivation('b'))
        );

        keep(&mut bases, content('1', Some(1)), 'c');

        assert_eq!(bases.0.len(), LIMIT);
        assert_eq!(at_head(&bases, BaseKind::TestBuild, "dev"), None);
    }
}
