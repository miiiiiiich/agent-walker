use std::num::NonZeroU64;
use std::path::PathBuf;

use time::{Duration, OffsetDateTime, Time, Weekday};

#[cfg(test)]
use crate::model::CreditSample;
use crate::model::{
    Billing, Collection, DurationEvent, EffortEvent, ModeEvent, PaceEvent, Provider,
    RateLimitSample, SessionTouch, SourceKind, TokenUsage, ToolEvent, UsageEvent, UsageGranularity,
};

const PROJECTS: [(&str, u64); 6] = [
    ("acme/web-app", 40),
    ("acme/api", 25),
    ("acme/mobile", 15),
    ("oss/agent-walker", 10),
    ("side/blog", 6),
    ("lab/experiments", 4),
];

const CLAUDE_TOOLS: [(&str, u64); 8] = [
    ("Bash", 40),
    ("Read", 24),
    ("Edit", 18),
    ("Write", 6),
    ("WebSearch", 4),
    ("WebFetch", 3),
    ("Skill", 3),
    ("ToolSearch", 2),
];

/// Each subagent runs on the model it is usually given.
const SUBAGENTS: [((&str, &str), u64); 3] = [
    (("Explore", "claude-haiku-5-5"), 45),
    (("general-purpose", "claude-sonnet-5-6"), 30),
    (("code-reviewer", "claude-opus-5-6"), 25),
];

const SKILLS: [(&str, u64); 6] = [
    ("sk:review", 30),
    ("sk:release", 25),
    ("orc:inbox", 20),
    ("deep-research", 12),
    ("loop", 8),
    ("ref:api", 5),
];

const CODEX_TOOLS: [(&str, u64); 6] = [
    ("rg", 28),
    ("sed", 22),
    ("apply_patch", 20),
    ("git", 14),
    ("cat", 10),
    ("python3", 6),
];

const HOUR_WEIGHTS: [(u8, u64); 21] = [
    (0, 4),
    (1, 2),
    (2, 1),
    (6, 1),
    (7, 1),
    (8, 2),
    (9, 4),
    (10, 6),
    (11, 7),
    (12, 8),
    (13, 8),
    (14, 9),
    (15, 10),
    (16, 12),
    (17, 10),
    (18, 8),
    (19, 7),
    (20, 8),
    (21, 9),
    (22, 8),
    (23, 6),
];

/// How much the made-up person works; every total follows from these two.
const BLOCKS_PER_DAY: u64 = 5;
const MOST_AT_ONCE: u64 = 7;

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

    /// Mixes the seed: a copied state would replay this generator's own numbers.
    const fn fork(&mut self) -> Self {
        Self(self.next().wrapping_mul(0x9E37_79B9_7F4A_7C15))
    }

    fn pick<T: Copy>(&mut self, options: &[(T, u64)]) -> Option<T> {
        let mut roll = self.range(0, options.iter().map(|&(_, weight)| weight).sum());
        for &(option, weight) in options {
            if roll < weight {
                return Some(option);
            }
            roll = roll.saturating_sub(weight);
        }
        None
    }
}

/// One conversation. Its tokens follow from its clock: a turn takes time, the
/// calls land inside it, and every call rereads the context built so far.
/// Drawing time and tokens separately once showed a rate no agent can reach.
struct Session {
    id: String,
    project: Option<String>,
    model: &'static str,
    clock: OffsetDateTime,
    context: u64,
    /// Where the conversation is compacted.
    limit: u64,
}

fn millis(value: u64) -> Duration {
    Duration::milliseconds(i64::try_from(value).unwrap_or(0))
}

fn pick_model(rng: &mut Rng, provider: Provider, progress: f64) -> &'static str {
    let changeover = progress > 0.4 && (progress > 0.55 || rng.chance(50));
    if provider == Provider::Codex {
        if rng.chance(25) {
            "gpt-6.2-sol"
        } else if changeover {
            "gpt-6.3-astra"
        } else {
            "gpt-6.2-astra"
        }
    } else if rng.chance(28) {
        "claude-fable-5-2"
    } else if changeover {
        "claude-opus-5-6"
    } else {
        "claude-opus-5-5"
    }
}

/// How far apart model calls land while the agent works.
const fn call_ms(provider: Provider) -> u64 {
    if matches!(provider, Provider::Codex) {
        18_000
    } else {
        30_000
    }
}

fn turn_ms(rng: &mut Rng) -> u64 {
    match rng.range(0, 100) {
        0..=43 => rng.range(12_000, 120_000),
        44..=76 => rng.range(120_000, 420_000),
        77..=90 => rng.range(420_000, 1_140_000),
        91..=96 => rng.range(1_200_000, 2_400_000),
        97..=98 => rng.range(2_400_000, 3_600_000),
        _ => rng.range(3_600_000, 5_400_000),
    }
}

/// What one call reads and writes. `cold` rereads everything uncached.
fn call_usage(rng: &mut Rng, provider: Provider, context: &mut u64, cold: bool) -> TokenUsage {
    let added = rng.range(1_500, 9_000);
    let cached = if cold { 0 } else { *context };
    let fresh = if cold {
        context.saturating_add(added)
    } else {
        added
    };
    *context = context.saturating_add(added);
    let usage = TokenUsage {
        output_tokens: rng.range(150, 2_400),
        cache_read_input_tokens: cached,
        ..TokenUsage::default()
    };
    if provider == Provider::Claude {
        TokenUsage {
            input_tokens: rng.range(2, 400),
            cache_creation_input_tokens: fresh,
            cache_creation_ephemeral_1h_input_tokens: fresh,
            ..usage
        }
    } else {
        TokenUsage {
            input_tokens: fresh,
            ..usage
        }
    }
}

fn push_turn(
    collection: &mut Collection,
    rng: &mut Rng,
    session: &mut Session,
    duration_ms: u64,
    mut cold: bool,
) {
    let provider = collection.provider;
    let claude = provider == Provider::Claude;
    let tools: &[(&str, u64)] = if claude { &CLAUDE_TOOLS } else { &CODEX_TOOLS };
    let skill = (claude && rng.chance(30))
        .then(|| rng.pick(&SKILLS))
        .flatten()
        .map(str::to_owned);
    let calls = duration_ms
        .checked_div(call_ms(provider))
        .unwrap_or(0)
        .saturating_add(1);
    let step = millis(
        duration_ms
            .checked_div(calls.saturating_add(1))
            .unwrap_or(0),
    );
    let mut at = session.clock;
    push_touch(collection, session, at);
    for _ in 0..calls {
        at = at.saturating_add(step);
        push_touch(collection, session, at);
        if session.context > session.limit {
            session.context = rng.range(30_000, 50_000);
            cold = true;
        }
        collection.usage_events.push(UsageEvent {
            timestamp: Some(at),
            session_id: Some(session.id.clone()),
            model: Some(session.model.to_owned()),
            source_kind: SourceKind::Main,
            attribution_agent: None,
            attribution_skill: skill.clone(),
            project: session.project.clone(),
            usage: call_usage(rng, provider, &mut session.context, cold),
            granularity: UsageGranularity::Call,
            billing: Billing::default(),
        });
        cold = false;
        if claude {
            collection.mode_events.push(ModeEvent {
                timestamp: Some(at),
                has_thinking: rng.chance(46),
                fast: false,
            });
        }
        for _ in 0..rng.range(0, 4) {
            push_tool(collection, session, at, rng.pick(tools), None);
        }
    }
    if claude && duration_ms > 180_000 && rng.chance(45) {
        for _ in 0..rng.range(1, 4) {
            push_subagent(collection, rng, session, duration_ms);
        }
    }

    let end = session.clock.saturating_add(millis(duration_ms));
    collection.effort_events.push(EffortEvent {
        timestamp: Some(end),
        effort: if rng.chance(70) { "xhigh" } else { "high" }.to_owned(),
    });
    collection.duration_events.push(DurationEvent {
        timestamp: Some(end),
        session_id: Some(session.id.clone()),
        duration_ms,
        human_wait_ms: 0,
        model_ms: Some(duration_ms.saturating_mul(rng.range(48, 66)) / 100),
        status: Some("turn".to_owned()),
    });
    push_touch(collection, session, end);
    session.clock = end;
}

fn push_touch(collection: &mut Collection, session: &Session, at: OffsetDateTime) {
    collection.session_touches.push(SessionTouch {
        timestamp: at,
        session_id: session.id.clone(),
    });
}

fn push_tool(
    collection: &mut Collection,
    session: &Session,
    at: OffsetDateTime,
    name: Option<&str>,
    subagent: Option<&str>,
) {
    collection.tool_events.push(ToolEvent {
        timestamp: Some(at),
        session_id: Some(session.id.clone()),
        tool_name: name.unwrap_or("Bash").to_owned(),
        subagent_type: subagent.map(str::to_owned),
        source_kind: SourceKind::Main,
    });
}

/// A subagent works inside the turn that started it, on its own context.
fn push_subagent(collection: &mut Collection, rng: &mut Rng, session: &Session, turn: u64) {
    let Some((name, model)) = rng.pick(&SUBAGENTS) else {
        return;
    };
    push_tool(
        collection,
        session,
        session.clock,
        Some("Agent"),
        Some(name),
    );
    let mut context = rng.range(18_000, 30_000);
    let work_ms = (turn / 100).saturating_mul(rng.range(25, 80));
    let call_ms = call_ms(collection.provider);
    for call in 1..=work_ms.checked_div(call_ms).unwrap_or(0) {
        let at = session
            .clock
            .saturating_add(millis(call.saturating_mul(call_ms)));
        push_touch(collection, session, at);
        collection.usage_events.push(UsageEvent {
            timestamp: Some(at),
            session_id: Some(session.id.clone()),
            model: Some(model.to_owned()),
            source_kind: SourceKind::Subagent,
            attribution_agent: Some(name.to_owned()),
            attribution_skill: None,
            project: session.project.clone(),
            usage: call_usage(rng, collection.provider, &mut context, call == 1),
            granularity: UsageGranularity::Call,
            billing: Billing::default(),
        });
    }
}

/// Takes its own `rng`: a session cut short at `now` must not change the ones
/// generated after it.
fn push_session(
    collection: &mut Collection,
    mut rng: Rng,
    model: &'static str,
    start: OffsetDateTime,
    now: OffsetDateTime,
) {
    let mut session = Session {
        id: format!(
            "demo-{}-{:08x}",
            collection.provider.label().to_lowercase(),
            rng.next() >> 32
        ),
        project: rng.pick(&PROJECTS).map(str::to_owned),
        model,
        clock: start,
        context: rng.range(24_000, 42_000),
        limit: if collection.provider == Provider::Claude {
            rng.range(260_000, 760_000)
        } else {
            rng.range(180_000, 260_000)
        },
    };
    let mut gap_ms = u64::MAX;
    for turn in 0..rng.range(3, 13) {
        let duration_ms = turn_ms(&mut rng);
        if session.clock.saturating_add(millis(duration_ms)) > now {
            break;
        }
        if turn == 0 {
            collection.stats.files_seen = collection.stats.files_seen.saturating_add(1);
        }
        // WORKING TIME leaves out longer breaks.
        if gap_ms < 1_800_000 {
            collection.pace_events.push(PaceEvent {
                timestamp: Some(session.clock),
                gap_ms,
            });
        }
        push_turn(
            collection,
            &mut rng,
            &mut session,
            duration_ms,
            gap_ms > 3_600_000,
        );
        // Usually a quick answer, now and then a break long enough to lose the cache.
        gap_ms = match rng.range(0, 100) {
            0..=69 => rng.range(8_000, 150_000),
            70..=95 => rng.range(150_000, 780_000),
            _ => rng.range(3_700_000, 5_400_000),
        };
        session.clock = session.clock.saturating_add(millis(gap_ms));
    }
}

/// Days a person works, each with how busy it was in percent.
#[expect(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "Day counts and percentages are tiny."
)]
fn work_days(now: OffsetDateTime, days: u16, rng: &mut Rng) -> Vec<(OffsetDateTime, f64, u64)> {
    let total = i64::from(days.max(30));
    let mut work = Vec::new();
    for index in 0..total {
        let day = now
            .saturating_sub(Duration::days(
                total.saturating_sub(index).saturating_sub(1),
            ))
            .replace_time(Time::MIDNIGHT);
        let progress = index as f64 / total as f64;
        let weekend = matches!(day.weekday(), Weekday::Saturday | Weekday::Sunday);
        if progress < 0.1 || (weekend && rng.chance(40)) {
            continue;
        }
        let busy = (55.0 + 55.0 * progress) as u64;
        let busy = busy.saturating_mul(rng.range(65, 135)) / 100;
        work.push((day, progress, if weekend { busy / 2 } else { busy }));
    }
    work
}

/// The weekly plan limit fills up with use and resets; the heaviest week hits it.
fn push_limits(collection: &mut Collection) {
    let mut calls: Vec<(OffsetDateTime, u64)> = collection
        .usage_events
        .iter()
        .filter_map(|event| Some((event.timestamp?, event.usage.token_volume())))
        .collect();
    calls.sort_unstable();
    let mut week = 0;
    let mut used: u64 = 0;
    for (at, tokens) in &mut calls {
        let this_week = at.date().to_julian_day().div_euclid(7);
        if this_week != week {
            week = this_week;
            used = 0;
        }
        used = used.saturating_add(*tokens);
        *tokens = used;
    }
    let limit = calls.iter().map(|&(_, total)| total).max().unwrap_or(0);
    collection.rate_limit_samples = calls
        .into_iter()
        .map(|(timestamp, total)| {
            let percent = total.saturating_mul(100).checked_div(limit).unwrap_or(0);
            RateLimitSample {
                timestamp,
                used_percent: f64::from(u8::try_from(percent).unwrap_or(100)),
            }
        })
        .collect();
}

const fn finish(mut collection: Collection) -> Collection {
    let stats = &mut collection.stats;
    stats.usage_events = collection.usage_events.len();
    stats.tool_events = collection.tool_events.len();
    stats.duration_events = collection.duration_events.len();
    stats.lines_seen = stats
        .usage_events
        .saturating_add(stats.tool_events.saturating_mul(2))
        .saturating_add(stats.duration_events.saturating_mul(3));
    collection
}

fn new_collection(provider: Provider) -> Collection {
    Collection::new(provider, PathBuf::from("demo data"))
}

#[cfg(test)]
pub(crate) fn copilot_collection_for_tests(now: OffsetDateTime, days: u16) -> Collection {
    let mut rng = Rng(0x5EED_CAFE_F00D_0002);
    let mut collection = new_collection(Provider::Copilot);
    for (day, _, _) in work_days(now, days, &mut rng) {
        let start = day.saturating_add(Duration::hours(10));
        push_session(&mut collection, rng.fork(), "gpt-5-mini", start, now);
        collection.credit_samples.push(CreditSample {
            timestamp: start,
            nano_aiu: rng.range(50, 1_500).saturating_mul(1_000_000),
        });
    }
    finish(collection)
}

pub(crate) fn demo_collections(now: OffsetDateTime, days: u16) -> Vec<Collection> {
    let mut rng = Rng(0x5EED_CAFE_F00D_000A);
    let mut claude = new_collection(Provider::Claude);
    let mut codex = new_collection(Provider::Codex);
    for (day, progress, busy) in work_days(now, days, &mut rng) {
        // A block of work: a few sessions started close together.
        for _ in 0..(busy.saturating_mul(BLOCKS_PER_DAY) / 100).max(1) {
            let hour = rng.pick(&HOUR_WEIGHTS).unwrap_or(12);
            let start = day.saturating_add(Duration::hours(i64::from(hour)));
            for _ in 0..rng.range(1, MOST_AT_ONCE) {
                let collection = if rng.chance(68) {
                    &mut claude
                } else {
                    &mut codex
                };
                let model = pick_model(&mut rng, collection.provider, progress);
                let start = start.saturating_add(millis(rng.range(0, 3_000_000)));
                push_session(collection, rng.fork(), model, start, now);
            }
        }
    }
    push_limits(&mut codex);
    vec![finish(claude), finish(codex)]
}
