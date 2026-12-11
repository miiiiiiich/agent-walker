use std::num::NonZeroU64;
use std::path::PathBuf;

use time::{Duration, OffsetDateTime, Time, Weekday};

use crate::analyzer::summarize;
#[cfg(test)]
use crate::app::ANALYSIS_WINDOW_DAYS;
use crate::app::{Config, finish_combined};
#[cfg(test)]
use crate::model::CreditSample;
use crate::model::{
    AppSummary, Billing, Collection, DurationEvent, EffortEvent, ModeEvent, PaceEvent, Provider,
    RateLimitSample, SessionTouch, SourceKind, TokenUsage, ToolEvent, UsageEvent, UsageGranularity,
};
use crate::timestamp::now_local;

const PROJECTS: [&str; 6] = [
    "acme/web-app",
    "acme/api",
    "acme/mobile",
    "oss/agent-walker",
    "side/blog",
    "lab/experiments",
];

const CLAUDE_TOOLS: [(&str, u64); 8] = [
    ("Bash", 30),
    ("Read", 26),
    ("Edit", 22),
    ("Write", 7),
    ("Grep", 9),
    ("Glob", 3),
    ("Task", 6),
    ("WebSearch", 2),
];

const SUBAGENTS: [&str; 3] = ["Explore", "general-purpose", "code-reviewer"];

const SKILLS: [&str; 6] = [
    "sk:review",
    "sk:release",
    "orc:inbox",
    "deep-research",
    "loop",
    "ref:api",
];

const CODEX_TOOLS: [(&str, u64); 4] = [
    ("shell", 55),
    ("apply_patch", 30),
    ("update_plan", 10),
    ("web_search", 5),
];

const HOUR_WEIGHTS: [u64; 24] = [
    4, 2, 1, 0, 0, 0, 0, 1, 2, 4, 6, 7, 8, 8, 9, 10, 12, 10, 8, 7, 8, 9, 8, 6,
];

struct Rng(u64);

impl Rng {
    const fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }

    fn range(&mut self, lo: u64, hi: u64) -> u64 {
        let span = NonZeroU64::new(hi.saturating_sub(lo)).unwrap_or(NonZeroU64::MIN);
        lo.saturating_add(self.next() % span)
    }

    const fn chance(&mut self, percent: u64) -> bool {
        self.next() % 100 < percent
    }
}

fn pick_skill(rng: &mut Rng, progress: f64) -> Option<String> {
    if progress < 0.4 || !rng.chance(35) {
        return None;
    }
    let skill = match rng.range(0, 100) {
        0..=29 => SKILLS[0],
        30..=54 => SKILLS[1],
        55..=74 => SKILLS[2],
        75..=86 => SKILLS[3],
        87..=94 => SKILLS[4],
        _ => SKILLS[5],
    };
    Some(skill.to_owned())
}

fn pick_hour(rng: &mut Rng) -> u8 {
    let total: u64 = HOUR_WEIGHTS.iter().sum();
    let mut roll = rng.range(0, total);
    for (hour, weight) in HOUR_WEIGHTS.iter().enumerate() {
        if roll < *weight {
            return u8::try_from(hour).unwrap_or(0);
        }
        roll = roll.saturating_sub(*weight);
    }
    20
}

fn pick_project(rng: &mut Rng) -> String {
    let project = match rng.range(0, 100) {
        0..=39 => PROJECTS[0],
        40..=64 => PROJECTS[1],
        65..=79 => PROJECTS[2],
        80..=89 => PROJECTS[3],
        90..=95 => PROJECTS[4],
        _ => PROJECTS[5],
    };
    project.to_owned()
}

fn pick_claude_model(rng: &mut Rng, progress: f64) -> &'static str {
    if rng.chance(5) {
        return "claude-haiku-4-5";
    }
    if rng.chance(4) {
        return "claude-sonnet-5";
    }
    if progress < 0.35 {
        if rng.chance(70) {
            "claude-opus-4-7"
        } else {
            "claude-opus-5"
        }
    } else if progress < 0.7 {
        if rng.chance(55) {
            "claude-fable-5"
        } else {
            "claude-opus-5"
        }
    } else if rng.chance(75) {
        "claude-fable-5-1"
    } else {
        "claude-opus-5"
    }
}

fn usage_block(rng: &mut Rng, volume: u64) -> TokenUsage {
    let cache_read = (volume / 100).saturating_mul(92);
    let cache_creation = (volume / 100).saturating_mul(5);
    let output = (volume / 100).saturating_mul(2);
    let input = volume.saturating_sub(
        cache_read
            .saturating_add(cache_creation)
            .saturating_add(output),
    );
    let five_minute = (cache_creation / 100).saturating_mul(rng.range(60, 95));
    TokenUsage {
        input_tokens: input,
        output_tokens: output,
        cache_creation_input_tokens: cache_creation,
        cache_read_input_tokens: cache_read,
        cache_creation_ephemeral_5m_input_tokens: five_minute,
        cache_creation_ephemeral_1h_input_tokens: cache_creation.saturating_sub(five_minute),
        ..TokenUsage::default()
    }
}

fn turn_duration_ms(rng: &mut Rng) -> u64 {
    match rng.range(0, 100) {
        0..=34 => rng.range(20_000, 120_000),
        35..=69 => rng.range(120_000, 360_000),
        70..=89 => rng.range(360_000, 1_080_000),
        90..=95 => rng.range(1_200_000, 2_400_000),
        96..=98 => rng.range(2_400_000, 3_600_000),
        _ => rng.range(3_600_000, 5_400_000),
    }
}

#[expect(
    clippy::cast_precision_loss,
    reason = "Synthetic noise factor is below 200; no precision at stake."
)]
fn daily_volume(rng: &mut Rng, progress: f64, weekday: Weekday) -> u64 {
    if progress < 0.18 {
        return 0;
    }
    if progress < 0.3 && rng.chance(55) {
        return 0;
    }
    let ramp = 160_000_000.0 + 1_450_000_000.0 * progress * progress;
    let noise = rng.range(50, 160) as f64 / 100.0;
    let weekend = matches!(weekday, Weekday::Saturday | Weekday::Sunday);
    let weekend_factor = if weekend { 0.35 } else { 1.0 };
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "Synthetic volumes are small positive numbers."
    )]
    {
        (ramp * noise * weekend_factor) as u64
    }
}

#[expect(
    clippy::cast_precision_loss,
    reason = "Day indices are tiny; precision is irrelevant for fake data."
)]
fn claude_collection(now: OffsetDateTime, days: u16, rng: &mut Rng) -> Collection {
    let mut collection = Collection::new(Provider::Claude, PathBuf::from("demo data"));
    let total_days = i64::from(days.max(1));

    for day_index in 0..total_days {
        let date = now
            .saturating_sub(Duration::days(
                total_days.saturating_sub(1).saturating_sub(day_index),
            ))
            .date();
        let progress = day_index as f64 / total_days as f64;
        let volume = daily_volume(rng, progress, date.weekday());
        if volume == 0 {
            continue;
        }

        let sessions = rng.range(1, 4);
        for session_index in 0..sessions {
            let session_id = format!("demo-claude-{day_index}-{session_index}");
            let session_volume = volume.checked_div(sessions).unwrap_or(0);
            let chunks = rng.range(2, 5);
            let mut first_time: Option<OffsetDateTime> = None;
            let mut last_time: Option<OffsetDateTime> = None;

            for _ in 0..chunks {
                let hour = pick_hour(rng);
                let time = Time::from_hms(hour, u8::try_from(rng.range(0, 60)).unwrap_or(0), 0)
                    .unwrap_or(Time::MIDNIGHT);
                let timestamp = date.with_time(time).assume_offset(now.offset());
                first_time =
                    Some(first_time.map_or(timestamp, |first_time| first_time.min(timestamp)));
                last_time = Some(last_time.map_or(timestamp, |last_time| last_time.max(timestamp)));

                collection.usage_events.push(UsageEvent {
                    timestamp: Some(timestamp),
                    session_id: Some(session_id.clone()),
                    model: Some(pick_claude_model(rng, progress).to_owned()),
                    source_kind: SourceKind::Main,
                    attribution_agent: None,
                    attribution_skill: pick_skill(rng, progress),
                    project: Some(pick_project(rng)),
                    usage: usage_block(rng, session_volume.checked_div(chunks).unwrap_or(0)),
                    granularity: UsageGranularity::Aggregate,
                    billing: Billing::default(),
                });
                collection.mode_events.push(ModeEvent {
                    timestamp: Some(timestamp),
                    has_thinking: rng.chance(52),
                    fast: false,
                });

                push_claude_tool_calls(&mut collection, rng, timestamp, &session_id);

                let turns = rng.range(2, 7);
                for _ in 0..turns {
                    let duration_ms = turn_duration_ms(rng);
                    collection.duration_events.push(DurationEvent {
                        timestamp: Some(timestamp),
                        session_id: Some(session_id.clone()),
                        duration_ms,
                        human_wait_ms: 0,
                        model_ms: Some(duration_ms.saturating_mul(11) / 20),
                        status: Some("turn".to_owned()),
                    });
                    collection.pace_events.push(PaceEvent {
                        timestamp: Some(timestamp),
                        gap_ms: rng.range(8, 600).saturating_mul(1_000),
                    });
                }
            }

            if let (Some(first), Some(last)) = (first_time, last_time) {
                collection.session_touches.push(SessionTouch {
                    timestamp: first,
                    session_id: session_id.clone(),
                });
                collection.session_touches.push(SessionTouch {
                    timestamp: last.saturating_add(Duration::minutes(
                        i64::try_from(rng.range(20, 150)).unwrap_or(30),
                    )),
                    session_id,
                });
            }
        }
    }

    collection.stats.files_seen = 412;
    collection.stats.lines_seen = 184_309;
    collection.stats.usage_events = collection.usage_events.len();
    collection.stats.tool_events = collection.tool_events.len();
    collection.stats.duration_events = collection.duration_events.len();
    collection
}

fn push_claude_tool_calls(
    collection: &mut Collection,
    rng: &mut Rng,
    timestamp: OffsetDateTime,
    session_id: &str,
) {
    for (tool, weight) in CLAUDE_TOOLS {
        let calls = rng.range(0, (weight / 2).saturating_add(2));
        for _ in 0..calls {
            let subagent = (tool == "Task")
                .then(|| usize::try_from(rng.range(0, 3)).unwrap_or(0))
                .and_then(|index| SUBAGENTS.get(index))
                .map(|&name| name.to_owned());
            collection.tool_events.push(ToolEvent {
                timestamp: Some(timestamp),
                session_id: Some(session_id.to_owned()),
                tool_name: tool.to_owned(),
                subagent_type: subagent,
                source_kind: SourceKind::Main,
            });
        }
    }
}

fn pick_codex_model(rng: &mut Rng, progress: f64) -> &'static str {
    if progress > 0.75 && rng.chance(80) {
        "gpt-6-astra"
    } else if rng.chance(90) {
        "gpt-5.6-sol"
    } else {
        "gpt-5.6-terra"
    }
}

#[expect(
    clippy::cast_precision_loss,
    reason = "Day indices are tiny; precision is irrelevant for fake data."
)]
fn codex_collection(now: OffsetDateTime, days: u16, rng: &mut Rng) -> Collection {
    let mut collection = Collection::new(Provider::Codex, PathBuf::from("demo data"));
    let total_days = i64::from(days.max(1));

    for day_index in 0..total_days {
        let date = now
            .saturating_sub(Duration::days(
                total_days.saturating_sub(1).saturating_sub(day_index),
            ))
            .date();
        let progress = day_index as f64 / total_days as f64;
        let volume = (daily_volume(rng, progress, date.weekday()) / 10).saturating_mul(7);
        if volume == 0 || rng.chance(10) {
            continue;
        }

        let session_id = format!("demo-codex-{day_index}");
        let hour = pick_hour(rng);
        let time = Time::from_hms(hour, u8::try_from(rng.range(0, 60)).unwrap_or(0), 0)
            .unwrap_or(Time::MIDNIGHT);
        let timestamp = date.with_time(time).assume_offset(now.offset());

        collection.usage_events.push(UsageEvent {
            timestamp: Some(timestamp),
            session_id: Some(session_id.clone()),
            model: Some(pick_codex_model(rng, progress).to_owned()),
            source_kind: SourceKind::Main,
            attribution_agent: None,
            attribution_skill: None,
            project: Some(pick_project(rng)),
            usage: usage_block(rng, volume),
            granularity: UsageGranularity::Aggregate,
            billing: Billing::default(),
        });
        collection.effort_events.push(EffortEvent {
            timestamp: Some(timestamp),
            effort: if rng.chance(88) { "xhigh" } else { "low" }.to_owned(),
        });
        let used_percent = if day_index == total_days / 2 {
            100.0
        } else {
            rng.range(2, 65) as f64
        };
        collection.rate_limit_samples.push(RateLimitSample {
            timestamp,
            used_percent,
        });
        collection.session_touches.push(SessionTouch {
            timestamp,
            session_id: session_id.clone(),
        });
        collection.session_touches.push(SessionTouch {
            timestamp: timestamp.saturating_add(Duration::minutes(
                i64::try_from(rng.range(15, 90)).unwrap_or(30),
            )),
            session_id: session_id.clone(),
        });

        for (tool, weight) in CODEX_TOOLS {
            let calls = rng.range(0, (weight / 6).saturating_add(2));
            for _ in 0..calls {
                collection.tool_events.push(ToolEvent {
                    timestamp: Some(timestamp),
                    session_id: Some(session_id.clone()),
                    tool_name: tool.to_owned(),
                    subagent_type: None,
                    source_kind: SourceKind::Main,
                });
            }
        }

        let tasks = rng.range(1, 4);
        for _ in 0..tasks {
            let duration_ms = turn_duration_ms(rng);
            collection.duration_events.push(DurationEvent {
                timestamp: Some(timestamp),
                session_id: Some(session_id.clone()),
                duration_ms,
                human_wait_ms: 0,
                model_ms: Some(duration_ms.saturating_mul(11) / 20),
                status: Some("task_complete".to_owned()),
            });
        }
    }

    collection.stats.files_seen = 96;
    collection.stats.lines_seen = 41_877;
    collection.stats.usage_events = collection.usage_events.len();
    collection.stats.tool_events = collection.tool_events.len();
    collection.stats.duration_events = collection.duration_events.len();
    collection
}

#[cfg(test)]
#[expect(
    clippy::cast_precision_loss,
    reason = "Day indices are tiny; precision is irrelevant for fake data."
)]
fn copilot_collection(now: OffsetDateTime, days: u16, rng: &mut Rng) -> Collection {
    let mut collection = Collection::new(Provider::Copilot, PathBuf::from("demo data"));
    let total_days = i64::from(days.max(1));

    for day_index in 0..total_days {
        let date = now
            .saturating_sub(Duration::days(
                total_days.saturating_sub(1).saturating_sub(day_index),
            ))
            .date();
        let progress = day_index as f64 / total_days as f64;
        let volume = daily_volume(rng, progress, date.weekday()) / 12;
        if volume == 0 || rng.chance(45) {
            continue;
        }

        let session_id = format!("demo-copilot-{day_index}");
        let hour = pick_hour(rng);
        let time = Time::from_hms(hour, u8::try_from(rng.range(0, 60)).unwrap_or(0), 0)
            .unwrap_or(Time::MIDNIGHT);
        let timestamp = date.with_time(time).assume_offset(now.offset());

        collection.usage_events.push(UsageEvent {
            timestamp: Some(timestamp),
            session_id: Some(session_id.clone()),
            model: Some(
                if rng.chance(60) {
                    "gpt-5-mini"
                } else {
                    "claude-sonnet-4.6"
                }
                .to_owned(),
            ),
            source_kind: SourceKind::Main,
            attribution_agent: None,
            attribution_skill: None,
            project: Some(pick_project(rng)),
            usage: usage_block(rng, volume),
            granularity: UsageGranularity::Aggregate,
            billing: Billing::default(),
        });
        let credits = if day_index == total_days.saturating_mul(2) / 3 {
            rng.range(4_000, 6_000)
        } else {
            rng.range(50, 1_500)
        };
        collection.credit_samples.push(CreditSample {
            timestamp,
            nano_aiu: credits.saturating_mul(1_000_000),
        });
        collection.session_touches.push(SessionTouch {
            timestamp,
            session_id: session_id.clone(),
        });
        collection.session_touches.push(SessionTouch {
            timestamp: timestamp.saturating_add(Duration::minutes(
                i64::try_from(rng.range(10, 60)).unwrap_or(20),
            )),
            session_id: session_id.clone(),
        });
        let turns = rng.range(1, 3);
        for _ in 0..turns {
            let duration_ms = turn_duration_ms(rng);
            collection.duration_events.push(DurationEvent {
                timestamp: Some(timestamp),
                session_id: Some(session_id.clone()),
                duration_ms,
                human_wait_ms: 0,
                model_ms: Some(duration_ms.saturating_mul(11) / 20),
                status: Some("turn".to_owned()),
            });
        }
    }

    collection.stats.files_seen = 18;
    collection.stats.lines_seen = 4_112;
    collection.stats.usage_events = collection.usage_events.len();
    collection.stats.duration_events = collection.duration_events.len();
    collection
}

#[cfg(test)]
pub(crate) fn copilot_collection_for_tests(now: OffsetDateTime, days: u16) -> Collection {
    let mut rng = Rng(0x5EED_CAFE_F00D_0002);
    copilot_collection(now, days, &mut rng)
}

#[cfg(test)]
pub(crate) fn demo_report(config: &Config) -> AppSummary {
    demo_report_with_collections(config, ANALYSIS_WINDOW_DAYS).0
}

pub(crate) fn demo_report_with_collections(
    config: &Config,
    days: u16,
) -> (AppSummary, Vec<Collection>) {
    let now = now_local(config.local_offset);
    let mut rng = Rng(0x5EED_CAFE_F00D_0001);

    let collections = vec![
        claude_collection(now, days, &mut rng),
        codex_collection(now, days, &mut rng),
    ];

    let providers = collections
        .iter()
        .map(|collection| summarize(collection, now, days, config.local_offset))
        .collect::<Vec<_>>();
    let combined = finish_combined(
        summarize(
            &Collection::combined(PathBuf::from("demo data"), &collections),
            now,
            days,
            config.local_offset,
        ),
        &providers,
    );

    (
        AppSummary {
            generated_at: now,
            period_days: days,
            load_duration_ms: 0,
            combined,
            providers,
        },
        collections,
    )
}
