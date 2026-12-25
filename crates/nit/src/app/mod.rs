//! nit looking after itself from the command line: its help, its updates and its removal. Its
//! state (store, settings, keychain, licence) is `nit-app`.

pub mod changes;
pub mod help;
pub mod hosts;
pub mod pull_link;
pub mod selfcmd;

/// nit's version, the same as `package.json`'s.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
