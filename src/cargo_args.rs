//! Cargo's argument list: how a call's flags are sorted and which ones decide
//! what the sandbox runs.

mod flag;
mod parsed;
mod selection;

pub(crate) use flag::Rejected;
pub(crate) use parsed::Parsed;
