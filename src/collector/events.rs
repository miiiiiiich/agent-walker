use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use time::{Date, OffsetDateTime, UtcOffset};

use crate::model::{
    CreditSample, DurationEvent, EffortEvent, InterruptEvent, ModeEvent, PaceEvent,
    PermissionEvent, RateLimitSample, SessionTouch, ToolEvent, UsageEvent,
};
use crate::timestamp::local_date;

use super::ident::path;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub(crate) struct FileEvents {
    pub usage_events: Vec<KeyedUsageEvent>,
    pub tool_events: Vec<KeyedToolEvent>,
    pub session_touches: Vec<SessionTouch>,
    pub duration_events: Vec<KeyedDurationEvent>,
    pub rate_limit_samples: Vec<KeyedRateLimitSample>,
    pub credit_samples: Vec<KeyedCreditSample>,
    pub effort_events: Vec<KeyedEffortEvent>,
    pub mode_events: Vec<KeyedModeEvent>,
    pub permission_events: Vec<KeyedPermissionEvent>,
    pub interrupt_events: Vec<KeyedInterruptEvent>,
    pub pace_events: Vec<KeyedPaceEvent>,
    /// Read across files after parsing, so it is kept apart from the events.
    #[serde(default)]
    pub claude_cost_state: super::claude::CostStateLog,
    /// Decided across files after parsing, like `claude_cost_state`.
    #[serde(default)]
    pub codex_held: Option<super::codex::HeldWindow>,
    #[serde(default)]
    pub copilot: Option<super::copilot::JournalSummary>,
    pub lines_seen: usize,
    pub parse_errors: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct KeyedUsageEvent {
    pub key: Option<String>,
    pub event: UsageEvent,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct KeyedToolEvent {
    pub key: Option<String>,
    pub event: ToolEvent,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct KeyedRateLimitSample {
    pub key: Option<String>,
    pub event: RateLimitSample,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct KeyedCreditSample {
    pub key: Option<String>,
    pub event: CreditSample,
}

/// Grok keys durations by `prompt_id` because fork copies replay the parent's turns.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct KeyedDurationEvent {
    pub key: Option<String>,
    pub event: DurationEvent,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct KeyedEffortEvent {
    pub key: Option<String>,
    pub event: EffortEvent,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct KeyedPermissionEvent {
    pub key: Option<String>,
    pub event: PermissionEvent,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct KeyedInterruptEvent {
    pub key: Option<String>,
    pub event: InterruptEvent,
}

/// Pace event keyed by the prompt (Claude uuid / Codex session + time) so
/// replayed prompt rows don't count twice.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct KeyedPaceEvent {
    pub key: Option<String>,
    pub event: PaceEvent,
}

/// Mode event keyed by message id. Duplicate lines for the same message can
/// disagree (a streaming fragment without the thinking block yet), so
/// duplicates merge with OR semantics instead of being dropped.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct KeyedModeEvent {
    pub key: Option<String>,
    pub event: ModeEvent,
}

impl FileEvents {
    /// Whether it holds no more than a log line could have put there. Events
    /// parsed on another machine skip those checks, and a name is copied into
    /// every row it applies to (`ident`).
    pub(crate) fn within_bounds(&self) -> bool {
        let usage = self.usage_events.iter().flat_map(|keyed| {
            let event = &keyed.event;
            [
                &keyed.key,
                &event.session_id,
                &event.model,
                &event.attribution_agent,
                &event.attribution_skill,
                &event.project,
            ]
        });
        let tools = self.tool_events.iter().flat_map(|keyed| {
            [
                &keyed.key,
                &keyed.event.session_id,
                &keyed.event.subagent_type,
            ]
        });
        let turns = self
            .duration_events
            .iter()
            .flat_map(|keyed| [&keyed.key, &keyed.event.session_id, &keyed.event.status]);
        let optional = usage.chain(tools).chain(turns).flatten();
        let tool_names = self.tool_events.iter().map(|keyed| &keyed.event.tool_name);
        let sessions = self.session_touches.iter().map(|touch| &touch.session_id);
        let efforts = self.effort_events.iter().map(|keyed| &keyed.event.effort);
        let modes = self.permission_events.iter().map(|keyed| &keyed.event.mode);
        self.claude_cost_state.within_bounds()
            && optional
                .chain(tool_names)
                .chain(sessions)
                .chain(efforts)
                .chain(modes)
                .all(|name| path(name).is_some())
    }

    /// Keep only each session-day's endpoints to bound memory and cache size
    /// without changing sessions, active days, or span aggregation.
    ///
    /// Bucketing uses the local-offset date to match the analyzer, which buckets
    /// concurrency / longest-session / daily-sessions by local day.
    pub(crate) fn compress_touches(&mut self, local_offset: UtcOffset) {
        if self.session_touches.len() <= 2 {
            return;
        }
        let mut bounds: BTreeMap<(String, Date), (OffsetDateTime, OffsetDateTime)> =
            BTreeMap::new();
        for touch in self.session_touches.drain(..) {
            // Undatable locally, the analyzer would drop the touch anyway.
            let Some(date) = local_date(touch.timestamp, local_offset) else {
                continue;
            };
            let key = (touch.session_id, date);
            bounds
                .entry(key)
                .and_modify(|(start, end)| {
                    *start = (*start).min(touch.timestamp);
                    *end = (*end).max(touch.timestamp);
                })
                .or_insert((touch.timestamp, touch.timestamp));
        }
        for ((session_id, _), (start, end)) in bounds {
            self.session_touches.push(SessionTouch {
                timestamp: start,
                session_id: session_id.clone(),
            });
            if end != start {
                self.session_touches.push(SessionTouch {
                    timestamp: end,
                    session_id,
                });
            }
        }
    }
}

#[cfg(test)]
pub(in crate::collector) mod tests {
    use time::macros::{datetime, offset};

    use super::*;
    use crate::model::{Billing, SourceKind, TokenUsage, UsageGranularity};

    /// Every event there is, with every field filled in.
    #[expect(clippy::too_many_lines, reason = "One literal per kind of event.")]
    pub(crate) fn one_of_each() -> FileEvents {
        let at = datetime!(2026-12-25 05:03:11 UTC);
        let key = || Some("message:msg_1".to_owned());
        let session_id = || Some("session-1".to_owned());
        FileEvents {
            usage_events: vec![KeyedUsageEvent {
                key: key(),
                event: UsageEvent {
                    timestamp: Some(at),
                    session_id: session_id(),
                    model: Some("claude-opus-5-6".to_owned()),
                    source_kind: SourceKind::Subagent,
                    attribution_agent: Some("reviewer".to_owned()),
                    attribution_skill: Some("deploy".to_owned()),
                    project: Some("work/app".to_owned()),
                    usage: TokenUsage {
                        input_tokens: 1,
                        server_tool_use: BTreeMap::from([("web_search_requests".to_owned(), 1)]),
                        ..TokenUsage::default()
                    },
                    granularity: UsageGranularity::Call,
                    billing: Billing::default(),
                },
            }],
            tool_events: vec![KeyedToolEvent {
                key: key(),
                event: ToolEvent {
                    timestamp: Some(at),
                    session_id: session_id(),
                    tool_name: "cargo".to_owned(),
                    subagent_type: Some("reviewer".to_owned()),
                    source_kind: SourceKind::Main,
                },
            }],
            session_touches: vec![SessionTouch {
                timestamp: at,
                session_id: "session-1".to_owned(),
            }],
            duration_events: vec![KeyedDurationEvent {
                key: key(),
                event: DurationEvent {
                    timestamp: Some(at),
                    session_id: session_id(),
                    duration_ms: 149_000,
                    human_wait_ms: 0,
                    model_ms: Some(90_000),
                    status: Some("turn".to_owned()),
                },
            }],
            rate_limit_samples: vec![KeyedRateLimitSample {
                key: key(),
                event: RateLimitSample {
                    timestamp: at,
                    used_percent: 40.0,
                },
            }],
            credit_samples: vec![KeyedCreditSample {
                key: key(),
                event: CreditSample {
                    timestamp: at,
                    nano_aiu: 1,
                },
            }],
            effort_events: vec![KeyedEffortEvent {
                key: key(),
                event: EffortEvent {
                    timestamp: Some(at),
                    effort: "high".to_owned(),
                },
            }],
            mode_events: vec![KeyedModeEvent {
                key: key(),
                event: ModeEvent {
                    timestamp: Some(at),
                    has_thinking: true,
                    fast: false,
                },
            }],
            permission_events: vec![KeyedPermissionEvent {
                key: key(),
                event: PermissionEvent {
                    timestamp: Some(at),
                    mode: "default".to_owned(),
                },
            }],
            interrupt_events: vec![KeyedInterruptEvent {
                key: key(),
                event: InterruptEvent {
                    timestamp: Some(at),
                },
            }],
            pace_events: vec![KeyedPaceEvent {
                key: key(),
                event: PaceEvent {
                    timestamp: Some(at),
                    gap_ms: 60_000,
                },
            }],
            claude_cost_state: serde_json::from_value(serde_json::json!({
                "rows": [{
                    "session_id": "session-1",
                    "start_time": 1,
                    "before": null,
                    "after": null,
                    "stale": false,
                    "models": {"claude-opus-5-6": TokenUsage::default()},
                }],
            }))
            .expect("a cost-state row"),
            codex_held: None,
            copilot: None,
            lines_seen: 12,
            parse_errors: 1,
        }
    }

    #[test]
    fn touch_that_overflows_locally_is_dropped_not_a_panic() {
        let touch = |timestamp| SessionTouch {
            timestamp,
            session_id: "s1".to_owned(),
        };
        let mut events = FileEvents {
            session_touches: vec![
                touch(datetime!(2026-10-25 00:00 UTC)),
                touch(datetime!(2026-10-25 01:00 UTC)),
                touch(datetime!(9999-12-31 23:00 UTC)),
            ],
            ..FileEvents::default()
        };

        events.compress_touches(offset!(+9));

        assert_eq!(events.session_touches.len(), 2);
    }
}
