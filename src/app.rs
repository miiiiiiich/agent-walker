mod collect;
mod config;
mod machines;
mod report;
mod waiting;

use std::fs;
use std::io::{self, BufWriter};

use anyhow::{Context as _, Result};
use time::UtcOffset;

use crate::codename::for_summary;
use crate::format::write_json;
use crate::machines::export;
use crate::model::{AppSummary, Collection};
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

use report::{load_collections, load_report_with_collections};
pub(crate) use report::{load_first_report, load_report};
use waiting::waiting_for_numbers;

pub fn run(args: &Args) -> Result<()> {
    if let Some(Command::Export { utc_offset }) = args.command {
        return export(UtcOffset::from_whole_seconds(utc_offset)?);
    }

    let config = Config::from_args(args)?;

    if let Some(path) = &args.share {
        let (report, _) = printed_report(&config, ANALYSIS_WINDOW_DAYS)?;
        let card = ShareCard::from_summary(&report.combined);
        let png = render_png(&card)?;
        fs::write(path, png).with_context(|| format!("write share card to {}", path.display()))?;
        printed::print_text(&format!("{}\n", card.caption()))?;
        return printed::eprint_text(&format!("\nwrote {}\n", path.display()));
    }

    if let Some(Command::Summary(summary)) = &args.command {
        let (report, _) = printed_report(&config, ANALYSIS_WINDOW_DAYS)?;
        return summary_view::run(summary, &report);
    }

    if matches!(&args.command, Some(Command::Badge)) {
        let (report, _) = printed_report(&config, ANALYSIS_WINDOW_DAYS)?;
        let codename = for_summary(&report.combined);
        let line = profile_badge_markdown(&codename)?;
        return printed::print_text(&format!("{line}\n"));
    }

    if let Some(Command::Add { name }) = &args.command {
        return machines::add(name, config.local_offset);
    }

    if let Some(Command::Remove { name }) = &args.command {
        return machines::remove(name);
    }

    if let Some(Command::Session(session)) = &args.command {
        let loaded =
            waiting_for_numbers(|now| load_collections(&config, ANALYSIS_WINDOW_DAYS, now))?;
        printed::eprint_text(&machines::missing(&loaded.machines, ANALYSIS_WINDOW_DAYS))?;
        return session_view::run(
            session,
            &loaded.collections,
            loaded.now,
            ANALYSIS_WINDOW_DAYS,
            config.local_offset,
        );
    }

    if args.json {
        let (report, collections) = printed_report(&config, args.days)?;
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

fn printed_report(config: &Config, days: u16) -> Result<(AppSummary, Vec<Collection>)> {
    let loaded = waiting_for_numbers(|now| load_report_with_collections(config, days, now))?;
    printed::eprint_text(&machines::missing(&loaded.0.machines, days))?;
    Ok(loaded)
}
