use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use time::{Date, OffsetDateTime, UtcOffset};

use crate::model::{
    CreditSample, DurationEvent, EffortEvent, InterruptEvent, ModeEvent, PaceEvent,
    PermissionEvent, RateLimitSample, SessionTouch, ToolEvent, UsageEvent,
};
use crate::timestamp::local_date;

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
mod tests {
    use time::macros::{datetime, offset};

    use super::*;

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
