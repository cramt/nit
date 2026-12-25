//! Reading the review's code for the page and the agent: the navigator (definitions, references,
//! outlines, what a change can break), token diffs, patches and package lookups, over `nit-core`
//! and the project's language server.

pub mod kept;
pub mod navigate;
pub mod packages;
pub mod patch;
pub mod pixeldiff;
pub mod rating;
pub mod resolve;
pub mod source;
pub mod tokendiff;
