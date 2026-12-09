mod config;

use std::fs;
use std::io::{self, BufWriter};
use std::path::PathBuf;
use std::thread::{self, JoinHandle};
use std::time::{Duration as StdDuration, Instant, SystemTime};

use anyhow::{Context as _, Result, anyhow};
use rayon::prelude::*;
use time::UtcOffset;

use crate::analyzer::summarize;
use crate::codename::for_summary;
use crate::collector::{agy, claude, codex, copilot, grok, opencode, sweep_cache_dir};
use crate::cost::spawn_pricing_refresh;
use crate::demo::demo_report_with_collections;
use crate::format::write_json;
use crate::model::{ActiveTimeSummary, AppSummary, Collection, ContextSummary, Summary};
use crate::paths;
use crate::printed;
use crate::session_view;
use crate::share::{ShareCard, profile_badge_markdown, render_png};
use crate::summary_view;
use crate::timestamp::now_local;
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
        let (report, _) = load_report_inner(&config, ANALYSIS_WINDOW_DAYS, None)?;
        let codename = for_summary(&report.combined);
        let line = profile_badge_markdown(&codename)?;
        return printed::print_text(&format!("{line}\n"));
    }

    if let Some(Command::Session(session)) = &args.command {
        let (report, collections) = load_report_with_collections(&config, ANALYSIS_WINDOW_DAYS)?;
        return session_view::run(
            session,
            &collections,
            report.generated_at,
            ANALYSIS_WINDOW_DAYS,
            config.local_offset,
        );
    }

    if args.json {
        let (mut report, collections) = load_report_with_collections(&config, args.days)?;
        finish_providers(&mut report);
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

pub fn load_report(config: &Config) -> Result<AppSummary> {
    let result = load_report_with_collections(config, ANALYSIS_WINDOW_DAYS);
    result.map(|(mut report, _)| {
        finish_providers(&mut report);
        report
    })
}

fn finish_providers(report: &mut AppSummary) {
    report.providers.retain(provider_has_data);
    sort_providers_by_usage(&mut report.providers);
}

fn load_report_with_collections(
    config: &Config,
    days: u16,
) -> Result<(AppSummary, Vec<Collection>)> {
    // CONTEXT uses prices during aggregation, so collection overlaps refresh
    // but every summary waits for the same completed pricing refresh.
    let pricing_refresh = spawn_pricing_refresh();
    load_report_inner(config, days, Some(pricing_refresh))
}

fn collect_all(config: &Config, mtime_floor: Option<SystemTime>) -> Result<Vec<Collection>> {
    let (codex_result, agy_result, opencode_result, copilot_result, grok_result, claude_collection) =
        thread::scope(|scope| {
            let codex_handle = scope.spawn(|| {
                codex::collect(
                    &config.codex_dir,
                    mtime_floor,
                    config.use_cache,
                    config.local_offset,
                )
            });
            let agy_handle = scope.spawn(|| {
                config.agy_dir.as_ref().map(|dir| {
                    agy::collect(dir, mtime_floor, config.use_cache, config.local_offset)
                })
            });
            let opencode_handle = scope.spawn(|| {
                config.opencode_dir.as_ref().map(|dir| {
                    opencode::collect(dir, mtime_floor, config.use_cache, config.local_offset)
                })
            });
            let copilot_handle = scope.spawn(|| {
                config.copilot_dir.as_ref().map(|dir| {
                    copilot::collect(dir, mtime_floor, config.use_cache, config.local_offset)
                })
            });
            let grok_handle = scope.spawn(|| {
                config.grok_dir.as_ref().map(|dir| {
                    grok::collect(dir, mtime_floor, config.use_cache, config.local_offset)
                })
            });
            let claude_collection = claude::collect(
                &config.claude_dir,
                mtime_floor,
                config.use_cache,
                config.local_offset,
            );
            (
                codex_handle.join(),
                agy_handle.join(),
                opencode_handle.join(),
                copilot_handle.join(),
                grok_handle.join(),
                claude_collection,
            )
        });

    let mut collections = vec![claude_collection, joined(codex_result, "Codex")?];
    if let Some(agy) = joined(agy_result, "Antigravity")? {
        collections.push(agy);
    }
    if let Some(oc) = joined(opencode_result, "OpenCode")? {
        collections.push(oc);
    }
    if let Some(cp) = joined(copilot_result, "Copilot")? {
        collections.push(cp);
    }
    if let Some(gk) = joined(grok_result, "Grok")? {
        collections.push(gk);
    }
    Ok(collections)
}

#[expect(
    clippy::map_err_ignore,
    reason = "The panic hook already printed the payload; the error names the worker that died."
)]
fn joined<T>(result: thread::Result<T>, worker: &str) -> Result<T> {
    result.map_err(|_| anyhow!("{worker} collector thread panicked"))
}

/// Fill in the Total-tab fields that are sums over the provider summaries
/// rather than re-derivations from the combined collection. Cache reuse is
/// one: the expiry threshold differs per provider, so the combined
/// collection cannot classify calls itself. Working time is another: only
/// providers with turn durations may contribute tokens to the rate.
pub(crate) fn finish_combined(mut combined: Summary, providers: &[Summary]) -> Summary {
    combined.context = ContextSummary::merged(
        providers
            .iter()
            .filter_map(|summary| summary.context.as_ref()),
    );
    // Working time is likewise a provider sum: the combined collection
    // would divide every provider's tokens by only the providers that
    // record turn durations.
    combined.active_time = ActiveTimeSummary::merged(
        providers
            .iter()
            .filter_map(|summary| summary.active_time.as_ref()),
    );
    combined
}

fn provider_has_data(summary: &Summary) -> bool {
    summary.total_usage.token_volume() > 0
        || summary.sessions > 0
        || !summary.tools.is_empty()
        || summary.completion_duration.is_some()
        || summary.interrupted > 0
        || summary
            .context
            .as_ref()
            .is_some_and(|context| context.context_tokens > 0)
        || summary.credits.is_some()
}

fn sort_providers_by_usage(providers: &mut [Summary]) {
    providers.sort_by(|left, right| {
        right
            .total_usage
            .token_volume()
            .cmp(&left.total_usage.token_volume())
            .then_with(|| left.provider.label().cmp(right.provider.label()))
    });
}

fn history_days(days: u16) -> u64 {
    u64::from(days).saturating_mul(2).saturating_add(1)
}

fn load_report_inner(
    config: &Config,
    days: u16,
    pricing_refresh: Option<JoinHandle<()>>,
) -> Result<(AppSummary, Vec<Collection>)> {
    let join_pricing = || {
        if let Some(refresh) = pricing_refresh {
            // A panicked price refresh must not fail the report.
            _ = refresh.join();
        }
    };
    if config.demo {
        join_pricing();
        return Ok(demo_report_with_collections(config, days));
    }

    let started = Instant::now();
    let now = now_local(config.local_offset);

    let mtime_floor = SystemTime::now().checked_sub(StdDuration::from_secs(
        history_days(days).saturating_mul(86_400),
    ));

    if config.use_cache {
        sweep_cache_dir();
    }
    let collections = collect_all(config, mtime_floor)?;
    // Join the pricing refresh so every summary below prices the same way.
    join_pricing();

    // The per-provider summaries and the combined one are independent, and
    // together they are the only work left once every collector is back.
    let (providers, combined) = rayon::join(
        || {
            collections
                .par_iter()
                .map(|collection| summarize(collection, now, days, config.local_offset))
                .collect::<Vec<_>>()
        },
        || {
            summarize(
                &Collection::combined(PathBuf::from("combined local agent logs"), &collections),
                now,
                days,
                config.local_offset,
            )
        },
    );
    let combined = finish_combined(combined, &providers);

    Ok((
        AppSummary {
            generated_at: now,
            period_days: days,
            load_duration_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
            combined,
            providers,
        },
        collections,
    ))
}

#[cfg(test)]
mod tests {
    use time::macros::date;

    use super::*;
    use crate::model::{
        CostTally, ModelDailyStat, ModesSummary, Orchestration, Provider, ScanStats, Summary,
        TokenUsage,
    };

    fn provider_summary(provider: Provider, model: &str, volume: u64) -> Summary {
        let usage = TokenUsage {
            input_tokens: volume,
            ..TokenUsage::default()
        };
        Summary {
            provider,
            period_days: 30,
            period_start: date!(2026 - 05 - 14),
            period_end: date!(2026 - 06 - 12),
            root: PathBuf::new(),
            scan_stats: ScanStats::default(),
            total_usage: usage.clone(),
            recent_window_volume: usage.token_volume(),
            recent_window_active_days: 1,
            daily: Vec::new(),
            daily_sessions: Vec::new(),
            model_daily: vec![ModelDailyStat {
                date: date!(2026 - 06 - 12),
                model: model.to_owned(),
                usage,
                estimated: CostTally::default(),
            }],
            models: Vec::new(),
            agents: Vec::new(),
            skills: Vec::new(),
            limits: None,
            credits: None,
            modes: ModesSummary::default(),
            tools: Vec::new(),
            projects: Vec::new(),
            sessions: 0,
            active_days: 0,
            previous_total_volume: 0,
            longest_streak_days: 0,
            current_streak_days: 0,
            most_active_day: None,
            hourly_usage: [0; 24],
            busiest_hour: None,
            favorite_model: None,
            longest_session: None,
            completion_duration: None,
            interrupted: 0,
            context: None,
            active_time: None,
            orchestration: Orchestration::default(),
        }
    }

    #[test]
    fn scan_history_tracks_the_requested_window() {
        assert_eq!(history_days(1), 3);
        assert_eq!(history_days(30), 61);
        assert_eq!(history_days(90), 181);
        assert_eq!(history_days(u16::MAX), 131_071);
    }

    #[test]
    fn providers_sort_most_used_first() {
        let mut providers = vec![
            provider_summary(Provider::Codex, "gpt-5.5", 1_000_000),
            provider_summary(Provider::Claude, "claude-opus-4-8", 9_000_000),
        ];

        sort_providers_by_usage(&mut providers);

        assert_eq!(providers[0].provider, Provider::Claude);
        assert_eq!(providers[1].provider, Provider::Codex);
        assert!(
            providers[0].total_usage.token_volume() >= providers[1].total_usage.token_volume(),
            "providers must be ordered by descending token volume"
        );
    }

    #[test]
    fn empty_provider_has_no_tab() {
        let empty = provider_summary(Provider::Codex, "gpt-5.5", 0);
        assert!(!provider_has_data(&empty));

        let used = provider_summary(Provider::Claude, "claude-opus-4-8", 1);
        assert!(provider_has_data(&used));

        let mut interrupted_only = provider_summary(Provider::Codex, "gpt-5.5", 0);
        interrupted_only.interrupted = 2;
        assert!(provider_has_data(&interrupted_only));

        let mut context_only = provider_summary(Provider::Codex, "gpt-5.5", 0);
        context_only.context = Some(ContextSummary {
            calls: 0,
            context_tokens: 3,
            ..ContextSummary::default()
        });
        assert!(provider_has_data(&context_only));
    }
}
