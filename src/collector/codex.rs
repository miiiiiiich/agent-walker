mod billing;
mod fork;
mod migrated;
mod rollout;
mod tools;
mod turns;
mod usage;

use std::collections::HashMap;
use std::collections::HashSet;
use std::ffi::OsString;
use std::iter;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use serde_json::Value;
use time::{OffsetDateTime, UtcOffset};

use crate::collector::ident::ident;
use crate::collector::json::parse_line;
use crate::collector::read::Lines;
use crate::collector::{
    FileEvents, ParsedFile, list_files_matching, merge_into, parse_files_cached, project_from_cwd,
};
use crate::model::{Billing, Collection, Provider, ScanStats, SessionTouch, SourceKind};
use crate::timestamp::parse_rfc3339;

use billing::applied_tier;
use fork::{Origin, in_fork_burst, is_copied_fork, starts_own_history};
pub(in crate::collector) use migrated::HeldWindow;
use migrated::{HeldRows, settle};
use rollout::{is_rollout_file, open_rollout, plain_rollout_path, supersedes};
use tools::{ToolState, collect_tool_event};
use turns::{
    PaceState, TurnItems, collect_duration_event, collect_effort_event, collect_interrupt_event,
    collect_pace_event, collect_permission_event,
};
use usage::{UsageContext, collect_usage_event, collect_usage_record, session_model};

#[cfg(test)]
pub(crate) fn collect(
    root: &Path,
    mtime_floor: Option<SystemTime>,
    use_cache: bool,
    local_offset: UtcOffset,
) -> Collection {
    collect_with(root, mtime_floor, use_cache, local_offset, Vec::new())
}

/// `elsewhere`: see `claude::collect_with`.
pub(crate) fn collect_with(
    root: &Path,
    mtime_floor: Option<SystemTime>,
    use_cache: bool,
    local_offset: UtcOffset,
    elsewhere: Vec<ParsedFile>,
) -> Collection {
    let mut collection = Collection::new(Provider::Codex, root.to_path_buf());
    let mut per_file = parse_root(
        root,
        mtime_floor,
        use_cache,
        local_offset,
        &mut collection.stats,
    );
    per_file.extend(elsewhere);
    merge_into(&mut collection, per_file);
    collection
}

/// This machine's own rollouts, each parsed on its own.
pub(crate) fn parse_root(
    root: &Path,
    mtime_floor: Option<SystemTime>,
    use_cache: bool,
    local_offset: UtcOffset,
    stats: &mut ScanStats,
) -> Vec<ParsedFile> {
    // A linked sessions directory may live on a different disk. Codex moves
    // archived logs under CODEX_HOME, never next to the link target.
    let archived = root.parent().map(|parent| parent.join("archived_sessions"));

    // Parse one physical file per plain file name (docs/codex.md):
    // `archived_sessions/` keeps no date directories, so a relative path never
    // matched the `sessions/` copy of the same rollout; the name carries its
    // start time and thread id.
    let mut chosen: HashMap<OsString, PathBuf> = HashMap::new();
    for dir in iter::once(root).chain(archived.as_deref()) {
        if !dir.exists() {
            continue;
        }
        for path in list_files_matching(dir, &is_rollout_file, mtime_floor, stats) {
            let Some(name) = plain_rollout_path(&path).file_name().map(ToOwned::to_owned) else {
                continue;
            };
            match chosen.get_mut(&name) {
                Some(existing) if supersedes(&path, existing) => *existing = path,
                Some(_) => {}
                None => {
                    chosen.insert(name, path);
                }
            }
        }
    }
    let mut files: Vec<PathBuf> = chosen.into_values().collect();
    files.sort();

    let mut per_file =
        parse_files_cached(use_cache.then_some("codex"), &files, local_offset, |path| {
            parse_file(path, local_offset)
        });
    settle(&files, &mut per_file);
    per_file
}

#[expect(
    clippy::too_many_lines,
    reason = "One pass over the rollout feeding every collector; splitting adds indirection without logic."
)]
fn parse_file(path: &Path, local_offset: UtcOffset) -> Option<FileEvents> {
    let mut lines = Lines::new(open_rollout(path)?);
    // Keys and fallback ids come from the plain name, so a rollout parses the
    // same whichever representation is on disk this run.
    let logical_path = plain_rollout_path(path);
    let mut events = FileEvents::default();
    // Events carry the session the thread works for; keys carry the latest
    // `session_meta`'s id, so a fork child's rows after its parent's copied
    // meta key under the parent and a copy the skip misses still collapses
    // with the parent's original.
    let mut session_id = fallback_session_id(&logical_path);
    let mut key_session_id = session_id.clone();
    let mut pace_state = PaceState::default();
    let mut turn_items = TurnItems::default();
    let mut tool_state = ToolState::default();
    let mut current_model = None;
    let mut current_project = None;
    let mut session_meta_count = 0_usize;
    let mut fork_instant: Option<OffsetDateTime> = None;
    let mut own_history_start: Option<u64> = None;
    let mut own_thread_id: Option<String> = None;
    let mut origin = Origin::default();
    let mut recorded_usage: HashSet<String> = HashSet::new();
    let mut billing = Billing::default();
    let mut held_rows = HeldRows::default();

    while let Some((line_index, line)) = lines.next(&mut events) {
        let Some(value) = parse_line(line, &mut events) else {
            continue;
        };

        let timestamp = parse_timestamp(value.get("timestamp"));
        let is_session_meta = value.get("type").and_then(Value::as_str) == Some("session_meta");
        if is_session_meta {
            session_meta_count = session_meta_count.saturating_add(1);
            if session_meta_count == 1 {
                own_thread_id = string_path(&value, &["payload", "id"]);
                own_history_start =
                    u64_path(&value, &["payload", "subagent_history_start_ordinal"]);
                origin = Origin::from_session_meta(&value);
                session_id = origin
                    .session
                    .clone()
                    .or_else(|| own_thread_id.clone())
                    .or(session_id);
                if is_copied_fork(&value) {
                    fork_instant = timestamp;
                    held_rows =
                        HeldRows::for_fork_of(string_path(&value, &["payload", "forked_from_id"]));
                }
            } else if session_meta_count == 2 {
                fork_instant = timestamp;
            }
            key_session_id = string_path(&value, &["payload", "id"]).or(key_session_id);
            current_model = session_model(&value).or(current_model);
            // A session's project is where it was opened. A subagent's work
            // belongs to its parent's session, so the parent's copied meta
            // sets it; a user's fork keeps its own.
            if session_meta_count == 1 || origin.agent.is_some() {
                current_project = value
                    .pointer("/payload/cwd")
                    .and_then(Value::as_str)
                    .filter(|cwd| !cwd.is_empty())
                    .and_then(project_from_cwd);
            }
        }
        // Fork/spawn copies rewrite timestamps to the fork instant and shift
        // line positions (GH-36). Skip the replay burst even without a parent
        // in the scan; content keys deduplicate remaining replay when present.
        // Rows naming this thread as their owner (its own `session_meta`, its
        // own usage records) are never copies, whatever their timestamp.
        let own_session_meta = is_session_meta && session_meta_count == 1;
        let own_record = value.get("type").and_then(Value::as_str) == Some("token_usage_record")
            && own_thread_id.is_some()
            && string_path(&value, &["payload", "thread_id"]) == own_thread_id;
        let in_replay_burst = !own_session_meta
            && !own_record
            && !starts_own_history(&value, own_history_start)
            && fork_instant
                .zip(timestamp)
                .is_some_and(|(fork, ts)| in_fork_burst(fork, ts));
        if !own_session_meta {
            held_rows.note(&value, fork_instant, timestamp);
        }
        if value.get("type").and_then(Value::as_str) == Some("turn_context") {
            current_model = string_path(&value, &["payload", "model"]).or(current_model);
            if !in_replay_burst {
                collect_effort_event(
                    &value,
                    timestamp,
                    key_session_id.as_ref(),
                    line_index,
                    &mut events,
                );
                collect_permission_event(
                    &value,
                    timestamp,
                    key_session_id.as_ref(),
                    line_index,
                    &mut events,
                );
            }
        }
        // Read before the replay skip: a fork child's own settings row is
        // stamped inside the fork window, and skipped, its calls would lose
        // their tier.
        if let Some(tier) = applied_tier(&value, own_thread_id.as_deref()) {
            billing.tier = tier;
        }
        let usage_context = UsageContext {
            timestamp,
            session_id: session_id.as_ref(),
            key_session_id: key_session_id.as_ref(),
            model: current_model.as_ref(),
            project: current_project.as_deref(),
            origin: &origin,
            line_index,
            billing,
        };
        if in_replay_burst {
            if held_rows.wanted() {
                let mut counted = FileEvents::default();
                collect_usage_event(&value, &usage_context, &recorded_usage, &mut counted);
                held_rows.hold(&value, counted);
            }
            continue;
        }

        if let (Some(timestamp), Some(session_id)) = (timestamp, session_id.as_ref()) {
            events.session_touches.push(SessionTouch {
                timestamp,
                session_id: session_id.clone(),
            });
        }

        collect_usage_record(
            &value,
            &usage_context,
            own_thread_id.as_deref(),
            &mut recorded_usage,
            &mut events,
        );
        collect_usage_event(&value, &usage_context, &recorded_usage, &mut events);
        turn_items.note(&value, timestamp);
        collect_duration_event(
            &value,
            timestamp,
            session_id.as_ref(),
            key_session_id.as_ref(),
            &mut turn_items,
            &mut events,
        );
        collect_interrupt_event(&value, timestamp, key_session_id.as_ref(), &mut events);
        // A subagent's prompts come from the agent that runs it, not a person.
        if origin.source_kind() == SourceKind::Main {
            collect_pace_event(
                &value,
                timestamp,
                key_session_id.as_ref(),
                &mut pace_state,
                &mut events,
            );
        }
        collect_tool_event(
            &value,
            timestamp,
            session_id.as_ref(),
            &origin,
            &logical_path,
            line_index,
            &mut tool_state,
            &mut events,
        );
    }

    held_rows.finish(&mut events);
    events.compress_touches(local_offset);
    Some(events)
}

fn parse_timestamp(value: Option<&Value>) -> Option<OffsetDateTime> {
    parse_rfc3339(value?.as_str()?)
}

fn string_path(value: &Value, path: &[&str]) -> Option<String> {
    let mut cursor = value;
    for key in path {
        cursor = cursor.get(*key)?;
    }
    cursor
        .as_str()
        .filter(|text| !text.is_empty())
        .and_then(ident)
        .map(ToOwned::to_owned)
}

fn u64_path(value: &Value, path: &[&str]) -> Option<u64> {
    let mut cursor = value;
    for key in path {
        cursor = cursor.get(*key)?;
    }
    cursor.as_u64()
}

/// Token counts are untrusted log data; clamp to a generous sanity bound so
/// downstream sums of a handful of fields can never overflow u64.
fn u64_field(value: &Value, key: &str) -> u64 {
    const MAX_SANE_TOKENS: u64 = 1 << 50;
    value
        .get(key)
        .and_then(Value::as_u64)
        .unwrap_or(0)
        .min(MAX_SANE_TOKENS)
}

fn fallback_session_id(path: &Path) -> Option<String> {
    path.file_stem()
        .and_then(|name| name.to_str())
        .filter(|name| !name.is_empty())
        .map(ToOwned::to_owned)
}

#[cfg(test)]
mod tests {
    use std::fs;

    use tempfile::TempDir;

    use super::*;

    #[test]
    fn collects_codex_token_count_tools_and_duration() {
        let temp = TempDir::new().expect("test tempdir should be created");
        let day = temp.path().join("2026/06/01");
        fs::create_dir_all(&day).expect("test dirs should be created");
        fs::write(
            day.join("rollout-session.jsonl"),
            concat!(
                r#"{"timestamp":"2026-06-01T00:00:00Z","type":"session_meta","payload":{"id":"s1","model_provider":"openai"}}"#,
                "\n",
                r#"{"timestamp":"2026-06-01T00:00:01Z","type":"turn_context","payload":{"model":"gpt-5.5"}}"#,
                "\n",
                r#"{"timestamp":"2026-06-01T00:00:02Z","type":"response_item","payload":{"type":"function_call","call_id":"c1","name":"exec_command","arguments":"{}"}}"#,
                "\n",
                r#"{"timestamp":"2026-06-01T00:00:03Z","type":"event_msg","payload":{"type":"token_count","info":{"last_token_usage":{"input_tokens":100,"cached_input_tokens":40,"output_tokens":10,"reasoning_output_tokens":3,"total_tokens":110}}}}"#,
                "\n",
                r#"{"timestamp":"2026-06-01T00:00:04Z","type":"event_msg","payload":{"type":"task_complete","duration_ms":12345}}"#,
                "\n",
                r#"{"timestamp":"2026-06-01T00:00:05Z","type":"event_msg","payload":{"type":"turn_aborted","duration_ms":99999}}"#,
                "\n"
            ),
        )
        .expect("fixture should be written");

        let collection = collect(temp.path(), None, false, UtcOffset::UTC);

        assert_eq!(collection.stats.files_seen, 1);
        assert_eq!(collection.usage_events.len(), 1);
        assert_eq!(collection.usage_events[0].model.as_deref(), Some("gpt-5.5"));
        assert_eq!(collection.usage_events[0].usage.input_tokens, 60);
        assert_eq!(collection.usage_events[0].usage.cache_read_input_tokens, 40);
        assert_eq!(collection.usage_events[0].usage.token_volume(), 110);
        assert_eq!(collection.tool_events[0].tool_name, "exec_command");
        assert_eq!(collection.duration_events.len(), 1);
        assert_eq!(collection.duration_events[0].duration_ms, 12_345);
    }

    #[cfg(unix)]
    #[test]
    fn linked_sessions_still_use_the_home_archive() {
        use std::os::unix::fs::symlink;

        let home = TempDir::new().unwrap();
        let disk = TempDir::new().unwrap();
        let sessions = home.path().join("sessions");
        fs::create_dir_all(disk.path().join("sessions")).unwrap();
        symlink(disk.path().join("sessions"), &sessions).unwrap();
        let archive = home.path().join("archived_sessions");
        fs::create_dir_all(&archive).unwrap();
        fs::write(archive.join("rollout.jsonl"), "{}").unwrap();
        assert_eq!(
            collect(&sessions, None, false, UtcOffset::UTC)
                .stats
                .files_seen,
            1
        );
    }

    #[test]
    fn scans_sibling_archived_sessions() {
        let temp = TempDir::new().expect("test tempdir should be created");
        let sessions_day = temp.path().join("sessions/2026/06/01");
        let archived_day = temp.path().join("archived_sessions/2026/06/01");
        fs::create_dir_all(&sessions_day).expect("test dirs should be created");
        fs::create_dir_all(&archived_day).expect("test dirs should be created");
        fs::write(
            sessions_day.join("rollout-active.jsonl"),
            concat!(
                r#"{"timestamp":"2026-06-01T00:00:00Z","type":"session_meta","payload":{"id":"s1","model_provider":"openai"}}"#,
                "\n",
                r#"{"timestamp":"2026-06-01T00:00:03Z","type":"event_msg","payload":{"type":"token_count","info":{"last_token_usage":{"input_tokens":100,"cached_input_tokens":40,"output_tokens":10,"total_tokens":110}}}}"#,
                "\n"
            ),
        )
        .expect("fixture should be written");
        fs::write(
            archived_day.join("rollout-archived.jsonl"),
            concat!(
                r#"{"timestamp":"2026-06-01T00:00:00Z","type":"session_meta","payload":{"id":"s2","model_provider":"openai"}}"#,
                "\n",
                r#"{"timestamp":"2026-06-01T00:00:03Z","type":"event_msg","payload":{"type":"token_count","info":{"last_token_usage":{"input_tokens":200,"cached_input_tokens":0,"output_tokens":20,"total_tokens":220}}}}"#,
                "\n"
            ),
        )
        .expect("fixture should be written");

        let collection = collect(&temp.path().join("sessions"), None, false, UtcOffset::UTC);

        assert_eq!(collection.stats.files_seen, 2);
        assert_eq!(collection.usage_events.len(), 2);
        let total: u64 = collection
            .usage_events
            .iter()
            .map(|event| event.usage.token_volume())
            .sum();
        assert_eq!(total, 330); // 110 (active) + 220 (archived)
    }

    /// A session present in *both* dirs (a stale `sessions/` copy left after an
    /// archive) is parsed once. Codex archives into `archived_sessions/`
    /// without date directories; its duration has no key to dedupe it later.
    #[test]
    fn dedups_session_present_in_sessions_and_archive() {
        let temp = TempDir::new().expect("test tempdir should be created");
        let sessions_day = temp.path().join("sessions/2026/06/01");
        let archived_day = temp.path().join("archived_sessions");
        fs::create_dir_all(&sessions_day).expect("test dirs should be created");
        fs::create_dir_all(&archived_day).expect("test dirs should be created");
        let lines = concat!(
            r#"{"timestamp":"2026-06-01T00:00:00Z","type":"session_meta","payload":{"id":"s1","model_provider":"openai"}}"#,
            "\n",
            r#"{"timestamp":"2026-06-01T00:00:03Z","type":"event_msg","payload":{"type":"token_count","info":{"last_token_usage":{"input_tokens":100,"cached_input_tokens":40,"output_tokens":10,"total_tokens":110}}}}"#,
            "\n",
            r#"{"timestamp":"2026-06-01T00:00:04Z","type":"event_msg","payload":{"type":"task_complete","duration_ms":4000}}"#,
            "\n"
        );
        fs::write(sessions_day.join("rollout-s1.jsonl"), lines).expect("fixture should be written");
        fs::write(archived_day.join("rollout-s1.jsonl"), lines).expect("fixture should be written");

        let collection = collect(&temp.path().join("sessions"), None, false, UtcOffset::UTC);

        assert_eq!(collection.stats.files_seen, 1);
        assert_eq!(collection.usage_events.len(), 1);
        assert_eq!(collection.usage_events[0].usage.token_volume(), 110);
        assert_eq!(collection.duration_events.len(), 1);
        assert_eq!(collection.session_touches.len(), 2);
    }

    pub(super) fn total_volume(collection: &Collection) -> u64 {
        collection
            .usage_events
            .iter()
            .map(|event| event.usage.token_volume())
            .sum()
    }

    pub(super) fn usage_json(input: u64, cached: u64, output: u64) -> String {
        format!(
            r#"{{"input_tokens":{input},"cached_input_tokens":{cached},"cache_write_input_tokens":0,"output_tokens":{output},"reasoning_output_tokens":0,"total_tokens":{total}}}"#,
            total = input.saturating_add(output),
        )
    }

    pub(super) fn meta_line(ts: &str, id: &str, source: &str, extra: &str) -> String {
        format!(
            r#"{{"timestamp":"{ts}","type":"session_meta","payload":{{"id":"{id}","cwd":"/tmp/p","source":{source},"model_provider":"openai"{extra}}}}}"#
        )
    }

    pub(super) fn record_line(ts: &str, thread: &str, response: &str, usage: &str) -> String {
        format!(
            r#"{{"timestamp":"{ts}","type":"token_usage_record","payload":{{"thread_id":"{thread}","turn_id":"t1","session_id":"{thread}","root_turn_id":"t1","response_id":"{response}","usage":{usage},"turn_token_usage":{usage},"thread_token_usage":{usage}}}}}"#
        )
    }

    pub(super) fn token_count_line(ts: &str, last: &str, cumulative_total: u64) -> String {
        format!(
            r#"{{"timestamp":"{ts}","type":"event_msg","payload":{{"type":"token_count","info":{{"total_token_usage":{{"input_tokens":0,"output_tokens":0,"total_tokens":{cumulative_total}}},"last_token_usage":{last},"model_context_window":258400}}}}}}"#
        )
    }

    pub(super) fn write_lines(path: &Path, lines: &[String]) {
        fs::create_dir_all(path.parent().expect("fixture path has a parent"))
            .expect("test dirs should be created");
        let mut body = lines.join("\n");
        body.push('\n');
        fs::write(path, body).expect("fixture should be written");
    }
}
