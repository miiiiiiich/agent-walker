use std::collections::BTreeMap;

use time::{Date, OffsetDateTime, UtcOffset};

use crate::model::{Collection, ModesSummary};
use crate::timestamp::local_date;

pub(super) fn modes_summary(
    collection: &Collection,
    window_start: Date,
    period_end: Date,
    local_offset: UtcOffset,
) -> ModesSummary {
    let in_window = |timestamp: Option<OffsetDateTime>| {
        timestamp
            .and_then(|ts| local_date(ts, local_offset))
            .is_some_and(|date| date >= window_start && date <= period_end)
    };

    let mut modes = ModesSummary::default();
    for event in &collection.mode_events {
        if !in_window(event.timestamp) {
            continue;
        }
        modes.assistant_turns = modes.assistant_turns.saturating_add(1);
        if event.has_thinking {
            modes.thinking_turns = modes.thinking_turns.saturating_add(1);
        }
        if event.fast {
            modes.fast_turns = modes.fast_turns.saturating_add(1);
        }
    }

    let mut effort_counts: BTreeMap<String, usize> = BTreeMap::new();
    for event in &collection.effort_events {
        if !in_window(event.timestamp) {
            continue;
        }
        let count = effort_counts.entry(event.effort.clone()).or_default();
        *count = count.saturating_add(1);
    }
    modes.efforts = effort_counts.into_iter().collect();
    modes
        .efforts
        .sort_by(|left, right| right.1.cmp(&left.1).then_with(|| left.0.cmp(&right.0)));

    let mut permission_counts: BTreeMap<String, usize> = BTreeMap::new();
    for event in &collection.permission_events {
        if !in_window(event.timestamp) {
            continue;
        }
        let count = permission_counts.entry(event.mode.clone()).or_default();
        *count = count.saturating_add(1);
    }
    modes.permissions = permission_counts.into_iter().collect();
    modes
        .permissions
        .sort_by(|left, right| right.1.cmp(&left.1).then_with(|| left.0.cmp(&right.0)));
    modes
}
