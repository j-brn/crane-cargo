//! The guard that runs inside the sandbox when a run inherits a workspace base.

mod build_script;
mod dep_info;
mod record;
mod stamp;
mod state;
mod verify;

use std::path::{Component, Path, PathBuf};

pub(crate) use record::record;
pub(crate) use stamp::{precondition, stamp};
pub(crate) use verify::verify;

fn normalize(base: &Path, path: &Path) -> PathBuf {
    let mut out = PathBuf::new();

    for component in base.join(path).components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relative_paths_join_onto_the_base() {
        assert_eq!(
            normalize(Path::new("/a/b"), Path::new("c/./d")),
            Path::new("/a/b/c/d")
        );
    }

    #[test]
    fn parent_components_pop_and_stop_at_the_root() {
        assert_eq!(
            normalize(Path::new("/a/b"), Path::new("../../../x")),
            Path::new("/x")
        );
        assert_eq!(
            normalize(Path::new("/a"), Path::new("/p/q/../r")),
            Path::new("/p/r")
        );
    }
}
