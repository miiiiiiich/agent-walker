pub(crate) mod agy;
pub(crate) mod claude;
pub(crate) mod codex;
pub(crate) mod copilot;
pub(crate) mod grok;
pub(crate) mod opencode;

mod cache;
mod events;
mod ident;
mod json;
mod merge;
mod project;
mod read;
mod store;
mod walk;

use std::borrow::Cow;
use std::path::Path;

pub(crate) use cache::{parse_files_cached, sweep_cache_dir};
pub(crate) use events::{
    FileEvents, KeyedCreditSample, KeyedDurationEvent, KeyedEffortEvent, KeyedInterruptEvent,
    KeyedModeEvent, KeyedPaceEvent, KeyedPermissionEvent, KeyedRateLimitSample, KeyedToolEvent,
    KeyedUsageEvent,
};
pub(crate) use merge::merge_into;
pub(crate) use project::project_from_cwd;
pub(crate) use walk::{list_files, list_files_matching};

/// What an event with no id of its own is keyed by, with its line. The name
/// alone: it carries the session's or thread's id, so a log copied to another
/// folder or machine keys the same, and no path travels with a record.
pub(crate) fn log_name(path: &Path) -> Cow<'_, str> {
    path.file_name().unwrap_or_default().to_string_lossy()
}
