//! The guard that runs inside the sandbox when a run inherits a workspace base.

mod build_script;
mod dep_info;
#[cfg(test)]
mod fixture;
mod normalize;
mod precondition;
mod record;
mod report;
mod stamp;
mod state;
mod verify;

pub(crate) use precondition::precondition;
pub(crate) use record::record;
pub(crate) use report::{REPORT_PREFIX, report};
pub(crate) use stamp::stamp;
pub(crate) use verify::verify;

const BASE_NONE_HINT: &str = "with crane-cargo, --base none runs without a workspace base";
