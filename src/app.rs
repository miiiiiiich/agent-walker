mod collect;
mod config;
mod report;

use std::fs;
use std::io::{self, BufWriter};

use anyhow::{Context as _, Result};
use time::UtcOffset;

use crate::codename::for_summary;
use crate::format::write_json;
use crate::paths;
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
pub(crate) use config::{ANALYSIS_WINDOW_DAYS, Config};
use config::{
    Command, default_agy_dir, default_claude_dir, default_codex_dir, default_opencode_dir,
    demo_enabled,
};

pub(crate) use report::{load_report, load_report_without_refresh};
use report::{load_report_with_collections, load_session_collections};

pub fn run(args: &Args) -> Result<()> {
    // Must be read before any worker threads exist; `time` refuses to probe
    // the environment for the local offset once the process is multithreaded.
    let local_offset = UtcOffset::current_local_offset().unwrap_or(UtcOffset::UTC);
    let config = Config {
        demo: demo_enabled(),
        claude_dir: default_claude_dir()?,
        codex_dir: default_codex_dir()?,
        agy_dir: default_agy_dir().ok(),
        copilot_dir: paths::copilot_home().ok(),
        grok_dir: paths::grok_home().ok(),
        opencode_dir: default_opencode_dir().ok(),
        use_cache: !args.no_cache,
        local_offset,
    };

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
        return summary_view::run(summary, &report, config.local_offset);
    }

    if matches!(&args.command, Some(Command::Badge)) {
        // The codename reads token volume and hours, never prices, so the
        // badge skips the price refresh (a network fetch) the others wait for.
        let report = load_report_without_refresh(&config)?;
        let codename = for_summary(&report.combined);
        let line = profile_badge_markdown(&codename)?;
        return printed::print_text(&format!("{line}\n"));
    }

    if let Some(Command::Session(session)) = &args.command {
        let (now, collections) = load_session_collections(&config)?;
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
        for tab_index in 0..=report.providers.len() {
            let tab = ui::render_report_tab(&config, &report, width.max(40), 44, tab_index)?;
            printed::print_text(&format!("{tab}\n"))?;
        }
        return Ok(());
    }

    ui::run(config)
}
