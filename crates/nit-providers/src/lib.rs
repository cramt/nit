//! Where pull requests live, behind a trait: a forge ([`Forge`]). An adapter turns one outside
//! system into nit's plain types and never widens them. Coding agents are in `nit-agents`, language servers in `nit-lsp`.

mod forge;

pub use forge::{
    Check, CheckState, Forge, ForgeAccount, ForgeError, PostFailure, PostResult, PullRequest,
    RepoRef, Review, ReviewComment, ReviewEvent, Side, Thread, ThreadComment, ThreadId,
    ThreadSubject,
};
