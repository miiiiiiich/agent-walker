use std::collections::BTreeMap;
use std::num::NonZeroU128;
use std::path::PathBuf;

use time::{Date, OffsetDateTime};

use crate::timestamp::elapsed;

use super::{Provider, ScanStats, TokenUsage};

/// Track unpriced volume separately so an unknown price never counts as $0.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(crate) struct CostTally {
    pub priced_usd: f64,
    pub unpriced_volume: u64,
}

impl CostTally {
    pub(crate) fn add(&mut self, other: &Self) {
        self.priced_usd += other.priced_usd;
        self.unpriced_volume = self.unpriced_volume.saturating_add(other.unpriced_volume);
    }

    pub(crate) const fn is_complete(&self) -> bool {
        self.unpriced_volume == 0
    }

    /// The priced sum. Models with no known price are left out: one new
    /// model would otherwise blank the whole total, and their volume stays in
    /// `unpriced_volume` for the caller to report. `None` only when there was
    /// usage and none of it could be priced, where a sum would read as $0.
    pub(crate) fn usd(&self) -> Option<f64> {
        (self.priced_usd > 0.0 || self.is_complete()).then_some(self.priced_usd)
    }
}

#[derive(Debug, Clone)]
pub(crate) struct DailyStat {
    pub date: Date,
    pub usage: TokenUsage,
}

#[derive(Debug, Clone)]
pub(crate) struct DailySessions {
    pub date: Date,
    pub sessions: usize,
}

#[derive(Debug, Clone)]
pub(crate) struct ModelDailyStat {
    pub date: Date,
    pub model: String,
    pub usage: TokenUsage,
    /// Priced event by event at aggregation: long-context rates switch per
    /// request, which a summed usage cannot show.
    pub estimated: CostTally,
}

#[derive(Debug, Clone)]
pub(crate) struct ModelStat {
    pub name: String,
    pub usage: TokenUsage,
    pub estimated: CostTally,
    pub events: usize,
}

#[derive(Debug, Clone)]
pub(crate) struct AgentStat {
    pub name: String,
    pub usage: TokenUsage,
    pub calls: usize,
}

#[derive(Debug, Clone)]
pub(crate) struct SkillStat {
    pub name: String,
    pub usage: TokenUsage,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum LimitDay {
    NoUse,
    NoSample,
    Measured(f64),
}

#[derive(Debug, Clone)]
pub(crate) struct LimitsHistory {
    pub days: Vec<(Date, LimitDay)>,
    pub peak: Option<(Date, f64)>,
}

#[derive(Debug, Clone)]
pub(crate) struct CreditsHistory {
    pub days: Vec<(Date, f64)>,
    pub total: f64,
    pub peak: Option<(Date, f64)>,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct ModesSummary {
    pub assistant_turns: usize,
    pub thinking_turns: usize,
    pub fast_turns: usize,
    pub efforts: Vec<(String, usize)>,
    pub permissions: Vec<(String, usize)>,
}

impl ModesSummary {
    pub(crate) const fn is_empty(&self) -> bool {
        self.assistant_turns == 0 && self.efforts.is_empty() && self.permissions.is_empty()
    }
}

#[derive(Debug, Clone)]
pub(crate) struct ToolStat {
    pub name: String,
    pub calls: usize,
}

#[derive(Debug, Clone)]
pub(crate) struct ProjectStat {
    pub path: String,
    pub name: String,
    pub usage: TokenUsage,
}

#[derive(Debug, Clone)]
pub(crate) struct SessionSpan {
    pub started_at: OffsetDateTime,
    pub ended_at: OffsetDateTime,
}

impl SessionSpan {
    pub(crate) fn duration_secs(&self) -> u64 {
        u64::try_from(elapsed(self.started_at, self.ended_at).whole_seconds()).unwrap_or(0)
    }
}

#[derive(Debug, Clone)]
pub(crate) struct DurationSummary {
    pub count: usize,
    pub p50_ms: u64,
    pub p90_ms: u64,
    pub p95_ms: u64,
    pub max_ms: u64,
    pub buckets: Vec<DurationBucket>,
}

impl DurationSummary {
    /// The buckets from 20 minutes up: the first three are shorter.
    #[must_use]
    pub(crate) fn long_turns(&self) -> usize {
        self.buckets
            .iter()
            .skip(3)
            .fold(0, |sum, bucket| sum.saturating_add(bucket.count))
    }
}

#[derive(Debug, Clone)]
pub(crate) struct DurationBucket {
    pub label: String,
    pub count: usize,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct ActiveTimeSummary {
    pub turns: usize,
    pub active_ms: u64,
    pub human_wait_ms: u64,
    pub context_tokens: u64,
    pub output_tokens: u64,
    pub window_days: u16,
    /// Keep prompt gaps raw so the Total tab can take percentiles across providers.
    pub pace_gaps_ms: Vec<u64>,
    pub daily_active_ms: Vec<(Date, u64)>,
    pub model_ms: u64,
    pub measured_ms: u64,
}

impl ActiveTimeSummary {
    pub(crate) fn active_per_day_ms(&self) -> u64 {
        self.active_ms
            .checked_div(u64::from(self.window_days))
            .unwrap_or(self.active_ms)
    }

    #[expect(clippy::cast_precision_loss, reason = "Display-only share.")]
    pub(crate) fn model_share(&self) -> Option<f64> {
        (self.measured_ms > 0)
            .then(|| self.model_ms.min(self.measured_ms) as f64 / self.measured_ms as f64)
    }

    pub(crate) fn peak_day(&self) -> Option<(Date, u64)> {
        self.daily_active_ms
            .iter()
            .copied()
            .max_by_key(|(_, active_ms)| *active_ms)
    }

    pub(crate) fn pace_mean_ms(&self) -> Option<u64> {
        let count = NonZeroU128::new(self.pace_gaps_ms.len() as u128)?;
        let total: u128 = self.pace_gaps_ms.iter().map(|&gap| u128::from(gap)).sum();
        Some(u64::try_from(total / count).unwrap_or(u64::MAX))
    }

    pub(crate) fn pace_percentiles(&self) -> Option<(u64, u64)> {
        let gaps = &self.pace_gaps_ms;
        let at = |percentile: usize| {
            let rank = gaps.len().saturating_mul(percentile).div_ceil(100);
            gaps.get(rank.saturating_sub(1))
                .or_else(|| gaps.last())
                .copied()
        };
        Some((at(50)?, at(90)?))
    }

    /// Divides in milliseconds — a 90-second window is 1.5 minutes, not 1.
    pub(crate) fn context_per_minute(&self) -> Option<u64> {
        self.per_minute(self.context_tokens)
    }

    /// Output included, unlike the context rate. Only providers that measured
    /// working time feed it: tokens from one that did not would raise the rate
    /// without adding a minute to divide by, so the figure would swing with the
    /// mix of tools rather than with how the agent was driven.
    pub(crate) fn tokens_per_minute(&self) -> Option<u64> {
        self.per_minute(self.context_tokens.saturating_add(self.output_tokens))
    }

    fn per_minute(&self, tokens: u64) -> Option<u64> {
        if self.active_ms < 60_000 {
            return None;
        }
        let rate = u128::from(tokens)
            .saturating_mul(60_000)
            .checked_div(u128::from(self.active_ms))?;
        Some(u64::try_from(rate).unwrap_or(u64::MAX))
    }

    /// The Total tab's record: a sum over the providers that measured any
    /// working time. Providers with tokens but no turn durations
    /// (Antigravity) stay out — their tokens would inflate the rate without
    /// adding a minute to divide by.
    pub(crate) fn merged<'item>(parts: impl IntoIterator<Item = &'item Self>) -> Option<Self> {
        let mut out: Option<Self> = None;
        for part in parts.into_iter().filter(|part| part.turns > 0) {
            let acc = out.get_or_insert_with(|| Self {
                window_days: part.window_days,
                ..Self::default()
            });
            acc.turns = acc.turns.saturating_add(part.turns);
            acc.active_ms = acc.active_ms.saturating_add(part.active_ms);
            acc.human_wait_ms = acc.human_wait_ms.saturating_add(part.human_wait_ms);
            acc.context_tokens = acc.context_tokens.saturating_add(part.context_tokens);
            acc.output_tokens = acc.output_tokens.saturating_add(part.output_tokens);
            acc.pace_gaps_ms.extend_from_slice(&part.pace_gaps_ms);
            acc.model_ms = acc.model_ms.saturating_add(part.model_ms);
            acc.measured_ms = acc.measured_ms.saturating_add(part.measured_ms);
            for (date, active_ms) in &part.daily_active_ms {
                match acc
                    .daily_active_ms
                    .iter_mut()
                    .find(|(existing, _)| existing == date)
                {
                    Some((_, total)) => *total = total.saturating_add(*active_ms),
                    None => acc.daily_active_ms.push((*date, *active_ms)),
                }
            }
        }
        if let Some(acc) = out.as_mut() {
            acc.pace_gaps_ms.sort_unstable();
            acc.daily_active_ms.sort_unstable_by_key(|(date, _)| *date);
        }
        out
    }
}

#[cfg(test)]
mod active_time_tests {
    use super::ActiveTimeSummary;

    #[test]
    fn context_per_minute_divides_in_milliseconds() {
        let rate = |context_tokens, active_ms| {
            ActiveTimeSummary {
                turns: 1,
                active_ms,
                context_tokens,
                window_days: 30,
                ..ActiveTimeSummary::default()
            }
            .context_per_minute()
        };
        assert_eq!(rate(90_000, 90_000), Some(60_000));
        assert_eq!(rate(90_000, 59_999), None);
        assert_eq!(rate(u64::MAX, 60_000), Some(u64::MAX));
    }

    #[test]
    fn tokens_per_minute_adds_output_to_the_context_rate() {
        let time = ActiveTimeSummary {
            turns: 1,
            active_ms: 120_000,
            context_tokens: 100_000,
            output_tokens: 20_000,
            window_days: 30,
            ..ActiveTimeSummary::default()
        };
        assert_eq!(time.context_per_minute(), Some(50_000));
        assert_eq!(time.tokens_per_minute(), Some(60_000));

        // A saturated sum stays a finite rate instead of wrapping.
        let saturated = ActiveTimeSummary {
            context_tokens: u64::MAX,
            output_tokens: u64::MAX,
            ..time
        };
        assert_eq!(saturated.tokens_per_minute(), Some(u64::MAX / 2));
    }

    #[test]
    fn merged_skips_providers_without_turns() {
        let measured = ActiveTimeSummary {
            turns: 10,
            active_ms: 600_000,
            human_wait_ms: 60_000,
            context_tokens: 1_000_000,
            output_tokens: 50_000,
            window_days: 30,
            pace_gaps_ms: vec![5_000, 45_000, 120_000],
            daily_active_ms: vec![(time::macros::date!(2026 - 09 - 01), 600_000)],
            model_ms: 330_000,
            measured_ms: 600_000,
        };
        let token_only = ActiveTimeSummary {
            context_tokens: 9_000_000,
            output_tokens: 700_000,
            window_days: 30,
            ..ActiveTimeSummary::default()
        };
        let merged = ActiveTimeSummary::merged([&measured, &token_only]).expect("measured part");
        assert_eq!(merged, measured);
        assert!(ActiveTimeSummary::merged([&token_only]).is_none());

        let other = ActiveTimeSummary {
            turns: 1,
            active_ms: 60_000,
            window_days: 30,
            daily_active_ms: vec![
                (time::macros::date!(2026 - 09 - 01), 60_000),
                (time::macros::date!(2026 - 09 - 02), 500_000),
            ],
            ..ActiveTimeSummary::default()
        };
        let with_other = ActiveTimeSummary::merged([&measured, &other]).expect("merged");
        assert_eq!(
            with_other.daily_active_ms,
            vec![
                (time::macros::date!(2026 - 09 - 01), 660_000),
                (time::macros::date!(2026 - 09 - 02), 500_000),
            ]
        );
        assert_eq!(
            with_other.peak_day(),
            Some((time::macros::date!(2026 - 09 - 01), 660_000))
        );
    }

    #[test]
    fn pace_percentiles_follow_the_rank_rule() {
        let summary = ActiveTimeSummary {
            turns: 1,
            pace_gaps_ms: (1..=10).map(|n| n * 1_000).collect(),
            window_days: 30,
            ..ActiveTimeSummary::default()
        };
        assert_eq!(summary.pace_percentiles(), Some((5_000, 9_000)));
        assert_eq!(summary.pace_mean_ms(), Some(5_500));
        assert!(ActiveTimeSummary::default().pace_percentiles().is_none());
        assert!(ActiveTimeSummary::default().pace_mean_ms().is_none());
        assert!(ActiveTimeSummary::default().model_share().is_none());
        let half = ActiveTimeSummary {
            model_ms: 30_000,
            measured_ms: 60_000,
            ..ActiveTimeSummary::default()
        };
        assert!((half.model_share().unwrap_or(0.0) - 0.5).abs() < f64::EPSILON);
    }
}

#[derive(Debug, Clone, Default)]
pub(crate) struct Orchestration {
    pub avg_concurrency: f64,
    pub peak_concurrency: usize,
    pub time_by_level: [u64; 6],
}

impl Orchestration {
    /// How much of the time agents ran at all had four or more going at once;
    /// absent when none ran.
    #[expect(
        clippy::cast_precision_loss,
        reason = "A share of two durations only needs approximate precision."
    )]
    pub(crate) fn four_plus_share(&self) -> Option<f64> {
        let levels = self.time_by_level;
        // Seconds come from untrusted logs; stay on the saturating discipline
        // the rest of the aggregation uses, even though wall-clock can't realistically overflow.
        let total = levels.iter().copied().fold(0_u64, u64::saturating_add);
        (total > 0).then(|| {
            let four_plus = levels[3]
                .saturating_add(levels[4])
                .saturating_add(levels[5]);
            four_plus as f64 / total as f64
        })
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct ContextSummary {
    pub calls: usize,
    pub context_tokens: u64,
    pub cached_tokens: u64,
    pub effective_tokens: u64,
    pub bands: Vec<ContextBand>,
    pub expired: Option<ContextReason>,
    pub cold_start: Option<ContextReason>,
    pub uncached: ContextReason,
    /// Non-call volume must not be mixed into rows with a call denominator.
    pub unclassified_effective: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct ContextBand {
    pub label: String,
    pub calls: usize,
    pub cached_effective: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct ContextReason {
    pub calls: usize,
    pub effective: u64,
}

impl ContextSummary {
    /// Make the rows a partition of the displayed total: `effective_tokens`
    /// is derived from the rows, so shares add up by construction. If that
    /// sum overflows (a poisoned counter saturated a component) the rows
    /// cannot add up — the whole breakdown is dropped (no bands, no reason
    /// rows) and only the headline survives.
    pub(crate) fn finalize(&mut self) {
        let total = self
            .bands
            .iter()
            .map(|band| band.cached_effective)
            .chain(self.expired.iter().map(|reason| reason.effective))
            .chain(self.cold_start.iter().map(|reason| reason.effective))
            .chain([self.uncached.effective, self.unclassified_effective])
            .try_fold(0_u64, u64::checked_add);
        if let Some(total) = total {
            self.effective_tokens = total;
        } else {
            self.effective_tokens = u64::MAX;
            self.bands.iter_mut().for_each(|band| {
                band.calls = 0;
                band.cached_effective = 0;
            });
            self.expired = None;
            self.cold_start = None;
            self.uncached = ContextReason::default();
            self.unclassified_effective = 0;
        }
    }

    #[expect(
        clippy::cast_precision_loss,
        reason = "Display-only ratio of u64 token counts."
    )]
    pub(crate) fn cached_share(&self) -> f64 {
        if self.context_tokens == 0 {
            0.0
        } else {
            self.cached_tokens as f64 / self.context_tokens as f64
        }
    }

    /// Element-wise sum — the Total tab adds provider summaries because the
    /// expiry threshold is per provider and the bands are shared.
    pub(crate) fn merged<'item>(parts: impl IntoIterator<Item = &'item Self>) -> Option<Self> {
        let mut out: Option<Self> = None;
        for part in parts {
            let acc = out.get_or_insert_with(|| Self {
                bands: part
                    .bands
                    .iter()
                    .map(|band| ContextBand {
                        label: band.label.clone(),
                        ..ContextBand::default()
                    })
                    .collect(),
                ..Self::default()
            });
            acc.calls = acc.calls.saturating_add(part.calls);
            acc.context_tokens = acc.context_tokens.saturating_add(part.context_tokens);
            acc.cached_tokens = acc.cached_tokens.saturating_add(part.cached_tokens);
            acc.effective_tokens = acc.effective_tokens.saturating_add(part.effective_tokens);
            for (dst, src) in acc.bands.iter_mut().zip(&part.bands) {
                debug_assert_eq!(
                    dst.label, src.label,
                    "context bands are one shared constant"
                );
                dst.calls = dst.calls.saturating_add(src.calls);
                dst.cached_effective = dst.cached_effective.saturating_add(src.cached_effective);
            }
            acc.unclassified_effective = acc
                .unclassified_effective
                .saturating_add(part.unclassified_effective);
            acc.uncached.calls = acc.uncached.calls.saturating_add(part.uncached.calls);
            acc.uncached.effective = acc
                .uncached
                .effective
                .saturating_add(part.uncached.effective);
            for (dst, src) in [
                (&mut acc.expired, &part.expired),
                (&mut acc.cold_start, &part.cold_start),
            ] {
                if let Some(src) = src {
                    let dst = dst.get_or_insert_with(ContextReason::default);
                    dst.calls = dst.calls.saturating_add(src.calls);
                    dst.effective = dst.effective.saturating_add(src.effective);
                }
            }
        }
        out.filter(|summary| summary.calls > 0 || summary.context_tokens > 0)
            .map(|mut summary| {
                summary.finalize();
                summary
            })
    }
}

#[derive(Debug, Clone, Default)]
pub(crate) struct WeekStats {
    pub sessions: u64,
    pub parallel: f64,
    pub subagent_tokens: u64,
    pub skills: BTreeMap<String, u64>,
}

#[derive(Debug, Clone)]
pub(crate) struct Summary {
    pub weeks: [WeekStats; 2],
    pub provider: Provider,
    pub period_days: u16,
    pub period_start: Date,
    pub period_end: Date,
    pub root: PathBuf,
    pub scan_stats: ScanStats,
    pub total_usage: TokenUsage,
    pub recent_window_volume: u64,
    pub recent_window_active_days: usize,
    pub daily: Vec<DailyStat>,
    pub daily_sessions: Vec<DailySessions>,
    pub model_daily: Vec<ModelDailyStat>,
    pub models: Vec<ModelStat>,
    pub agents: Vec<AgentStat>,
    pub skills: Vec<SkillStat>,
    pub limits: Option<LimitsHistory>,
    pub credits: Option<CreditsHistory>,
    pub modes: ModesSummary,
    pub tools: Vec<ToolStat>,
    pub projects: Vec<ProjectStat>,
    pub sessions: usize,
    pub active_days: usize,
    pub previous_total_volume: u64,
    pub longest_streak_days: usize,
    pub current_streak_days: usize,
    pub most_active_day: Option<DailyStat>,
    pub hourly_usage: [u64; 24],
    pub recent_hourly: BTreeMap<Date, [u64; 24]>,
    pub busiest_hour: Option<(u8, u64)>,
    pub favorite_model: Option<String>,
    pub longest_session: Option<SessionSpan>,
    pub completion_duration: Option<DurationSummary>,
    pub interrupted: usize,
    pub context: Option<ContextSummary>,
    pub active_time: Option<ActiveTimeSummary>,
    pub orchestration: Orchestration,
}

#[derive(Debug, Clone)]
pub(crate) struct AppSummary {
    pub generated_at: OffsetDateTime,
    pub period_days: u16,
    pub load_duration_ms: u64,
    pub combined: Summary,
    pub providers: Vec<Summary>,
    pub machines: Vec<Machine>,
}

/// A machine added with `agent-walker add`, as counted in this report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Machine {
    pub name: String,
    /// `None` while its record cannot be read, which leaves it uncounted.
    pub taken_at: Option<OffsetDateTime>,
    /// It turned the login down; it is not asked again until added anew.
    pub refused: bool,
    /// Its log files that could not be read there, and are not counted.
    pub unreadable: usize,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn context(calls: usize, effective: u64, expired: Option<u64>) -> ContextSummary {
        ContextSummary {
            calls,
            context_tokens: effective.saturating_mul(10),
            cached_tokens: effective.saturating_mul(9),
            effective_tokens: effective,
            bands: vec![
                ContextBand {
                    label: "<100K".into(),
                    calls,
                    cached_effective: effective / 2,
                },
                ContextBand {
                    label: "100-200K".into(),
                    calls: 0,
                    cached_effective: 0,
                },
            ],
            expired: expired.map(|expired_effective| ContextReason {
                calls: 1,
                effective: expired_effective,
            }),
            cold_start: None,
            uncached: ContextReason {
                calls,
                effective: effective / 4,
            },
            unclassified_effective: effective / 10,
        }
    }

    #[test]
    fn merged_context_adds_parts_element_wise() {
        let first = context(10, 1_000, Some(300));
        let second = context(5, 500, None);
        let total = ContextSummary::merged([&first, &second]).expect("merged");
        assert_eq!(total.calls, 15);
        assert_eq!(total.effective_tokens, 1_575);
        assert_eq!(total.cached_tokens, 13_500);
        assert_eq!(total.bands[0].calls, 15);
        assert_eq!(total.bands[0].cached_effective, 750);
        assert_eq!(total.bands[1].calls, 0);
        let expired = total
            .expired
            .as_ref()
            .expect("expired survives a None part");
        assert_eq!((expired.calls, expired.effective), (1, 300));
        assert!(total.cold_start.is_none());
        assert_eq!((total.uncached.calls, total.uncached.effective), (15, 375));
        assert_eq!(total.unclassified_effective, 150);
        assert!((total.cached_share() - 0.9).abs() < 1e-9);

        assert!(ContextSummary::merged([]).is_none());
        assert!(ContextSummary::merged([&context(0, 0, None)]).is_none());
        let totals_only = context(0, 400, None);
        assert!(ContextSummary::merged([&totals_only]).is_some());

        let mut huge = context(1, 1_000, Some(1));
        huge.bands[0].cached_effective = u64::MAX;
        huge.expired = Some(ContextReason {
            calls: 1,
            effective: u64::MAX,
        });
        let merged = ContextSummary::merged([&huge, &huge]).expect("merged");
        assert_eq!(merged.effective_tokens, u64::MAX);
        assert!(merged.bands.iter().all(|band| band.calls == 0));
        assert!(merged.expired.is_none() && merged.cold_start.is_none());
        assert_eq!(merged.unclassified_effective, 0);
    }
}
