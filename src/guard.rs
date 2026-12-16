//! The guard that runs inside the sandbox when a run inherits a workspace base.

mod build_script;
mod dep_info;
#[cfg(test)]
mod fixture;
mod normalize;
mod precondition;
mod record;
mod stamp;
mod state;
mod verify;

pub(crate) use precondition::precondition;
pub(crate) use record::record;
pub(crate) use stamp::stamp;
pub(crate) use verify::verify;
