//! Locks, as nit takes them.

use std::sync::{Mutex, MutexGuard, PoisonError};

/// The lock, even after a panic while it was held: what nit keeps behind one (maps, counters,
/// the last thing seen) is still sound, and one failed request must not fail every later one.
pub fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}
