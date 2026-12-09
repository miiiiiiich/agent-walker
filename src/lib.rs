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
    clippy::pub_use,
    clippy::useless_attribute,
    reason = "The binaries import the entry point from here. useless_attribute: clippy does not list pub_use among the lints a use item may carry."
)]
pub use app::{Args, run};
