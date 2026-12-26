use std::path::PathBuf;
use std::time::{Duration as StdDuration, Instant, SystemTime};

use anyhow::Result;
use rayon::prelude::*;
use time::OffsetDateTime;

use super::collect::Elsewhere;
use super::waiting::waiting_for_numbers;
use super::{ANALYSIS_WINDOW_DAYS, Config, machines};
use crate::analyzer::summarize;
use crate::collector::{agy, sweep_cache_dir};
use crate::cost::spawn_pricing_refresh;
use crate::demo::demo_collections;
use crate::model::{ActiveTimeSummary, AppSummary, Collection, ContextSummary, Machine, Summary};
use crate::timestamp::now_local;

/// What the numbers are still waiting for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Awaited {
    Logs,
    Prices,
}

pub(super) struct Loaded {
    pub(super) now: OffsetDateTime,
    pub(super) collections: Vec<Collection>,
    pub(super) machines: Vec<Machine>,
}

pub(crate) fn load_report(config: &Config) -> Result<AppSummary> {
    Ok(load_report_with_collections(config, ANALYSIS_WINDOW_DAYS, &|_| {})?.0)
}

/// `load_report` for someone who has nothing else on screen yet.
pub(crate) fn load_first_report(config: &Config) -> Result<AppSummary> {
    let load =
        |now: &dyn Fn(Awaited)| load_report_with_collections(config, ANALYSIS_WINDOW_DAYS, now);
    Ok(waiting_for_numbers(load)?.0)
}

/// Fill in the Total-tab fields that are sums over the provider summaries
/// rather than re-derivations from the combined collection. Cache reuse is
/// one: the expiry threshold differs per provider, so the combined
/// collection cannot classify calls itself. Working time is another: only
/// providers with turn durations may contribute tokens to the rate.
fn finish_combined(mut combined: Summary, providers: &[Summary]) -> Summary {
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

pub(super) fn load_report_with_collections(
    config: &Config,
    days: u16,
    now_awaiting: &dyn Fn(Awaited),
) -> Result<(AppSummary, Vec<Collection>)> {
    let started = Instant::now();
    let Loaded {
        now,
        collections,
        machines,
    } = load_collections(config, days, now_awaiting)?;
    let root = if config.sources.is_none() {
        "demo data"
    } else {
        "combined local agent logs"
    };
    // The per-provider summaries and the combined one are independent, and
    // together they are the only work left once every collector is back.
    let (mut providers, combined) = rayon::join(
        || {
            collections
                .par_iter()
                .map(|collection| summarize(collection, now, days, config.local_offset))
                .collect::<Vec<_>>()
        },
        || {
            summarize(
                &Collection::combined(PathBuf::from(root), &collections),
                now,
                days,
                config.local_offset,
            )
        },
    );
    let combined = finish_combined(combined, &providers);
    providers.retain(provider_has_data);
    sort_providers_by_usage(&mut providers);

    Ok((
        AppSummary {
            generated_at: now,
            period_days: days,
            load_duration_ms: if config.sources.is_none() {
                0
            } else {
                u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX)
            },
            combined,
            providers,
            machines,
        },
        collections,
    ))
}

pub(super) fn load_collections(
    config: &Config,
    days: u16,
    now_awaiting: &dyn Fn(Awaited),
) -> Result<Loaded> {
    let pricing_refresh = config.refresh_prices.then(spawn_pricing_refresh);
    let now = now_local(config.local_offset);
    let (machines, elsewhere) = if config.sources.is_some() {
        machines::kept()
    } else {
        (Vec::new(), Elsewhere::default())
    };
    let mut collections = if let Some(sources) = &config.sources {
        let mtime_floor = SystemTime::now().checked_sub(StdDuration::from_secs(
            history_days(days).saturating_mul(86_400),
        ));

        if config.use_cache {
            sweep_cache_dir();
        }
        sources.collect_all(
            mtime_floor,
            config.use_cache,
            config.local_offset,
            elsewhere,
        )?
    } else {
        demo_collections(now, days)
    };
    // Every summary, including a single session, must price against the same snapshot.
    if let Some(refresh) = pricing_refresh {
        if !refresh.is_finished() {
            now_awaiting(Awaited::Prices);
        }
        _ = refresh.join();
    }
    for collection in &mut collections {
        agy::resolve_models(collection);
    }
    Ok(Loaded {
        now,
        collections,
        machines,
    })
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use time::macros::date;

    use super::*;
    use crate::model::{
        CostTally, ModelDailyStat, ModesSummary, Orchestration, Provider, ScanStats, TokenUsage,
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
            recent_hourly: BTreeMap::new(),
            weeks: Default::default(),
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
