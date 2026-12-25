//! The page's `Prefs`: a view of config.toml (`conf.rs`), where each one is a key.

use crate::conf::{self, ConfigFile};
use crate::types::Prefs;

/// The preferences now, from config.toml over the defaults.
#[must_use]
pub fn now() -> Prefs {
    conf::prefs(&ConfigFile::shared().get().config)
}
