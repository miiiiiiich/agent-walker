mod collect;
mod config;
mod report;

use std::fs;
use std::io::{self, BufWriter};

use anyhow::{Context as _, Result};

use crate::codename::for_summary;
use crate::format::write_json;
use crate::printed;
use crate::session_view;
use crate::share::{ShareCard, profile_badge_markdown, render_png};
use crate::summary_view;
use crate::ui;

#[expect(
    clippy::pub_use,
    clippy::useless_attribute,
    reason = "lib.rs hands Args to the binaries, so it is public here too. useless_attribute: clippy does not list pub_use among the lints a use item may carry."
)]
pub use config::Args;
use config::Command;
pub(crate) use config::{ANALYSIS_WINDOW_DAYS, Config};

pub(crate) use report::load_report;
use report::{load_collections, load_report_with_collections};

pub fn run(args: &Args) -> Result<()> {
    let config = Config::from_args(args)?;

    if let Some(path) = &args.share {
        let report = load_report(&config)?;
        let card = ShareCard::from_summary(&report.combined);
        let png = render_png(&card)?;
        fs::write(path, png).with_context(|| format!("write share card to {}", path.display()))?;
        printed::print_text(&format!("{}\n", card.caption()))?;
        return printed::eprint_text(&format!("\nwrote {}\n", path.display()));
    }

    if let Some(Command::Summary(summary)) = &args.command {
        let report = load_report(&config)?;
        return summary_view::run(summary, &report);
    }

    if matches!(&args.command, Some(Command::Badge)) {
        let report = load_report(&config)?;
        let codename = for_summary(&report.combined);
        let line = profile_badge_markdown(&codename)?;
        return printed::print_text(&format!("{line}\n"));
    }

    if let Some(Command::Session(session)) = &args.command {
        let (now, collections) = load_collections(&config, ANALYSIS_WINDOW_DAYS)?;
        return session_view::run(
            session,
            &collections,
            now,
            ANALYSIS_WINDOW_DAYS,
            config.local_offset,
        );
    }

    if args.json {
        let (report, collections) = load_report_with_collections(&config, args.days)?;
        let stdout = io::stdout();
        return write_json(
            &mut BufWriter::new(stdout.lock()),
            &report,
            &collections,
            config.local_offset,
        );
    }

    if let Some(width) = args.render {
        let report = load_report(&config)?;
        for tab_index in 0..=report.providers.len().saturating_add(1) {
            let height = if tab_index > report.providers.len() {
                68
            } else {
                44
            };
            let tab = ui::render_report_tab(&config, &report, width.max(40), height, tab_index)?;
            printed::print_text(&format!("{tab}\n"))?;
        }
        return Ok(());
    }

    ui::run(config)
}
