use std::collections::BTreeMap;
use std::path::PathBuf;

use time::macros::date;

use crate::model::{
    ActiveTimeSummary, ContextBand, ContextReason, ContextSummary, CostTally, DurationBucket,
    DurationSummary, ModelStat, ModesSummary, Orchestration, ProjectStat, Provider, ScanStats,
    Summary, TokenUsage,
};

/// The sample usage priced at the test rates for `claude-opus-4-8`.
const SAMPLE_ESTIMATE: CostTally = CostTally {
    priced_usd: 27.5,
    unpriced_volume: 0,
};

pub(crate) fn sample_summary() -> Summary {
    let usage = TokenUsage {
        input_tokens: 1_000_000,
        output_tokens: 500_000,
        cache_read_input_tokens: 20_000_000,
        ..TokenUsage::default()
    };
    let mut hourly = [0_u64; 24];
    hourly[16] = 1_000_000;
    hourly[22] = 400_000;
    Summary {
        provider: Provider::Combined,
        period_days: 30,
        period_start: date!(2026 - 05 - 14),
        period_end: date!(2026 - 06 - 12),
        root: PathBuf::new(),
        scan_stats: ScanStats::default(),
        total_usage: usage.clone(),
        recent_window_volume: usage.token_volume(),
        recent_window_active_days: 25,
        daily: Vec::new(),
        daily_sessions: Vec::new(),
        model_daily: Vec::new(),
        models: vec![ModelStat {
            name: "claude-opus-4-8".to_owned(),
            usage: usage.clone(),
            estimated: SAMPLE_ESTIMATE,
            events: 10,
        }],
        agents: Vec::new(),
        skills: Vec::new(),
        limits: None,
        credits: None,
        modes: ModesSummary::default(),
        tools: Vec::new(),
        projects: vec![
            ProjectStat {
                path: "agent-walker".to_owned(),
                name: "agent-walker".to_owned(),
                usage: usage.clone(),
            },
            ProjectStat {
                path: "orchestra".to_owned(),
                name: "orchestra".to_owned(),
                usage,
            },
        ],
        sessions: 42,
        active_days: 30,
        previous_total_volume: 15_000_000,
        longest_streak_days: 5,
        current_streak_days: 3,
        most_active_day: None,
        recent_hourly: BTreeMap::new(),
        weeks: Default::default(),
        hourly_usage: hourly,
        busiest_hour: Some((16, 1_000_000)),
        favorite_model: None,
        longest_session: None,
        completion_duration: Some(DurationSummary {
            count: 100,
            p50_ms: 120_000,
            p90_ms: 600_000,
            p95_ms: 900_000,
            max_ms: 3_000_000,
            buckets: vec![
                DurationBucket {
                    label: "<2m".into(),
                    count: 40,
                },
                DurationBucket {
                    label: "2-10m".into(),
                    count: 30,
                },
                DurationBucket {
                    label: "10-20m".into(),
                    count: 15,
                },
                DurationBucket {
                    label: "20-30m".into(),
                    count: 8,
                },
                DurationBucket {
                    label: "30-60m".into(),
                    count: 6,
                },
                DurationBucket {
                    label: "1h+".into(),
                    count: 1,
                },
            ],
        }),
        interrupted: 0,
        context: Some(sample_context()),
        active_time: Some(sample_active_time()),
        orchestration: Orchestration {
            avg_concurrency: 2.5,
            peak_concurrency: 4,
            time_by_level: [144_000, 108_000, 54_000, 36_000, 18_000, 6_000],
        },
    }
}

fn sample_active_time() -> ActiveTimeSummary {
    ActiveTimeSummary {
        turns: 100,
        active_ms: 313_200_000,
        human_wait_ms: 24_000_000,
        context_tokens: 3_132_000_000,
        output_tokens: 31_320_000,
        window_days: 30,
        pace_gaps_ms: vec![20_000, 45_000, 90_000, 480_000],
        daily_active_ms: vec![
            (time::macros::date!(2026 - 09 - 02), 14_400_000),
            (time::macros::date!(2026 - 09 - 03), 34_560_000),
            (time::macros::date!(2026 - 09 - 04), 10_800_000),
        ],
        model_ms: 158_400_000,
        measured_ms: 288_000_000,
    }
}

fn sample_context() -> ContextSummary {
    ContextSummary {
        calls: 1_200,
        context_tokens: 300_000_000,
        cached_tokens: 285_000_000,
        effective_tokens: 45_000_000,
        bands: vec![
            ContextBand {
                label: "<100K".into(),
                calls: 400,
                cached_effective: 2_000_000,
            },
            ContextBand {
                label: "100-200K".into(),
                calls: 500,
                cached_effective: 9_000_000,
            },
            ContextBand {
                label: "200-500K".into(),
                calls: 300,
                cached_effective: 17_000_000,
            },
            ContextBand {
                label: "500K+".into(),
                calls: 0,
                cached_effective: 0,
            },
        ],
        expired: Some(ContextReason {
            calls: 20,
            effective: 9_000_000,
        }),
        cold_start: Some(ContextReason {
            calls: 60,
            effective: 3_000_000,
        }),
        uncached: ContextReason {
            calls: 1_100,
            effective: 5_000_000,
        },
        unclassified_effective: 2_000_000,
    }
}
