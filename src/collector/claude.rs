mod cost_state;
mod line;
mod turns;

use std::collections::{BTreeMap, HashSet};
use std::io::BufReader;
use std::path::{Path, PathBuf};
use std::time::{Duration as StdDuration, SystemTime, UNIX_EPOCH};

use serde_json::Value;
use time::{Duration, OffsetDateTime, UtcOffset};

use crate::collector::ident::ident;
use crate::collector::json::parse_line as parse_json_line;
use crate::collector::read::{Lines, open_regular};
use crate::collector::{
    FileEvents, KeyedPaceEvent, ParsedFile, list_files, merge_into, parse_files_cached,
    project_from_cwd,
};
use crate::model::{Collection, PaceEvent, Provider, ScanStats, SourceKind};
use crate::paths;
use crate::timestamp::{elapsed, parse_rfc3339};

pub(in crate::collector) use cost_state::CostStateLog;
use line::{is_interrupt_marker, parse_line};
use turns::{TurnState, is_human_turn};

/// Background harnesses (the claude-mem observer) keep always-on sessions.
/// Their calls are billed like any other, so dropping the files lost their
/// tokens and cost; kept whole, they inflated sessions and active days.
const BACKGROUND_DIR_MARKER: &str = "claude-mem-observer";

#[cfg(test)]
pub(crate) fn collect(
    root: &Path,
    mtime_floor: Option<SystemTime>,
    use_cache: bool,
    local_offset: UtcOffset,
) -> Collection {
    collect_with(root, mtime_floor, use_cache, local_offset, Vec::new())
}

/// `elsewhere` holds what other machines parsed of their own logs: it joins
/// before the copies collapse, so a session carried from one machine to
/// another counts each call once.
pub(crate) fn collect_with(
    root: &Path,
    mtime_floor: Option<SystemTime>,
    use_cache: bool,
    local_offset: UtcOffset,
    elsewhere: Vec<ParsedFile>,
) -> Collection {
    let mut collection = Collection::new(Provider::Claude, root.to_path_buf());
    let mut per_file = parse_root(
        root,
        mtime_floor,
        use_cache,
        local_offset,
        &mut collection.stats,
    );
    per_file.extend(elsewhere);
    // Totals are per session across its files, so they are compared with
    // the transcript after every file is read, before the copies collapse.
    let uncounted = cost_state::uncounted_calls(&per_file, local_offset);
    merge_into(&mut collection, per_file);
    collection.usage_events.extend(uncounted);
    collection.stats.usage_events = collection.usage_events.len();
    collection
}

/// This machine's own files, each parsed on its own.
pub(crate) fn parse_root(
    root: &Path,
    mtime_floor: Option<SystemTime>,
    use_cache: bool,
    local_offset: UtcOffset,
    stats: &mut ScanStats,
) -> Vec<ParsedFile> {
    if !root.exists() {
        return Vec::new();
    }

    let mut files = list_files(root, "jsonl", mtime_floor, stats);
    if mtime_floor.is_some() {
        add_session_dirs(&mut files, stats);
    }
    let parse = |path: &Path| {
        let events = parse_file(path, root, local_offset)?;
        Some(if is_background_path(path) {
            usage_only(events)
        } else {
            events
        })
    };
    let mut per_file =
        parse_files_cached(use_cache.then_some("claude"), &files, local_offset, parse);
    if let Some(floor) = mtime_floor {
        let earlier = earlier_files(&per_file, floor);
        if !earlier.is_empty() {
            // Its own cache: a call stores only the files it was given, so
            // sharing the cache above would rewrite it on every run.
            per_file.extend(parse_files_cached(
                use_cache.then_some("claude-earlier"),
                &earlier,
                local_offset,
                parse,
            ));
            // Ties between copies keep the first one read: in path order,
            // as a window wide enough to read them all would.
            per_file.sort_by(|(left, _), (right, _)| left.cmp(right));
        }
    }
    per_file
}

/// A session's cost-state covers every call it made, so a long session's
/// subagent files are read with its transcript even where the mtime floor
/// would prune them: left out, their calls read as uncounted. They hold only
/// rows older than the floor, which no window reaches.
fn add_session_dirs(files: &mut Vec<PathBuf>, stats: &mut ScanStats) {
    let session_dirs: Vec<PathBuf> = files
        .iter()
        .filter(|path| path_source_kind(path) == SourceKind::Main)
        .map(|path| path.with_extension(""))
        .filter(|dir| dir.is_dir())
        .collect();
    for dir in session_dirs {
        files.extend(list_files(&dir, "jsonl", None, stats));
    }
    files.sort();
    files.dedup();
}

/// A fork restores its parent's `startTime`, and the parent's last total
/// before the fork comes off the fork's. A parent last written before the
/// mtime floor was not read, so a short window added the parent's uncounted
/// part to the fork again. A file holding a process's totals was written
/// after the process started, so a session whose process started before the
/// floor also reads its project's main transcripts written since that start.
/// All their rows are older than the floor. Their subagent files are left
/// out: no call in them is copied into a fork, and they would multiply the
/// files read for a long-lived session several times over.
fn earlier_files(per_file: &[(PathBuf, Option<FileEvents>)], floor: SystemTime) -> Vec<PathBuf> {
    let floor_ms = floor.duration_since(UNIX_EPOCH).map_or(0, |since| {
        i64::try_from(since.as_millis()).unwrap_or(i64::MAX)
    });
    let mut since: BTreeMap<&Path, i64> = BTreeMap::new();
    for (path, events) in per_file {
        let (Some(events), Some(dir)) = (events, path.parent()) else {
            continue;
        };
        if path_source_kind(path) != SourceKind::Main {
            continue;
        }
        if let Some(start) = events
            .claude_cost_state
            .earliest_start()
            .filter(|&start| start < floor_ms)
        {
            let earliest = since.entry(dir).or_insert(start);
            *earliest = (*earliest).min(start);
        }
    }
    let mut stats = ScanStats::default();
    let mut files = Vec::new();
    for (dir, start) in since {
        let start = UNIX_EPOCH
            .checked_add(StdDuration::from_millis(u64::try_from(start).unwrap_or(0)))
            .unwrap_or(UNIX_EPOCH);
        files.extend(
            list_files(dir, "jsonl", Some(start), &mut stats)
                .into_iter()
                .filter(|path| path.parent() == Some(dir)),
        );
    }
    let read: HashSet<&Path> = per_file.iter().map(|(path, _)| path.as_path()).collect();
    files.retain(|path| !read.contains(path.as_path()));
    files
}

fn is_background_path(path: &Path) -> bool {
    path.components().any(|component| {
        component
            .as_os_str()
            .to_str()
            .is_some_and(|name| name.contains(BACKGROUND_DIR_MARKER))
    })
}

/// A background helper's file keeps only its calls, marked so the analyzers
/// count their tokens and cost but no activity.
fn usage_only(events: FileEvents) -> FileEvents {
    let mut usage_events = events.usage_events;
    for keyed in &mut usage_events {
        keyed.event.source_kind = SourceKind::Background;
    }
    FileEvents {
        usage_events,
        claude_cost_state: events.claude_cost_state,
        lines_seen: events.lines_seen,
        parse_errors: events.parse_errors,
        ..FileEvents::default()
    }
}

/// Fallback project label from the sanitized directory name. Claude Code
/// flattens "/" and "." to "-" in directory names (irreversibly), so this is
/// only used for files whose lines carry no raw `cwd` field.
fn project_label(path: &Path, root: &Path) -> Option<String> {
    let relative = path.strip_prefix(root).ok()?;
    let directory = relative.components().next()?.as_os_str().to_str()?;
    Some(normalize_project_name(directory))
}

fn normalize_project_name(directory: &str) -> String {
    // Trim and normalize the home prefix so a trailing separator cannot produce a double hyphen.
    let home_prefix = paths::home_dir()
        .ok()
        .and_then(|home| home.to_str().map(ToOwned::to_owned))
        .map(|home| {
            let trimmed = home.trim_end_matches(['/', '\\']);
            format!("{}-", trimmed.replace([':', '/', '\\'], "-"))
        })
        .unwrap_or_default();
    let trimmed = directory
        .strip_prefix(&home_prefix)
        .unwrap_or(directory)
        .trim_start_matches('-');
    trimmed.to_owned()
}

fn parse_file(path: &Path, root: &Path, local_offset: UtcOffset) -> Option<FileEvents> {
    let mut lines = Lines::new(BufReader::new(open_regular(path).ok()?));
    let mut events = FileEvents::default();
    let source_kind = path_source_kind(path);
    let file_agent_id = file_agent_id(path);
    // Prefer the raw `cwd` carried on log lines (real slashes); the sanitized
    // directory name is a lossy fallback.
    let mut project = None;
    let fallback_project = project_label(path, root);
    let mut turn = TurnState::default();
    // Resumes and fork prefixes replay earlier rows verbatim, sometimes
    // in the middle of a later turn. A prompt uuid seen before must not
    // flush and restart the turn, and a question id seen before must not
    // reopen (its replayed answer then finds nothing pending and is inert).
    let mut seen_prompts: HashSet<String> = HashSet::new();
    let mut seen_questions: HashSet<String> = HashSet::new();
    let mut cost_state = CostStateLog::default();

    while let Some((line_index, line)) = lines.next(&mut events) {
        let Some(value) = parse_json_line(line, &mut events) else {
            continue;
        };
        if source_kind == SourceKind::Main && cost_state.observe(&value, &mut events) {
            continue;
        }
        let usage_before = events.usage_events.len();
        let timestamp = parse_timestamp(value.get("timestamp"));
        if project.is_none()
            && let Some(cwd) = value
                .get("cwd")
                .and_then(Value::as_str)
                .filter(|cwd| !cwd.is_empty())
        {
            project = project_from_cwd(cwd);
        }
        if source_kind == SourceKind::Main {
            turn = track_turn(
                turn,
                &value,
                timestamp,
                &mut seen_prompts,
                &mut seen_questions,
                &mut events,
            );
        }
        parse_line(
            &value,
            path,
            line_index,
            source_kind,
            file_agent_id.as_deref(),
            project.as_deref().or(fallback_project.as_deref()),
            &mut events,
        );
        if source_kind == SourceKind::Main {
            cost_state.note(timestamp, events.usage_events.len() > usage_before);
        }
    }

    events.claude_cost_state = cost_state;
    turn.flush(&mut events);
    events.compress_touches(local_offset);
    Some(events)
}

fn track_turn(
    mut turn: TurnState,
    value: &Value,
    timestamp: Option<OffsetDateTime>,
    seen_prompts: &mut HashSet<String>,
    seen_questions: &mut HashSet<String>,
    events: &mut FileEvents,
) -> TurnState {
    if is_interrupt_marker(value) {
        // Clear an interrupted turn before timestamp validation; an undated
        // marker must also prevent a completed-duration event.
        turn = TurnState::default();
    } else if let Some(timestamp) = timestamp {
        if is_human_turn(value) {
            let key = string_field(value, "uuid");
            let replayed = key
                .as_ref()
                .is_some_and(|uuid| !seen_prompts.insert(uuid.clone()));
            if !replayed {
                // The gap from the previous turn's last activity to
                // this prompt is the human's pace — only while the
                // turn is still open (a cutoff means they were away).
                if let (Some(_), Some(end)) = (turn.start, turn.last_activity)
                    && timestamp > end
                    && elapsed(end, timestamp) <= Duration::minutes(30)
                {
                    let gap_ms =
                        u64::try_from(elapsed(end, timestamp).whole_milliseconds()).unwrap_or(0);
                    events.pace_events.push(KeyedPaceEvent {
                        key: key.as_ref().map(|uuid| format!("claude-pace:{uuid}")),
                        event: PaceEvent {
                            timestamp: Some(timestamp),
                            gap_ms,
                        },
                    });
                }
                turn.flush(events);
                turn = TurnState::opened_at(value, timestamp, key);
            }
        } else if let Some(previous) = turn.last_activity {
            if elapsed(previous, timestamp) > Duration::minutes(30) {
                // A long silence means the turn ended and the session
                // was resumed later (compaction, scheduled appends);
                // close the turn at the last real activity instead of
                // spanning days. A question left open that long ended
                // the turn when it was asked (`flush` charges the
                // tail as waiting), and its late answer is a fresh
                // human input: the next turn starts there.
                turn.flush(events);
                turn = turn.after_cutoff();
                turn.open_from(value, timestamp, seen_prompts);
            } else if turn.charge_answer(value, timestamp) {
                turn.last_activity = Some(previous.max(timestamp));
            } else {
                let is_assistant = value.get("type").and_then(Value::as_str) == Some("assistant");
                turn.responded |= is_assistant;
                // An assistant row while a question is still open
                // (a replay, or a parallel tool call answered first)
                // is inside the human's wait, not the model's time.
                if is_assistant && timestamp > previous && turn.pending_questions.is_empty() {
                    let gap = u64::try_from(elapsed(previous, timestamp).whole_milliseconds())
                        .unwrap_or(0);
                    turn.model_ms = turn.model_ms.saturating_add(gap);
                }
                turn.note_questions(value, timestamp, seen_questions);
                turn.open_if_generated(value, timestamp, seen_prompts);
                turn.last_activity = Some(previous.max(timestamp));
            }
        } else {
            turn.open_from(value, timestamp, seen_prompts);
        }
    }
    turn
}

fn parse_timestamp(value: Option<&Value>) -> Option<OffsetDateTime> {
    parse_rfc3339(value?.as_str()?)
}

fn string_field(value: &Value, key: &str) -> Option<String> {
    value
        .get(key)
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .and_then(ident)
        .map(ToOwned::to_owned)
}

fn session_id_field(value: &Value) -> Option<String> {
    string_field(value, "sessionId")
        .or_else(|| string_field(value, "session_id"))
        .or_else(|| string_field(value, "session_id_v2"))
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

fn path_source_kind(path: &Path) -> SourceKind {
    if path
        .components()
        .any(|component| component.as_os_str() == "subagents")
    {
        SourceKind::Subagent
    } else {
        SourceKind::Main
    }
}

fn file_agent_id(path: &Path) -> Option<String> {
    let file_name = path.file_stem()?.to_str()?;
    file_name
        .strip_prefix("agent-")
        .map(|id| format!("agent-{id}"))
}

#[cfg(test)]
mod tests {
    use std::fs;

    use tempfile::TempDir;

    use super::*;
    use crate::analyzer::summarize;
    use crate::collector::ident::tests::{overlong_ident, overlong_path};
    use crate::collector::json::tests::over_structured_line;
    use crate::collector::read::tests::oversized_json;

    fn assistant(timestamp: &str, id: &str) -> String {
        format!(
            r#"{{"timestamp":"{timestamp}","sessionId":"s1","type":"assistant","message":{{"id":"{id}","model":"claude-opus-4-8","usage":{{"input_tokens":1,"output_tokens":1}}}}}}"#
        )
    }

    #[test]
    fn collects_usage_tools_and_subagent_files() {
        let temp = TempDir::new().expect("test tempdir should be created");
        let project_dir = temp.path().join("project");
        let subagent_dir = project_dir.join("subagents");
        fs::create_dir_all(&subagent_dir).expect("test dirs should be created");

        fs::write(
            project_dir.join("session.jsonl"),
            r#"{"timestamp":"2026-06-01T00:00:00Z","sessionId":"s1","type":"assistant","message":{"id":"m1","model":"claude-opus-4-8","usage":{"input_tokens":10,"output_tokens":3,"cache_creation_input_tokens":20,"cache_read_input_tokens":30},"content":[{"type":"tool_use","name":"Agent","input":{"subagent_type":"Explore"}},{"type":"tool_use","name":"Read","input":{"file_path":"/secret"}}]}}"#,
        )
        .expect("main fixture should be written");
        fs::write(
            subagent_dir.join("agent-abc.jsonl"),
            r#"{"timestamp":"2026-06-01T00:01:00Z","sessionId":"s1","isSidechain":true,"attributionAgent":"Explore","type":"assistant","message":{"id":"m2","model":"claude-haiku-4-5","usage":{"input_tokens":5,"output_tokens":2,"cache_creation_input_tokens":0,"cache_read_input_tokens":10},"content":[{"type":"tool_use","name":"Bash","input":{"command":"echo hidden"}}]}}"#,
        )
        .expect("subagent fixture should be written");

        let collection = collect(temp.path(), None, false, UtcOffset::UTC);

        assert_eq!(collection.stats.files_seen, 2);
        assert_eq!(collection.usage_events.len(), 2);
        assert_eq!(collection.tool_events.len(), 3);
        assert_eq!(collection.usage_events[0].usage.token_volume(), 63);
        assert_eq!(collection.usage_events[1].source_kind, SourceKind::Subagent);
        assert_eq!(
            collection.tool_events[0].subagent_type.as_deref(),
            Some("Explore")
        );
    }

    /// The claude-mem observer's calls are billed, so they count as tokens
    /// and cost; its always-on sessions are not the person's activity.
    #[test]
    fn background_helper_counts_usage_but_no_activity() {
        let temp = TempDir::new().expect("test tempdir should be created");
        let project = temp.path().join("project");
        let observer = temp.path().join("-home-claude-mem-observer-sessions");
        fs::create_dir_all(&project).expect("test dirs should be created");
        fs::create_dir_all(&observer).expect("test dirs should be created");
        fs::write(
            project.join("s1.jsonl"),
            [
                r#"{"timestamp":"2026-06-07T10:00:00Z","sessionId":"s1","type":"user","uuid":"u1","message":{"role":"user","content":"go"}}"#,
                r#"{"timestamp":"2026-06-07T10:01:00Z","sessionId":"s1","type":"assistant","message":{"id":"m1","model":"claude-opus-4-8","usage":{"input_tokens":10,"output_tokens":5}}}"#,
            ]
            .join("\n"),
        )
        .expect("main fixture should be written");
        fs::write(
            observer.join("obs.jsonl"),
            [
                r#"{"timestamp":"2026-06-05T03:00:00Z","sessionId":"obs","type":"user","uuid":"o1","message":{"role":"user","content":"observe"}}"#,
                r#"{"timestamp":"2026-06-05T03:01:00Z","sessionId":"obs","type":"assistant","message":{"id":"m2","model":"claude-haiku-4-5","usage":{"input_tokens":100,"output_tokens":50},"content":[{"type":"tool_use","id":"t1","name":"Read","input":{}}]}}"#,
            ]
            .join("\n"),
        )
        .expect("observer fixture should be written");

        let collection = collect(temp.path(), None, false, UtcOffset::UTC);

        assert_eq!(collection.usage_events.len(), 2);
        let background = collection
            .usage_events
            .iter()
            .find(|event| event.source_kind == SourceKind::Background)
            .expect("observer call should be counted");
        assert_eq!(background.usage.token_volume(), 150);
        assert!(
            collection
                .session_touches
                .iter()
                .all(|touch| touch.session_id == "s1")
        );
        assert!(collection.tool_events.is_empty());
        assert_eq!(collection.duration_events.len(), 1);

        let now = time::macros::datetime!(2026-06-08 12:00 UTC);
        let summary = summarize(&collection, now, 7, UtcOffset::UTC);
        assert_eq!(summary.total_usage.token_volume(), 165);
        assert_eq!(summary.sessions, 1);
        assert_eq!(summary.active_days, 1);
        assert_eq!(summary.recent_window_active_days, 1);
        assert_eq!(summary.recent_window_volume, 165);
        assert_eq!(summary.hourly_usage[3], 0);
        assert_eq!(summary.hourly_usage[10], 15);
        let working = summary.active_time.expect("working time");
        assert_eq!(working.context_tokens, 10);
    }

    #[test]
    fn skips_malformed_lines_without_aborting() {
        let temp = TempDir::new().expect("test tempdir should be created");
        fs::write(
            temp.path().join("session.jsonl"),
            "not-json\n{\"timestamp\":\"2026-06-01T00:00:00Z\",\"sessionId\":\"s1\",\"type\":\"assistant\",\"message\":{\"id\":\"m1\",\"model\":\"claude-opus-4-8\",\"usage\":{\"input_tokens\":1,\"output_tokens\":1}}}\n",
        )
        .expect("fixture should be written");

        let collection = collect(temp.path(), None, false, UtcOffset::UTC);

        assert_eq!(collection.stats.parse_errors, 1);
        assert_eq!(collection.usage_events.len(), 1);
    }

    #[test]
    fn skips_files_older_than_mtime_floor() {
        let temp = TempDir::new().expect("test tempdir should be created");
        fs::write(
            temp.path().join("old.jsonl"),
            r#"{"timestamp":"2026-01-01T00:00:00Z","sessionId":"old","type":"assistant","message":{"id":"m0","usage":{"input_tokens":1,"output_tokens":1}}}"#,
        )
        .expect("fixture should be written");

        let future = SystemTime::now() + StdDuration::from_hours(1);
        let collection = collect(temp.path(), Some(future), false, UtcOffset::UTC);

        assert_eq!(collection.stats.files_seen, 0);
        assert!(collection.usage_events.is_empty());
    }

    #[test]
    fn rows_dated_past_the_plausible_range_read_as_undated() {
        let temp = TempDir::new().expect("test tempdir should be created");
        let lines = [
            assistant("2026-10-25T00:00:00Z", "m0"),
            assistant("9999-12-31T23:00:00-05:00", "m1"),
            assistant("9999-12-31T23:00:00Z", "m2"),
        ];
        fs::write(temp.path().join("session.jsonl"), lines.join("\n"))
            .expect("fixture should be written");

        let tokyo = UtcOffset::from_hms(9, 0, 0).expect("offset");
        let collection = collect(temp.path(), None, false, tokyo);

        assert_eq!(collection.usage_events.len(), 3);
        let undated = collection
            .usage_events
            .iter()
            .filter(|event| event.timestamp.is_none());
        assert_eq!(undated.count(), 2);
        assert_eq!(collection.session_touches.len(), 1);
    }

    #[cfg(unix)]
    #[test]
    fn special_files_count_as_unreadable_without_being_opened() {
        use std::os::unix::fs::symlink;

        use crate::collector::read::tests::{finishes_quickly, make_fifo};

        let temp = TempDir::new().expect("test tempdir should be created");
        let project = temp.path().join("project");
        fs::create_dir_all(&project).expect("test dirs should be created");
        make_fifo(&project.join("fifo.jsonl"));
        symlink("/dev/null", project.join("null.jsonl")).expect("symlink should be created");
        fs::write(
            project.join("session.jsonl"),
            assistant("2026-10-25T00:00:00Z", "m0"),
        )
        .expect("fixture should be written");

        let root = temp.path().to_path_buf();
        let collection = finishes_quickly(move || collect(&root, None, false, UtcOffset::UTC));

        assert_eq!(collection.stats.files_seen, 3);
        assert_eq!(collection.stats.unreadable_files, 2);
        assert_eq!(collection.usage_events.len(), 1);
    }

    #[test]
    fn line_past_the_cap_is_skipped_as_a_parse_error() {
        let temp = TempDir::new().expect("test tempdir should be created");
        let text = format!(
            "{}\n{}\n",
            oversized_json(&assistant("2026-10-25T00:00:00Z", "m0")),
            assistant("2026-10-25T00:01:00Z", "m1")
        );
        fs::write(temp.path().join("session.jsonl"), text).expect("fixture should be written");

        let collection = collect(temp.path(), None, false, UtcOffset::UTC);

        assert_eq!(collection.stats.parse_errors, 1);
        assert_eq!(collection.usage_events.len(), 1);
    }

    #[test]
    fn over_structured_line_is_skipped_as_a_parse_error() {
        let temp = TempDir::new().expect("test tempdir should be created");
        let text = format!(
            "{}\n{}\n",
            over_structured_line(),
            assistant("2026-10-25T00:00:00Z", "m0")
        );
        fs::write(temp.path().join("session.jsonl"), text).expect("fixture should be written");

        let collection = collect(temp.path(), None, false, UtcOffset::UTC);

        assert_eq!(collection.stats.parse_errors, 1);
        assert_eq!(collection.usage_events.len(), 1);
    }

    /// Each tool event copies the line's session id: a 1 MiB id on a row of
    /// 10,000 `tool_use` blocks grew to gigabytes.
    #[test]
    fn overlong_ids_are_missing_instead_of_copied_per_block() {
        let temp = TempDir::new().expect("test tempdir should be created");
        let blocks = (0..1_000)
            .map(|i| format!(r#"{{"type":"tool_use","id":"t{i}","name":"Read","input":{{}}}}"#))
            .collect::<Vec<_>>()
            .join(",");
        let long = overlong_ident();
        let deep = overlong_path();
        let line = format!(
            r#"{{"timestamp":"2026-10-25T00:00:00Z","sessionId":"{long}","cwd":"{deep}","type":"assistant","message":{{"id":"m0","model":"claude-opus-4-8","usage":{{"input_tokens":1,"output_tokens":1}},"content":[{blocks}]}}}}"#
        );
        fs::write(temp.path().join("session.jsonl"), line).expect("fixture should be written");

        let collection = collect(temp.path(), None, false, UtcOffset::UTC);

        assert_eq!(collection.tool_events.len(), 1_000);
        assert!(
            collection
                .tool_events
                .iter()
                .all(|event| event.session_id.is_none())
        );
        assert_eq!(collection.usage_events[0].session_id, None);
        let project = collection.usage_events[0].project.as_deref();
        assert!(project.is_none_or(|project| project.len() < deep.len() - 1));
    }

    /// A cwd may be as long as Linux allows, far past the id bound.
    #[test]
    fn long_cwd_is_kept_as_the_project() {
        let temp = TempDir::new().expect("test tempdir should be created");
        let cwd = format!("/{}", "d".repeat(2_000));
        let line = assistant("2026-10-25T00:00:00Z", "m0").replacen(
            "\"sessionId\"",
            &format!("\"cwd\":\"{cwd}\",\"sessionId\""),
            1,
        );
        fs::write(temp.path().join("session.jsonl"), line).expect("fixture should be written");

        let collection = collect(temp.path(), None, false, UtcOffset::UTC);

        assert_eq!(
            collection.usage_events[0].project.as_deref(),
            cwd.strip_prefix('/')
        );
    }
}
