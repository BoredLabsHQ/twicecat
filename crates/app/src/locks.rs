use std::sync::{LockResult, PoisonError};

/// The value of a lock, also after a thread panicked while it held it.
pub(crate) fn unpoisoned<T>(result: LockResult<T>) -> T {
    result.unwrap_or_else(PoisonError::into_inner)
}
