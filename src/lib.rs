mod analyzer;
mod app;
mod codename;
mod collector;
mod cost;
mod demo;
mod format;
mod model;
mod owned_file;
mod paths;
mod printed;
mod session_view;
mod share;
mod summary_view;
mod timestamp;
mod ui;

#[expect(
    clippy::useless_attribute,
    reason = "Clippy does not count pub_use among the lints a use item may carry."
)]
#[expect(
    clippy::pub_use,
    reason = "The binaries are the only consumers; expose just the entry point."
)]
pub use app::{Args, run};
