//! The git repository of the working directory.

mod content;
#[cfg(test)]
mod fixture;
mod tree;

pub(crate) use content::Content;
pub(crate) use tree::{Commit, FlakeDir, WorkingTree, seen_by_build};
