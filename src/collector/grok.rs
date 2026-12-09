use std::collections::HashMap;
use std::fs::{self, DirEntry};
use std::io::{BufReader, ErrorKind, Read as _};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use serde_json::Value;
use time::{OffsetDateTime, UtcOffset};

use crate::collector::ident::ident;
use crate::collector::json::{parse_bounded, parse_line};
use crate::collector::read::{Lines, MAX_LINE_BYTES, open_regular};
use crate::collector::{
    FileEvents, KeyedDurationEvent, KeyedToolEvent, KeyedUsageEvent, merge_into,
    parse_files_cached, project_from_cwd,
};
use crate::model::{
    Billing, Collection, DurationEvent, Provider, SessionTouch, SourceKind, TokenUsage, ToolEvent,
    UsageEvent, UsageGranularity,
};
use crate::timestamp::from_unix_seconds;

struct DirMeta {
    kind: Option<String>,
    project: Option<String>,
    /// Fork ancestry (`parent_session_id`), used to order nested forks
    /// ancestor-first so merge metadata always comes from the oldest copy.
    parent_session_id: Option<String>,
}

/// Subagent usage and durations are suppressed because coordinator totals
/// include them; unique tools and activity remain marked as subagent work.
/// Forks preserve `prompt_id` while rewriting timestamps (GH-36); deduplication
/// keeps the earliest timestamp.
pub fn collect(
    root: &Path,
    _mtime_floor: Option<SystemTime>,
    use_cache: bool,
    local_offset: UtcOffset,
) -> Collection {
    let mut collection = Collection::new(Provider::Grok, root.to_path_buf());
    let sessions = root.join("sessions");
    if !sessions.exists() {
        return collection;
    }

    // No mtime floor here, deliberately: a fork copies its parent's update
    // stream with envelope timestamps rewritten to the fork instant, so a
    // parent idle past the floor while its fresh fork is scanned would leave
    // the copied prompt_ids nothing to collide with — the parent's history
    // would land on the fork day in full. Parsing everything is cheap: the
    // per-file cache absorbs unchanged sessions.
    //
    // Ordinary sessions are parsed BEFORE fork/worktree copies so the merge
    // keeps the original's metadata (project, session) regardless of how the
    // encoded directory names sort.
    let mut primary: Vec<PathBuf> = Vec::new();
    let mut fork_copies: Vec<PathBuf> = Vec::new();
    let mut dir_meta: HashMap<PathBuf, DirMeta> = HashMap::new();
    let Ok(cwd_dirs) = fs::read_dir(&sessions) else {
        collection.stats.unreadable_dirs = collection.stats.unreadable_dirs.saturating_add(1);
        return collection;
    };
    // Plain files beside the session directories are not sessions; read as
    // one, each would count as an unreadable file or directory.
    for cwd_dir in cwd_dirs {
        let Ok(cwd_dir) = cwd_dir else {
            collection.stats.unreadable_files = collection.stats.unreadable_files.saturating_add(1);
            continue;
        };
        if !is_dir(&cwd_dir) {
            continue;
        }
        let Ok(session_dirs) = fs::read_dir(cwd_dir.path()) else {
            collection.stats.unreadable_dirs = collection.stats.unreadable_dirs.saturating_add(1);
            continue;
        };
        for session_dir in session_dirs {
            let Ok(session_dir) = session_dir else {
                collection.stats.unreadable_files =
                    collection.stats.unreadable_files.saturating_add(1);
                continue;
            };
            if !is_dir(&session_dir) {
                continue;
            }
            let dir = session_dir.path();
            let Ok(meta) = read_summary(&dir) else {
                collection.stats.unreadable_files =
                    collection.stats.unreadable_files.saturating_add(1);
                continue;
            };
            let path = dir.join("updates.jsonl");
            match fs::metadata(&path) {
                Ok(_) => {}
                Err(error) if error.kind() == ErrorKind::NotFound => continue,
                Err(_) => {
                    collection.stats.unreadable_files =
                        collection.stats.unreadable_files.saturating_add(1);
                    continue;
                }
            }
            if meta.kind.is_some() {
                fork_copies.push(path.clone());
            } else {
                primary.push(path.clone());
            }
            dir_meta.insert(path, meta);
        }
    }
    if primary.is_empty() && fork_copies.is_empty() {
        return collection;
    }
    primary.sort();
    // Nested forks (a fork of a fork) must merge ancestor-first, or the
    // shared copied turns would take their metadata from whichever encoded
    // path happens to sort first. Depth in the fork ancestry decides;
    // lexical order only breaks ties.
    sort_forks_ancestor_first(&mut fork_copies, &dir_meta);
    let files: Vec<PathBuf> = primary.into_iter().chain(fork_copies).collect();

    let mut per_file =
        parse_files_cached(use_cache.then_some("grok"), &files, local_offset, |path| {
            parse_file(path, local_offset)
        });
    // Summary-derived facts are applied AFTER the cache, from a fresh read
    // every run: the cached parse depends only on updates.jsonl content, so
    // a summary that appears or changes later (fork marker, cwd) can never
    // be baked stale into a cache entry.
    for (path, events) in &mut per_file {
        let Some(events) = events else { continue };
        let Some(meta) = dir_meta.get(path) else {
            continue;
        };
        if meta
            .kind
            .as_deref()
            .is_some_and(|kind| kind.starts_with("subagent"))
        {
            events.usage_events.clear();
            events.duration_events.clear();
            for keyed in &mut events.tool_events {
                keyed.event.source_kind = SourceKind::Subagent;
            }
        }
        if let Some(project) = &meta.project {
            for keyed in &mut events.usage_events {
                if keyed.event.project.is_none() {
                    keyed.event.project = Some(project.clone());
                }
            }
        }
    }
    merge_into(&mut collection, per_file);
    collection
}

/// Follows symlinks, like the `read_dir` that opens the entry next.
fn is_dir(entry: &DirEntry) -> bool {
    fs::metadata(entry.path()).is_ok_and(|meta| meta.is_dir())
}

/// Order fork copies by ancestry depth (parents before their children),
/// breaking ties lexically, so merge metadata always comes from the oldest
/// copy of a shared turn.
fn sort_forks_ancestor_first(fork_copies: &mut [PathBuf], dir_meta: &HashMap<PathBuf, DirMeta>) {
    let parent_by_session: HashMap<&str, &DirMeta> = dir_meta
        .iter()
        .filter_map(|(path, meta)| {
            path.parent()
                .and_then(Path::file_name)
                .and_then(|name| name.to_str())
                .map(|sid| (sid, meta))
        })
        .collect();
    let depth_of = |path: &PathBuf| -> usize {
        let mut depth = 0_usize;
        let mut current = dir_meta
            .get(path)
            .and_then(|meta| meta.parent_session_id.clone());
        while let Some(parent) = current {
            depth = depth.saturating_add(1);
            if depth >= 64 {
                break; // cycle guard for corrupt ancestry
            }
            current = parent_by_session
                .get(parent.as_str())
                .and_then(|meta| meta.parent_session_id.clone());
        }
        depth
    };
    fork_copies.sort_by(|left, right| {
        depth_of(left)
            .cmp(&depth_of(right))
            .then_with(|| left.cmp(right))
    });
}

/// Read the sibling `summary.json`: a missing file or absent kind gives
/// `kind: None`; an unreadable or corrupt file gives `Err`. Callers must skip
/// an `Err` directory rather than treat it as an ordinary session: a corrupt
/// summary may hide a subagent marker, and that usage is already folded into
/// the coordinator.
fn read_summary(session_dir: &Path) -> Result<DirMeta, ()> {
    let file = match open_regular(&session_dir.join("summary.json")) {
        Ok(file) => file,
        Err(error) if error.kind() == ErrorKind::NotFound => {
            return Ok(DirMeta {
                kind: None,
                project: None,
                parent_session_id: None,
            });
        }
        Err(_) => return Err(()),
    };
    // One JSON document, held to the same bounds as a log line.
    let mut raw = String::new();
    if file
        .take(MAX_LINE_BYTES + 1)
        .read_to_string(&mut raw)
        .is_err()
    {
        return Err(());
    }
    if raw.len() as u64 > MAX_LINE_BYTES {
        return Err(());
    }
    let summary = parse_bounded(&raw).ok_or(())?;
    Ok(DirMeta {
        kind: summary
            .get("session_kind")
            .and_then(Value::as_str)
            .map(ToOwned::to_owned),
        project: summary
            .get("info")
            .and_then(|info| info.get("cwd"))
            .and_then(Value::as_str)
            .and_then(project_from_cwd),
        parent_session_id: summary
            .get("parent_session_id")
            .and_then(Value::as_str)
            .and_then(ident)
            .map(ToOwned::to_owned),
    })
}

fn parse_file(path: &Path, local_offset: UtcOffset) -> Option<FileEvents> {
    let mut lines = Lines::new(BufReader::new(open_regular(path).ok()?));
    let session_dir = path.parent()?;
    let session_id = session_dir
        .file_name()
        .and_then(|name| name.to_str())
        .and_then(ident)
        .map(ToOwned::to_owned);
    let mut events = FileEvents::default();

    while let Some((_, line)) = lines.next(&mut events) {
        let Some(value) = parse_line(line, &mut events) else {
            continue;
        };

        let timestamp = value
            .get("timestamp")
            .and_then(Value::as_u64)
            .and_then(|secs| from_unix_seconds(i64::try_from(secs).ok()?));
        if let (Some(timestamp), Some(session_id)) = (timestamp, session_id.as_ref()) {
            events.session_touches.push(SessionTouch {
                timestamp,
                session_id: session_id.clone(),
            });
        }

        let Some(update) = value.get("params").and_then(|params| params.get("update")) else {
            continue;
        };
        match update.get("sessionUpdate").and_then(Value::as_str) {
            Some("turn_completed") => {
                collect_turn_usage(update, timestamp, session_id.as_ref(), &mut events);
            }
            Some("tool_call") => {
                collect_tool_event(update, timestamp, session_id.as_ref(), &mut events);
            }
            _ => {}
        }
    }

    events.compress_touches(local_offset);
    Some(events)
}

/// Key by `prompt_id`, which fork copies preserve while their envelope timestamps
/// are rewritten — the copy collapses into the original.
fn collect_turn_usage(
    update: &Value,
    timestamp: Option<OffsetDateTime>,
    session_id: Option<&String>,
    events: &mut FileEvents,
) {
    let Some(prompt_id) = update
        .get("prompt_id")
        .and_then(Value::as_str)
        .and_then(ident)
    else {
        return;
    };
    let Some(usage_object) = update.get("usage") else {
        return;
    };
    // Per-model entries when present; the totals as a single unattributed
    // event otherwise. Both cannot be counted together — modelUsage sums to
    // the totals.
    let model_usage = usage_object.get("modelUsage").and_then(Value::as_object);
    let entries: Vec<(Option<String>, &Value)> = match model_usage {
        Some(models) if !models.is_empty() => models
            .iter()
            .filter(|(model, _)| ident(model).is_some())
            .map(|(model, entry)| (Some(model.clone()), entry))
            .collect(),
        _ => vec![(None, usage_object)],
    };
    for (model, entry) in entries {
        let input = u64_field(entry, "inputTokens");
        let cached = u64_field(entry, "cachedReadTokens");
        let cache_creation = u64_field(entry, "cacheCreationTokens");
        let usage = TokenUsage {
            input_tokens: input.saturating_sub(cached).saturating_sub(cache_creation),
            output_tokens: u64_field(entry, "outputTokens"),
            reasoning_output_tokens: u64_field(entry, "reasoningTokens"),
            cache_read_input_tokens: cached,
            cache_creation_input_tokens: cache_creation,
            ..TokenUsage::default()
        };
        if usage.token_volume() == 0 {
            continue;
        }
        let key = match &model {
            Some(model) => format!("grok:{prompt_id}:{model}"),
            None => format!("grok:{prompt_id}"),
        };
        events.usage_events.push(KeyedUsageEvent {
            key: Some(key),
            event: UsageEvent {
                timestamp,
                session_id: session_id.cloned(),
                model,
                source_kind: SourceKind::Main,
                attribution_agent: None,
                attribution_skill: None,
                project: None,
                usage,
                granularity: UsageGranularity::Aggregate,
                billing: Billing::default(),
            },
        });
    }

    // `apiDurationMs` is the time models spent working on this prompt — the
    // closest durable duration signal the log carries. Keyed by `prompt_id`
    // like the usage events, so a fork's copied turns collapse into their
    // originals while the fork's own new turns keep their durations.
    if let Some(duration_ms) = usage_object.get("apiDurationMs").and_then(Value::as_u64)
        && duration_ms > 0
    {
        events.duration_events.push(KeyedDurationEvent {
            key: Some(format!("grok-duration:{prompt_id}")),
            event: DurationEvent {
                timestamp,
                session_id: session_id.cloned(),
                duration_ms,
                human_wait_ms: 0,
                // apiDurationMs is model API time only; tool runs are logged
                // without spans, so the split can't be measured.
                model_ms: None,
                status: Some("turn".to_owned()),
            },
        });
    }
}

fn collect_tool_event(
    update: &Value,
    timestamp: Option<OffsetDateTime>,
    session_id: Option<&String>,
    events: &mut FileEvents,
) {
    let Some(tool_name) = update.get("title").and_then(Value::as_str).and_then(ident) else {
        return;
    };
    // Keyed GLOBALLY by call id (a UUID, `call-<uuid>-<n>`): a fork copies
    // the update stream into a new session directory with the call ids
    // preserved, so a session-scoped key would count every copied tool call
    // again under the new session id.
    let key = update
        .get("toolCallId")
        .and_then(Value::as_str)
        .and_then(ident)
        .map(|id| format!("grok-tool:{id}"));
    events.tool_events.push(KeyedToolEvent {
        key,
        event: ToolEvent {
            timestamp,
            session_id: session_id.cloned(),
            tool_name: tool_name.to_owned(),
            subagent_type: None,
            source_kind: SourceKind::Main,
        },
    });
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

#[cfg(test)]
mod tests {
    use std::fs;
    use std::time::Duration;

    use tempfile::TempDir;

    use super::*;
    use crate::collector::ident::tests::overlong_ident;
    use crate::collector::read::tests::oversized_json;

    const TURN: &str = r#"{"timestamp":1785170203,"method":"_x.ai/session/update","params":{"sessionId":"s","update":{"sessionUpdate":"turn_completed","prompt_id":"p1","stop_reason":"end_turn","usage":{"inputTokens":264488,"outputTokens":4276,"totalTokens":268764,"cachedReadTokens":148864,"reasoningTokens":1789,"modelCalls":8,"apiDurationMs":85907,"modelUsage":{"grok-4.5":{"inputTokens":264488,"outputTokens":4276,"totalTokens":268764,"cachedReadTokens":148864,"reasoningTokens":1789,"modelCalls":8,"apiDurationMs":85907}},"numTurns":8}}}}"#;

    fn write_session(root: &Path, cwd: &str, session: &str, updates: &str, summary: Option<&str>) {
        let dir = root.join("sessions").join(cwd).join(session);
        fs::create_dir_all(&dir).expect("test dirs should be created");
        fs::write(dir.join("updates.jsonl"), updates).expect("fixture should be written");
        if let Some(summary) = summary {
            fs::write(dir.join("summary.json"), summary).expect("summary should be written");
        }
    }

    #[test]
    fn collects_turn_usage_tools_and_project() {
        let temp = TempDir::new().expect("test tempdir should be created");
        let updates = format!(
            "{TURN}\n{}\n",
            r#"{"timestamp":1785170100,"method":"_x.ai/session/update","params":{"sessionId":"s","update":{"sessionUpdate":"tool_call","toolCallId":"call-1","title":"read_file"}}}"#,
        );
        write_session(
            temp.path(),
            "cwd",
            "s1",
            &updates,
            Some(
                r#"{"info":{"id":"s1","cwd":"/Users/me/code/app"},"current_model_id":"grok-4.5"}"#,
            ),
        );

        let collection = collect(temp.path(), None, false, UtcOffset::UTC);

        assert_eq!(collection.usage_events.len(), 1);
        let event = &collection.usage_events[0];
        assert_eq!(event.model.as_deref(), Some("grok-4.5"));
        assert_eq!(event.usage.input_tokens, 115_624);
        assert_eq!(event.usage.cache_read_input_tokens, 148_864);
        assert_eq!(event.usage.token_volume(), 264_488 + 4_276);
        assert_eq!(event.usage.reasoning_output_tokens, 1_789);
        assert_eq!(event.project.as_deref(), Some("Users/me/code/app"));
        assert_eq!(collection.tool_events.len(), 1);
        assert_eq!(collection.tool_events[0].tool_name, "read_file");
        assert_eq!(collection.duration_events.len(), 1);
        assert_eq!(collection.duration_events[0].duration_ms, 85_907);
    }

    /// A fork copies `updates.jsonl` into a new session directory (possibly
    /// under a different encoded cwd) with envelope timestamps rewritten to
    /// the fork instant but `prompt_id` and tool-call ids preserved — usage
    /// and tools must collapse into the originals (keeping the original's
    /// earlier timestamp), and the copied turns must not re-emit durations.
    #[test]
    #[expect(
        clippy::disallowed_methods,
        reason = "Reads back a file the test wrote into a temp dir, not an agent log."
    )]
    fn fork_copy_dedupes_usage_tools_and_durations() {
        let temp = TempDir::new().expect("test tempdir should be created");
        let tool = r#"{"timestamp":1785170100,"method":"_x.ai/session/update","params":{"sessionId":"s","update":{"sessionUpdate":"tool_call","toolCallId":"call-1","title":"read_file"}}}"#;
        write_session(temp.path(), "cwd", "s1", &format!("{TURN}\n{tool}\n"), None);
        let copy = format!("{TURN}\n{tool}\n")
            .replace("\"timestamp\":1785170203", "\"timestamp\":1785999999");
        write_session(
            temp.path(),
            "other-cwd",
            "s2-fork",
            &copy,
            Some(r#"{"session_kind":"fork","parent_session_id":"s1"}"#),
        );

        let new_turn = r#"{"timestamp":1786000100,"method":"_x.ai/session/update","params":{"sessionId":"s","update":{"sessionUpdate":"turn_completed","prompt_id":"p-new","usage":{"inputTokens":500,"outputTokens":50,"cachedReadTokens":0,"reasoningTokens":0,"apiDurationMs":1234,"modelUsage":{"grok-4.5":{"inputTokens":500,"outputTokens":50,"cachedReadTokens":0,"reasoningTokens":0}}}}}}"#;
        let fork_dir = temp
            .path()
            .join("sessions")
            .join("other-cwd")
            .join("s2-fork");
        let existing =
            fs::read_to_string(fork_dir.join("updates.jsonl")).expect("fixture should read");
        fs::write(
            fork_dir.join("updates.jsonl"),
            format!("{existing}{new_turn}\n"),
        )
        .expect("fixture should be written");

        let collection = collect(temp.path(), None, false, UtcOffset::UTC);

        assert_eq!(collection.usage_events.len(), 2);
        let copied = collection
            .usage_events
            .iter()
            .find(|event| event.usage.token_volume() == 264_488 + 4_276)
            .expect("copied turn should survive once");
        assert_eq!(
            copied.timestamp.map(OffsetDateTime::unix_timestamp),
            Some(1_785_170_203)
        );
        assert_eq!(collection.tool_events.len(), 1);
        assert_eq!(collection.duration_events.len(), 2);
    }

    /// The mtime floor must not exclude fork parents: a parent idle past
    /// the floor while its fresh fork is scanned would leave the copied
    /// `prompt_id`s nothing to collide with, landing the parent's history on
    /// the fork day. The collector ignores the floor entirely.
    #[test]
    fn mtime_floor_is_ignored() {
        let temp = TempDir::new().expect("test tempdir should be created");
        write_session(temp.path(), "cwd", "s1", &format!("{TURN}\n"), None);

        let future = SystemTime::now() + Duration::from_hours(24);
        let collection = collect(temp.path(), Some(future), false, UtcOffset::UTC);

        assert_eq!(collection.usage_events.len(), 1);
    }

    /// Metadata attribution must not depend on how encoded cwd names sort:
    /// a fork whose directory sorts BEFORE its parent still yields the
    /// parent's project on the merged event, because ordinary sessions are
    /// parsed first.
    #[test]
    fn fork_sorting_first_keeps_parent_project() {
        let temp = TempDir::new().expect("test tempdir should be created");
        write_session(
            temp.path(),
            "zzz-cwd",
            "s1",
            &format!("{TURN}\n"),
            Some(r#"{"info":{"cwd":"/parent/project"}}"#),
        );
        let copy = TURN.replace("\"timestamp\":1785170203", "\"timestamp\":1785999999");
        write_session(
            temp.path(),
            "aaa-cwd",
            "s2-fork",
            &format!("{copy}\n"),
            Some(r#"{"session_kind":"fork","info":{"cwd":"/fork/project"}}"#),
        );

        let collection = collect(temp.path(), None, false, UtcOffset::UTC);

        assert_eq!(collection.usage_events.len(), 1);
        assert_eq!(
            collection.usage_events[0].project.as_deref(),
            Some("parent/project")
        );
    }

    /// A fork of a fork must merge ancestor-first regardless of how the
    /// encoded paths sort: the shared copied turn keeps the FIRST fork's
    /// session identity even when the grandchild's directory sorts before
    /// it.
    #[test]
    fn nested_forks_merge_ancestor_first() {
        let temp = TempDir::new().expect("test tempdir should be created");
        let turn_a = r#"{"timestamp":1785200000,"method":"_x.ai/session/update","params":{"sessionId":"s","update":{"sessionUpdate":"turn_completed","prompt_id":"p-a","usage":{"inputTokens":900,"outputTokens":90,"cachedReadTokens":0,"reasoningTokens":0,"modelUsage":{"grok-4.5":{"inputTokens":900,"outputTokens":90,"cachedReadTokens":0,"reasoningTokens":0}}}}}}"#;
        write_session(
            temp.path(),
            "cwd",
            "zz-fork-a",
            &format!("{turn_a}\n"),
            Some(r#"{"session_kind":"fork","parent_session_id":"gone-primary"}"#),
        );
        let copy = turn_a.replace("\"timestamp\":1785200000", "\"timestamp\":1785999999");
        write_session(
            temp.path(),
            "cwd",
            "aa-fork-b",
            &format!("{copy}\n"),
            Some(r#"{"session_kind":"fork","parent_session_id":"zz-fork-a"}"#),
        );

        let collection = collect(temp.path(), None, false, UtcOffset::UTC);

        assert_eq!(collection.usage_events.len(), 1);
        assert_eq!(
            collection.usage_events[0].session_id.as_deref(),
            Some("zz-fork-a")
        );
    }

    #[test]
    fn orphan_fork_counts_once() {
        let temp = TempDir::new().expect("test tempdir should be created");
        write_session(
            temp.path(),
            "cwd",
            "s2-fork",
            &format!("{TURN}\n"),
            Some(r#"{"session_kind":"fork","parent_session_id":"gone"}"#),
        );

        let collection = collect(temp.path(), None, false, UtcOffset::UTC);

        assert_eq!(collection.usage_events.len(), 1);
        assert_eq!(
            collection.usage_events[0].usage.token_volume(),
            264_488 + 4_276
        );
    }

    /// A corrupt or unreadable summary.json fails CLOSED: the directory
    /// might be hiding a subagent marker, so it is skipped and surfaced in
    /// the stats instead of being counted as an ordinary session.
    #[test]
    fn corrupt_summary_fails_closed() {
        let temp = TempDir::new().expect("test tempdir should be created");
        write_session(
            temp.path(),
            "cwd",
            "s1",
            &format!("{TURN}\n"),
            Some("not json at all"),
        );

        let collection = collect(temp.path(), None, false, UtcOffset::UTC);

        assert_eq!(collection.usage_events.len(), 0);
        assert_eq!(collection.stats.unreadable_files, 1);
    }

    #[test]
    fn subagent_kind_variants_are_excluded() {
        let temp = TempDir::new().expect("test tempdir should be created");
        for (session, kind) in [("a", "subagent_fork"), ("b", "subagent_resume")] {
            write_session(
                temp.path(),
                "cwd",
                session,
                &format!("{TURN}\n"),
                Some(&format!(r#"{{"session_kind":"{kind}"}}"#)),
            );
        }

        let collection = collect(temp.path(), None, false, UtcOffset::UTC);

        assert_eq!(collection.usage_events.len(), 0);
    }

    /// Subagent usage is folded into the coordinator's totals, so their own
    /// usage and durations are suppressed — but their unique tool calls and
    /// activity are kept, marked as subagent work.
    #[test]
    fn subagent_sessions_keep_tools_but_not_usage() {
        let temp = TempDir::new().expect("test tempdir should be created");
        let tool = r#"{"timestamp":1785170100,"method":"_x.ai/session/update","params":{"sessionId":"s","update":{"sessionUpdate":"tool_call","toolCallId":"call-sub-1","title":"web_fetch"}}}"#;
        write_session(
            temp.path(),
            "cwd",
            "sub1",
            &format!("{TURN}\n{tool}\n"),
            Some(r#"{"session_kind":"subagent"}"#),
        );

        let collection = collect(temp.path(), None, false, UtcOffset::UTC);

        assert_eq!(collection.usage_events.len(), 0);
        assert_eq!(collection.duration_events.len(), 0);
        assert_eq!(collection.tool_events.len(), 1);
        assert_eq!(collection.tool_events[0].source_kind, SourceKind::Subagent);
        assert!(!collection.session_touches.is_empty());
    }

    /// Cache creation comes out of fresh input; the volume is unchanged.
    #[test]
    fn cache_creation_is_split_out_of_input() {
        let temp = TempDir::new().expect("test tempdir should be created");
        let line = r#"{"timestamp":1785170203,"method":"_x.ai/session/update","params":{"sessionId":"s","update":{"sessionUpdate":"turn_completed","prompt_id":"p1","usage":{"inputTokens":1000,"outputTokens":50,"cachedReadTokens":600,"cacheCreationTokens":300,"reasoningTokens":0,"modelUsage":{"grok-4.5":{"inputTokens":1000,"outputTokens":50,"cachedReadTokens":600,"cacheCreationTokens":300,"reasoningTokens":0}}}}}}"#;
        write_session(temp.path(), "cwd", "s1", &format!("{line}\n"), None);

        let collection = collect(temp.path(), None, false, UtcOffset::UTC);

        let usage = &collection.usage_events[0].usage;
        assert_eq!(usage.input_tokens, 100);
        assert_eq!(usage.cache_read_input_tokens, 600);
        assert_eq!(usage.cache_creation_input_tokens, 300);
        assert_eq!(usage.token_volume(), 1_050);
    }

    /// A subagent metadata dir under a session and plain files beside the
    /// session dirs are not sessions; the child's top-level session counts.
    #[test]
    fn layout_files_and_subagent_metadata_are_not_sessions() {
        let temp = TempDir::new().expect("test tempdir should be created");
        write_session(temp.path(), "cwd", "parent", &format!("{TURN}\n"), None);
        let meta = temp
            .path()
            .join("sessions")
            .join("cwd")
            .join("parent")
            .join("subagents")
            .join("child");
        fs::create_dir_all(&meta).expect("meta dir should be created");
        fs::write(meta.join("meta.json"), r#"{"status":"completed"}"#).expect("meta");
        let tool = r#"{"timestamp":1785170100,"method":"_x.ai/session/update","params":{"sessionId":"s","update":{"sessionUpdate":"tool_call","toolCallId":"call-sub-1","title":"web_fetch"}}}"#;
        write_session(
            temp.path(),
            "cwd",
            "child",
            &format!("{tool}\n"),
            Some(r#"{"session_kind":"subagent"}"#),
        );
        fs::write(temp.path().join("sessions").join("cwd").join(".cwd"), "/x")
            .expect("marker should be written");
        fs::write(
            temp.path().join("sessions").join("session_search.sqlite"),
            b"",
        )
        .expect("index should be written");

        let collection = collect(temp.path(), None, false, UtcOffset::UTC);

        assert_eq!(collection.usage_events.len(), 1);
        assert_eq!(collection.tool_events.len(), 1);
        assert_eq!(collection.tool_events[0].source_kind, SourceKind::Subagent);
        assert_eq!(collection.stats.unreadable_files, 0);
        assert_eq!(collection.stats.unreadable_dirs, 0);
    }

    #[test]
    fn multi_model_turn_splits_per_model() {
        let temp = TempDir::new().expect("test tempdir should be created");
        let line = r#"{"timestamp":1785170203,"method":"_x.ai/session/update","params":{"sessionId":"s","update":{"sessionUpdate":"turn_completed","prompt_id":"p1","usage":{"inputTokens":300,"outputTokens":30,"cachedReadTokens":0,"reasoningTokens":0,"modelUsage":{"grok-4.5":{"inputTokens":200,"outputTokens":20,"cachedReadTokens":0,"reasoningTokens":0},"grok-4.5-mini":{"inputTokens":100,"outputTokens":10,"cachedReadTokens":0,"reasoningTokens":0}}}}}}"#;
        write_session(temp.path(), "cwd", "s1", &format!("{line}\n"), None);

        let collection = collect(temp.path(), None, false, UtcOffset::UTC);

        assert_eq!(collection.usage_events.len(), 2);
        let total: u64 = collection
            .usage_events
            .iter()
            .map(|event| event.usage.token_volume())
            .sum();
        assert_eq!(total, 220 + 110);
    }

    #[test]
    fn malformed_lines_and_missing_usage_are_skipped() {
        let temp = TempDir::new().expect("test tempdir should be created");
        let updates = format!(
            "not json\n{}\n{TURN}\n",
            r#"{"timestamp":1785170000,"method":"_x.ai/session/update","params":{"sessionId":"s","update":{"sessionUpdate":"turn_completed","prompt_id":"p0","stop_reason":"cancelled"}}}"#,
        );
        write_session(temp.path(), "cwd", "s1", &updates, None);

        let collection = collect(temp.path(), None, false, UtcOffset::UTC);

        assert_eq!(collection.stats.parse_errors, 1);
        assert_eq!(collection.usage_events.len(), 1);
    }

    #[test]
    fn update_dated_past_the_plausible_range_reads_as_undated() {
        let temp = TempDir::new().expect("test tempdir should be created");
        let late = TURN
            .replace("1785170203", "253402290000")
            .replace("\"p1\"", "\"p2\"");
        write_session(
            temp.path(),
            "cwd1",
            "sess1",
            &format!("{TURN}\n{late}\n"),
            None,
        );

        let tokyo = UtcOffset::from_hms(9, 0, 0).expect("offset");
        let collection = collect(temp.path(), None, false, tokyo);

        assert_eq!(collection.usage_events.len(), 2);
        assert_eq!(collection.usage_events[1].timestamp, None);
        assert_eq!(collection.session_touches.len(), 1);
    }

    #[cfg(unix)]
    #[test]
    fn fifo_updates_and_summary_are_not_opened() {
        use crate::collector::read::tests::{finishes_quickly, make_fifo};

        let temp = TempDir::new().expect("test tempdir should be created");
        let fifo_updates = temp.path().join("sessions/cwd1/sess1");
        fs::create_dir_all(&fifo_updates).expect("test dirs should be created");
        make_fifo(&fifo_updates.join("updates.jsonl"));
        write_session(temp.path(), "cwd1", "sess2", &format!("{TURN}\n"), None);
        make_fifo(&temp.path().join("sessions/cwd1/sess2/summary.json"));

        let root = temp.path().to_path_buf();
        let collection = finishes_quickly(move || collect(&root, None, false, UtcOffset::UTC));

        assert_eq!(collection.stats.unreadable_files, 2);
        assert!(collection.usage_events.is_empty());
    }

    #[test]
    fn update_past_the_line_cap_is_skipped_as_a_parse_error() {
        let temp = TempDir::new().expect("test tempdir should be created");
        let second = TURN.replace("\"p1\"", "\"p2\"");
        write_session(
            temp.path(),
            "cwd1",
            "sess1",
            &format!("{}\n{second}\n", oversized_json(TURN)),
            None,
        );

        let collection = collect(temp.path(), None, false, UtcOffset::UTC);

        assert_eq!(collection.stats.parse_errors, 1);
        assert_eq!(collection.usage_events.len(), 1);
    }

    #[test]
    fn overlong_prompt_id_and_tool_title_are_missing() {
        let temp = TempDir::new().expect("test tempdir should be created");
        let long = overlong_ident();
        let turn = TURN.replace("\"p1\"", &format!("\"{long}\""));
        let tool = format!(
            r#"{{"timestamp":1785170203,"params":{{"update":{{"sessionUpdate":"tool_call","title":"{long}","toolCallId":"c1"}}}}}}"#
        );
        write_session(
            temp.path(),
            "cwd1",
            "sess1",
            &format!("{turn}\n{tool}\n"),
            None,
        );

        let collection = collect(temp.path(), None, false, UtcOffset::UTC);

        assert!(collection.usage_events.is_empty());
        assert!(collection.tool_events.is_empty());
    }
}
