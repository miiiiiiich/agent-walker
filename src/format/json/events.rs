use serde::Serialize;
use time::{Date, OffsetDateTime};

use crate::analyzer::session_day_bounds;
use crate::model::{Collection, Provider, SourceKind};
use crate::timestamp::to_local;

use super::{EventWindow, TokensDto, ymd};

#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
pub(in crate::format::json) struct EventsDto {
    usage_events: Vec<UsageDto>,
    turns: Vec<TurnDto>,
    sessions: Vec<SessionDto>,
    tools: Vec<ToolDto>,
    rate_limits: Vec<RateLimitDto>,
    credits: Vec<CreditDto>,
    efforts: Vec<EffortDto>,
    modes: Vec<ModeDto>,
    permissions: Vec<PermissionDto>,
    interrupts: Vec<InterruptDto>,
    pace: Vec<PaceDto>,
}

impl EventsDto {
    pub(in crate::format::json) fn new(collection: &Collection, window: EventWindow) -> Self {
        Self {
            usage_events: window.rows(
                &collection.usage_events,
                |event| event.timestamp,
                |event, at| UsageDto {
                    at,
                    session_id: event.session_id.clone(),
                    model: event.model.clone(),
                    source: source_name(event.source_kind),
                    project: event.project.clone(),
                    skill: event.attribution_skill.clone(),
                    subagent: event.attribution_agent.clone(),
                    tokens: TokensDto::from(&event.usage),
                },
            ),
            turns: window.rows(
                &collection.duration_events,
                |event| event.timestamp,
                |event, at| TurnDto {
                    at,
                    at_marks: if collection.provider == Provider::OpenCode {
                        "start"
                    } else {
                        "end"
                    },
                    session_id: event.session_id.clone(),
                    duration_ms: event.duration_ms,
                    human_wait_ms: event.human_wait_ms,
                    model_ms: event.model_ms,
                    status: event.status.clone(),
                },
            ),
            sessions: sessions(collection, window),
            tools: window.rows(
                &collection.tool_events,
                |event| event.timestamp,
                |event, at| ToolDto {
                    at,
                    session_id: event.session_id.clone(),
                    name: event.tool_name.clone(),
                    subagent_type: event.subagent_type.clone(),
                    source: source_name(event.source_kind),
                },
            ),
            rate_limits: window.rows(
                &collection.rate_limit_samples,
                |sample| Some(sample.timestamp),
                |sample, at| RateLimitDto {
                    at,
                    used_percent: sample.used_percent,
                },
            ),
            credits: window.rows(
                &collection.credit_samples,
                |sample| Some(sample.timestamp),
                |sample, at| CreditDto {
                    at,
                    nano_aiu: sample.nano_aiu,
                },
            ),
            efforts: window.rows(
                &collection.effort_events,
                |event| event.timestamp,
                |event, at| EffortDto {
                    at,
                    effort: event.effort.clone(),
                },
            ),
            modes: window.rows(
                &collection.mode_events,
                |event| event.timestamp,
                |event, at| ModeDto {
                    at,
                    thinking: event.has_thinking,
                    fast: event.fast,
                },
            ),
            permissions: window.rows(
                &collection.permission_events,
                |event| event.timestamp,
                |event, at| PermissionDto {
                    at,
                    mode: event.mode.clone(),
                },
            ),
            interrupts: window.rows(
                &collection.interrupt_events,
                |event| event.timestamp,
                |_, at| InterruptDto { at },
            ),
            pace: window.rows(
                &collection.pace_events,
                |event| event.timestamp,
                |event, at| PaceDto {
                    at,
                    gap_ms: event.gap_ms,
                },
            ),
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
struct UsageDto {
    #[serde(with = "time::serde::rfc3339")]
    at: OffsetDateTime,
    session_id: Option<String>,
    model: Option<String>,
    source: &'static str,
    project: Option<String>,
    skill: Option<String>,
    subagent: Option<String>,
    tokens: TokensDto,
}

#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
struct TurnDto {
    #[serde(with = "time::serde::rfc3339")]
    at: OffsetDateTime,
    at_marks: &'static str,
    session_id: Option<String>,
    duration_ms: u64,
    human_wait_ms: u64,
    model_ms: Option<u64>,
    status: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
struct SessionDto {
    session_id: String,
    #[serde(with = "ymd")]
    date: Date,
    #[serde(with = "time::serde::rfc3339")]
    first_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339")]
    last_at: OffsetDateTime,
}

#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
struct ToolDto {
    #[serde(with = "time::serde::rfc3339")]
    at: OffsetDateTime,
    session_id: Option<String>,
    name: String,
    subagent_type: Option<String>,
    source: &'static str,
}

#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
struct RateLimitDto {
    #[serde(with = "time::serde::rfc3339")]
    at: OffsetDateTime,
    used_percent: f64,
}

#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
struct CreditDto {
    #[serde(with = "time::serde::rfc3339")]
    at: OffsetDateTime,
    nano_aiu: u64,
}

#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
struct EffortDto {
    #[serde(with = "time::serde::rfc3339")]
    at: OffsetDateTime,
    effort: String,
}

#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
struct ModeDto {
    #[serde(with = "time::serde::rfc3339")]
    at: OffsetDateTime,
    thinking: bool,
    fast: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
struct PermissionDto {
    #[serde(with = "time::serde::rfc3339")]
    at: OffsetDateTime,
    mode: String,
}

#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
struct InterruptDto {
    #[serde(with = "time::serde::rfc3339")]
    at: OffsetDateTime,
}

#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
struct PaceDto {
    #[serde(with = "time::serde::rfc3339")]
    at: OffsetDateTime,
    gap_ms: u64,
}

const fn source_name(source: SourceKind) -> &'static str {
    match source {
        SourceKind::Main => "main",
        SourceKind::Subagent => "subagent",
        SourceKind::Background => "background",
    }
}

fn sessions(collection: &Collection, window: EventWindow) -> Vec<SessionDto> {
    let bounds = session_day_bounds(collection, window.start, window.end, window.offset);
    let mut rows = bounds
        .into_iter()
        .map(|((session_id, date), (first_at, last_at))| SessionDto {
            session_id: session_id.to_owned(),
            date,
            first_at: to_local(first_at, window.offset).unwrap_or(first_at),
            last_at: to_local(last_at, window.offset).unwrap_or(last_at),
        })
        .collect::<Vec<_>>();
    rows.sort_by(|left, right| {
        left.first_at
            .cmp(&right.first_at)
            .then_with(|| left.session_id.cmp(&right.session_id))
    });
    rows
}
