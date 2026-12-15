use std::collections::{HashMap, HashSet};
use std::mem;
use std::path::PathBuf;

use time::OffsetDateTime;

use crate::collector::FileEvents;
use crate::collector::merge::{dedupe_into, older_timestamp};
use crate::model::{SourceKind, TokenUsage};

use super::transcript_model;

/// A transcript call of a session that has a cost-state.
pub(super) struct Call<'log> {
    /// The `message.id` key, shared by every copy of the call.
    pub(super) key: Option<&'log str>,
    pub(super) timestamp: Option<OffsetDateTime>,
    pub(super) model: Option<String>,
    pub(super) usage: TokenUsage,
    pub(super) project: Option<String>,
    pub(super) source_kind: SourceKind,
}

impl Call<'_> {
    pub(super) fn model(&self) -> &str {
        self.model.as_deref().unwrap_or("unknown")
    }

    /// The collection merge's rule: a streamed reply's larger copy may not
    /// name its model yet. Kept as `unknown`, its tokens read as uncounted
    /// under the model the other copy names.
    fn fill_from(&mut self, other: Self) {
        self.model = self.model.take().or(other.model);
        self.project = self.project.take().or(other.project);
    }
}

/// The calls of the sessions that have a cost-state, each `message.id` once
/// within its session, as the totals count them. The collection-wide dedupe
/// keeps a copy shared by two sessions in only one of them, which would read
/// as uncounted in the other.
pub(super) fn transcripts<'log>(
    per_file: &'log [(PathBuf, Option<FileEvents>)],
    sessions: &HashSet<&'log str>,
) -> HashMap<&'log str, Vec<Call<'log>>> {
    let mut calls: HashMap<&str, Vec<Call<'_>>> = HashMap::new();
    let mut seen: HashMap<(&str, &str), usize> = HashMap::new();
    for (_, events) in per_file {
        let Some(events) = events else {
            continue;
        };
        for keyed in &events.usage_events {
            let event = &keyed.event;
            let Some(&session) = event.session_id.as_deref().and_then(|id| sessions.get(id)) else {
                continue;
            };
            let call = Call {
                key: keyed.key.as_deref(),
                timestamp: event.timestamp,
                model: event
                    .model
                    .as_deref()
                    .map(|model| transcript_model(model).to_owned()),
                usage: event.usage.clone(),
                project: event.project.clone(),
                source_kind: event.source_kind,
            };
            let key = call.key.map(|key| (session, key));
            dedupe_into(
                calls.entry(session).or_default(),
                &mut seen,
                key,
                call,
                |kept, call| {
                    let earliest = older_timestamp(kept.timestamp, call.timestamp);
                    if call.usage.token_volume() > kept.usage.token_volume() {
                        let replaced = mem::replace(kept, call);
                        kept.fill_from(replaced);
                    } else {
                        kept.fill_from(call);
                    }
                    kept.timestamp = earliest;
                },
            );
        }
    }
    calls
}
