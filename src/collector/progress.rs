use std::sync::atomic::{AtomicU64, Ordering};

pub(super) static LOGS: Progress = Progress::new();

/// How much of the logs has been read, in bytes. What the cache holds is not
/// read and not counted.
#[derive(Debug)]
pub(super) struct Progress {
    read: AtomicU64,
    found: AtomicU64,
}

impl Progress {
    pub(super) const fn new() -> Self {
        Self {
            read: AtomicU64::new(0),
            found: AtomicU64::new(0),
        }
    }

    /// Before any of it is read.
    pub(super) fn add_found(&self, bytes: u64) {
        self.found.fetch_add(bytes, Ordering::Relaxed);
    }

    pub(super) fn add_read(&self, bytes: u64) {
        self.read.fetch_add(bytes, Ordering::Release);
    }

    /// What was read, then what was found: never more of the first.
    pub(super) fn so_far(&self) -> (u64, u64) {
        let read = self.read.load(Ordering::Acquire);
        (read, self.found.load(Ordering::Relaxed))
    }
}

pub(crate) fn logs_read() -> (u64, u64) {
    LOGS.so_far()
}
