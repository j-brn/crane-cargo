//! Cargo's argument list: how a call's flags are sorted and which ones decide
//! what the sandbox runs.

mod flag;
mod llvm_cov;
mod parsed;
mod run;
mod selection;
mod test_rewrite;

pub(crate) use flag::Rejected;
pub(crate) use parsed::Parsed;
