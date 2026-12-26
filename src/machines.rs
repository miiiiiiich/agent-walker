//! The person's other machines, added by the name they type after `ssh`.
//!
//! Each is read over their own ssh: this program is sent there, reads that
//! machine's logs and answers with a record of single calls, so the numbers
//! are worked out here from every machine's calls at once. Totals cannot be
//! merged: a session carried from one machine to another would count twice,
//! and a median of two medians is not one.

mod download;
mod export;
mod fetch;
mod name;
mod platform;
mod program;
mod record;
mod ssh;
mod store;
#[cfg(test)]
mod tests;

pub(crate) use export::export;
pub(crate) use fetch::{Fetcher, Login, Stage};
pub(crate) use name::Name;
pub(crate) use record::{Folder, Record, WINDOW_DAYS};
pub(crate) use ssh::{Failure, Running};
pub(crate) use store::Store;
