//! A session carried from one machine to another: its log is copied there,
//! and goes on there or on both.

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

use tempfile::TempDir;
use time::UtcOffset;

use crate::collector::{ParsedFile, claude, codex};
use crate::model::{Collection, ScanStats, UsageGranularity};

const SESSION: &str = "01a22636-2802-7080-8de2-c2ffb15e3113";

const START: Turns<'_> = &[("mac", 1), ("mac", 2), ("mac", 3)];
const MORE_HERE: Turns<'_> = &[("mac", 4), ("mac", 5)];
const MORE_THERE: Turns<'_> = &[("server", 4), ("server", 5), ("server", 6)];

/// Turns by where they were made, one call and one tool each.
type Turns<'turns> = &'turns [(&'turns str, u8)];

fn write(root: &Path, log: &str, lines: &[String]) {
    let path = root.join(log);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, lines.join("\n")).unwrap();
}

/// A turn made on the server starts an hour after the last one here.
fn at(place: &str, turn: u8, second: u8) -> String {
    let hour = if place == "mac" { 9 } else { 10 };
    format!("2026-12-25T{hour:02}:{turn:02}:{second:02}Z")
}

fn claude_log(turns: Turns<'_>) -> Vec<String> {
    turns
        .iter()
        .flat_map(|(place, turn)| {
            let id = format!("{place}{turn}");
            let (asked, answered, ended) = (at(place, *turn, 0), at(place, *turn, 5), at(place, *turn, 9));
            [
                format!(r#"{{"type":"user","uuid":"u{id}","sessionId":"{SESSION}","timestamp":"{asked}","message":{{"role":"user","content":"go"}}}}"#),
                format!(r#"{{"type":"assistant","uuid":"a{id}","sessionId":"{SESSION}","timestamp":"{answered}","message":{{"id":"m{id}","model":"claude-opus-5-6","content":[{{"type":"tool_use","id":"t{id}","name":"Bash","input":{{}}}}],"usage":{{"input_tokens":100,"output_tokens":0}}}}}}"#),
                format!(r#"{{"type":"system","subtype":"turn_duration","uuid":"d{id}","sessionId":"{SESSION}","timestamp":"{ended}","durationMs":9000}}"#),
            ]
        })
        .collect()
}

/// One process's running total, more than the 100 tokens of each call in
/// the log.
fn claude_total(start: u8, input: u32) -> String {
    format!(
        r#"{{"type":"cost-state","sessionId":"{SESSION}","startTime":{start},"modelUsage":{{"claude-opus-5-6":{{"inputTokens":{input},"outputTokens":0}}}}}}"#
    )
}

fn codex_log(turns: Turns<'_>) -> Vec<String> {
    let mut lines = vec![format!(
        r#"{{"timestamp":"2026-12-25T09:00:00Z","type":"session_meta","payload":{{"id":"{SESSION}","cwd":"/x","model_provider":"openai"}}}}"#
    )];
    for (place, turn) in turns {
        let id = format!("{place}{turn}");
        let (called, answered, ended) = (
            at(place, *turn, 3),
            at(place, *turn, 5),
            at(place, *turn, 9),
        );
        let usage =
            r#"{"input_tokens":100,"cached_input_tokens":0,"output_tokens":0,"total_tokens":100}"#;
        lines.extend([
            format!(r#"{{"timestamp":"{called}","type":"response_item","payload":{{"type":"function_call","name":"apply_patch","call_id":"c{id}"}}}}"#),
            format!(r#"{{"timestamp":"{answered}","type":"token_usage_record","payload":{{"thread_id":"{SESSION}","response_id":"r{id}","usage":{usage}}}}}"#),
            format!(r#"{{"timestamp":"{ended}","type":"event_msg","payload":{{"type":"task_complete","turn_id":"{id}","duration_ms":9000}}}}"#),
        ]);
    }
    lines
}

fn claude_of(here: &[String], there: &[String]) -> Collection {
    let (mac, server) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    let log = format!("project/{SESSION}.jsonl");
    write(mac.path(), &log, here);
    write(server.path(), &log, there);
    let stats = &mut ScanStats::default();
    let from_there = claude::parse_root(server.path(), None, false, UtcOffset::UTC, stats);
    claude::collect_with(mac.path(), None, false, UtcOffset::UTC, renamed(from_there))
}

fn codex_of(here: &[String], there: &[String]) -> Collection {
    let (mac, server) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    let log = format!("sessions/2026/12/25/rollout-2026-12-25T09-00-00-{SESSION}.jsonl");
    write(mac.path(), &log, here);
    write(server.path(), &log, there);
    let stats = &mut ScanStats::default();
    let sessions = server.path().join("sessions");
    let from_there = codex::parse_root(&sessions, None, false, UtcOffset::UTC, stats);
    codex::collect_with(
        &mac.path().join("sessions"),
        None,
        false,
        UtcOffset::UTC,
        renamed(from_there),
    )
}

/// A record tells whose it is, not which files it was read from.
fn renamed(files: Vec<ParsedFile>) -> Vec<ParsedFile> {
    files
        .into_iter()
        .map(|(_, events)| ("server".into(), events))
        .collect()
}

/// Calls, tokens, tools and finished turns.
fn counts(collection: &Collection) -> [u64; 4] {
    let calls: Vec<_> = collection
        .usage_events
        .iter()
        .filter(|event| event.granularity == UsageGranularity::Call)
        .collect();
    let turns: BTreeSet<_> = collection
        .duration_events
        .iter()
        .map(|event| event.timestamp)
        .collect();
    assert_eq!(turns.len(), collection.duration_events.len(), "each once");
    [
        calls.len() as u64,
        calls.iter().map(|event| event.usage.token_volume()).sum(),
        collection.tool_events.len() as u64,
        turns.len() as u64,
    ]
}

#[test]
fn a_copied_session_counts_once_and_what_followed_is_added() {
    let everywhere = [START, MORE_HERE].concat();
    for (here, there, turns) in [
        (START.to_vec(), START.to_vec(), 3),
        (START.to_vec(), [START, MORE_THERE].concat(), 6),
        ([START, MORE_HERE].concat(), START.to_vec(), 5),
        (everywhere, [START, MORE_THERE].concat(), 8),
    ] {
        let expected = [turns, turns * 100, turns, turns];
        let claude = claude_of(&claude_log(&here), &claude_log(&there));
        assert_eq!(counts(&claude), expected, "claude: {here:?} and {there:?}");
        let codex = codex_of(&codex_log(&here), &codex_log(&there));
        assert_eq!(counts(&codex), expected, "codex: {here:?} and {there:?}");
    }
}

fn uncounted(here: &[String], there: &[String]) -> u64 {
    claude_of(here, there)
        .usage_events
        .iter()
        .filter(|event| event.granularity == UsageGranularity::Remainder)
        .map(|event| event.usage.token_volume())
        .sum()
}

/// The part of a running total that has no calls to show for it follows the
/// session to the machine it went on on, whether the process there carried
/// the total on, started again from zero or has written none yet.
#[test]
fn uncounted_usage_follows_a_session_carried_over() {
    let here = [claude_log(START), vec![claude_total(1, 300 + 150)]].concat();
    let went_on = [here.clone(), claude_log(MORE_THERE)].concat();
    for (total_there, expected) in [
        (None, 150),
        (Some(claude_total(2, 600 + 150 + 70)), 150 + 70),
        (Some(claude_total(2, 300 + 70)), 150 + 70),
    ] {
        let there = [went_on.clone(), total_there.into_iter().collect()].concat();
        assert_eq!(uncounted(&here, &there), expected);
        assert_eq!(uncounted(&there, &here), expected, "the other way round");
    }
}
