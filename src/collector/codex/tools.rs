use std::collections::{HashMap, HashSet};
use std::path::Path;

use serde_json::Value;
use time::OffsetDateTime;

use crate::collector::ident::ident;
use crate::collector::json::parse_bounded;
use crate::collector::{FileEvents, KeyedToolEvent, log_name};
use crate::model::ToolEvent;

use super::fork::Origin;
use super::string_path;

/// Leading tokens a command is resolved from. The command sits among the
/// first few (after `env`, assignments or a shell's `-c`), so the rest is
/// never split: a 48 MiB `cmd` of `a a a …` became ~25M owned strings.
const MAX_COMMAND_TOKENS: usize = 64;

const RUN_PREFIXES: [&str; 4] = ["env", "sudo", "time", "nice"];

/// Code Mode's `exec` runs a script, and each shell command the script
/// starts is an `item_completed` `CommandExecution` that names no call. The
/// first command names the latest `exec` and each later one counts as its
/// own tool, so an `exec` that started no shell command stays `exec`.
#[derive(Default)]
pub(super) struct ToolState {
    /// The latest `exec`'s key in `execs`.
    latest_exec: Option<String>,
    /// Each `exec`'s first tool event in this file, by its key, and whether a
    /// command has named it yet. A replayed `exec` call goes back to it: given
    /// a fresh slot, the next command renamed the replay's copy, which the
    /// merge drops for the first.
    execs: HashMap<String, (usize, bool)>,
    /// Ids a `CommandExecution` item adds nothing under: a shell function
    /// call's item reuses its call id, already counted under its command, and
    /// an item that already named a command. A replay of the command that
    /// named an `exec` added a second tool under its own id.
    counted: HashSet<String>,
}

#[expect(
    clippy::too_many_arguments,
    reason = "Per-line parse context; bundling into a struct adds noise for one caller."
)]
pub(super) fn collect_tool_event(
    value: &Value,
    timestamp: Option<OffsetDateTime>,
    session_id: Option<&String>,
    origin: &Origin,
    path: &Path,
    line_index: usize,
    state: &mut ToolState,
    events: &mut FileEvents,
) {
    match value.get("type").and_then(Value::as_str) {
        Some("response_item") => {}
        Some("event_msg") => {
            collect_command_item(
                value, timestamp, session_id, origin, path, line_index, state, events,
            );
            return;
        }
        _ => return,
    }
    let Some(raw_name) = string_path(value, &["payload", "name"]) else {
        return;
    };
    // Codex runs most reads and writes through a generic shell wrapper
    // (`exec_command` etc., usually `bash -lc "..."`); resolving the wrapper to
    // the real command basename lets the tool list show `grep`/`cargo` instead of
    // one undifferentiated "exec" bucket.
    let is_shell_call = is_shell_wrapper(&raw_name);
    let is_code_mode_exec = raw_name == "exec"
        && string_path(value, &["payload", "type"]).as_deref() == Some("custom_tool_call");
    let tool_name = if is_shell_call {
        exec_command_basename(value).unwrap_or(raw_name)
    } else {
        raw_name
    };
    let call_id = string_path(value, &["payload", "call_id"]);
    if is_shell_call && let Some(call_id) = &call_id {
        state.counted.insert(call_id.clone());
    }
    let key = call_id.unwrap_or_else(|| fallback_key(path, line_index, &tool_name));
    if is_code_mode_exec {
        state
            .execs
            .entry(key.clone())
            .or_insert((events.tool_events.len(), false));
        state.latest_exec = Some(key.clone());
    }
    events.tool_events.push(KeyedToolEvent {
        key: Some(key),
        event: ToolEvent {
            timestamp,
            session_id: session_id.cloned(),
            tool_name,
            subagent_type: None,
            source_kind: origin.source_kind(),
        },
    });
}

#[expect(
    clippy::too_many_arguments,
    reason = "Per-line parse context; bundling into a struct adds noise for one caller."
)]
fn collect_command_item(
    value: &Value,
    timestamp: Option<OffsetDateTime>,
    session_id: Option<&String>,
    origin: &Origin,
    path: &Path,
    line_index: usize,
    state: &mut ToolState,
    events: &mut FileEvents,
) {
    let Some(payload) = value.get("payload") else {
        return;
    };
    if payload.get("type").and_then(Value::as_str) != Some("item_completed") {
        return;
    }
    let Some(item) = payload.get("item") else {
        return;
    };
    if item.get("type").and_then(Value::as_str) != Some("CommandExecution") {
        return;
    }
    // A command the person ran from the composer is not the model's tool.
    if item.get("source").and_then(Value::as_str) == Some("user_shell") {
        return;
    }
    let item_id = string_path(item, &["id"]);
    if item_id
        .as_ref()
        .is_some_and(|id| state.counted.contains(id))
    {
        return;
    }
    let Some(tool_name) = item
        .get("command")
        .and_then(command_name)
        .or_else(|| item.pointer("/parsed_cmd/0/cmd").and_then(command_name))
    else {
        return;
    };
    // Settled once it names a command, with or without an `exec` to count
    // under: an item that named none, settled, dropped a later copy that did,
    // and one from before any `exec`, left open, named the next on a replay.
    if let Some(id) = &item_id {
        state.counted.insert(id.clone());
    }
    let Some((exec_index, named)) = state
        .latest_exec
        .as_ref()
        .and_then(|key| state.execs.get_mut(key))
    else {
        return;
    };
    if !*named && let Some(exec) = events.tool_events.get_mut(*exec_index) {
        exec.event.tool_name = tool_name;
        *named = true;
        return;
    }
    let key = item_id.unwrap_or_else(|| fallback_key(path, line_index, &tool_name));
    events.tool_events.push(KeyedToolEvent {
        key: Some(key),
        event: ToolEvent {
            timestamp,
            session_id: session_id.cloned(),
            tool_name,
            subagent_type: None,
            source_kind: origin.source_kind(),
        },
    });
}

fn fallback_key(path: &Path, line_index: usize, tool_name: &str) -> String {
    format!(
        "{}:{}:{}",
        log_name(path),
        line_index.saturating_add(1),
        tool_name
    )
}

fn is_shell_wrapper(name: &str) -> bool {
    matches!(
        name,
        "exec_command" | "shell" | "local_shell" | "unified_exec"
    )
}

fn exec_command_basename(value: &Value) -> Option<String> {
    // Command text, not an id, so not held to the id bound (`string_path`).
    let arguments = value
        .pointer("/payload/arguments")
        .and_then(Value::as_str)?;
    // JSON inside a string, so the line's own structure count never saw it.
    let parsed = parse_bounded(arguments)?;
    command_name(parsed.get("command").or_else(|| parsed.get("cmd"))?)
}

/// The basename of the program a command runs, from an argv array or a
/// command line.
fn command_name(command: &Value) -> Option<String> {
    let tokens = command_tokens(command)?;
    basename(effective_command(&tokens)?)
}

fn command_tokens(command: &Value) -> Option<Vec<&str>> {
    let tokens: Vec<&str> = match command {
        Value::Array(items) => items
            .iter()
            .filter_map(Value::as_str)
            .take(MAX_COMMAND_TOKENS)
            .collect(),
        Value::String(text) => shell_words(text).take(MAX_COMMAND_TOKENS).collect(),
        Value::Null | Value::Bool(_) | Value::Number(_) | Value::Object(_) => return None,
    };
    (!tokens.is_empty()).then_some(tokens)
}

/// Split only outside quotes and brackets: of `NOTE="a b" cargo test`, `b"`
/// read as the program.
fn shell_words(command: &str) -> impl Iterator<Item = &str> {
    let mut quote = None;
    let mut depth = 0_usize;
    let mut escaped = false;
    command
        .split(move |ch: char| {
            if escaped {
                escaped = false;
                // A command continued on the next line.
                return ch == '\n' && quote.is_none() && depth == 0;
            }
            match (quote, ch) {
                (Some('"') | None, '\\') => escaped = true,
                (Some(open), _) if ch == open => quote = None,
                (None, '"' | '\'') => quote = Some(ch),
                (None, '(' | '{') => depth = depth.saturating_add(1),
                (None, ')' | '}') => depth = depth.saturating_sub(1),
                _ => {}
            }
            let between_words = matches!(ch, ' ' | '\t' | '\n' | ';' | '&' | '|');
            quote.is_none() && depth == 0 && between_words
        })
        .filter(|word| !matches!(*word, "" | "\\"))
}

fn is_shell_command_flag(token: &str) -> bool {
    token.starts_with('-') && !token.starts_with("--") && token.contains('c')
}

fn is_var_assignment(token: &str) -> bool {
    let Some((name, _)) = token.split_once('=') else {
        return false;
    };
    let mut chars = name.chars();
    matches!(chars.next(), Some(first) if first == '_' || first.is_ascii_alphabetic())
        && chars.all(|ch| ch == '_' || ch.is_ascii_alphanumeric())
}

fn effective_command<'src>(tokens: &[&'src str]) -> Option<&'src str> {
    let first = tokens.first()?;
    let is_shell = matches!(
        basename(first).as_deref(),
        Some("bash" | "sh" | "zsh" | "dash")
    );
    if is_shell && let Some(script) = shell_script(tokens) {
        return trim_quotes(script).split_whitespace().next();
    }

    for token in tokens {
        let bare = trim_quotes(token);
        if is_var_assignment(bare) {
            if is_cut_short(bare) {
                return None;
            }
        } else if !RUN_PREFIXES.contains(&bare.rsplit('/').next().unwrap_or(bare)) {
            return Some(bare);
        }
    }
    None
}

/// Whether the value goes on past what `shell_words` took for its end: on the
/// next line, or in a form it does not follow, such as quotes inside quotes.
/// What comes next is then no program.
fn is_cut_short(assignment: &str) -> bool {
    let unbalanced = |text: &str| {
        [('(', ')'), ('{', '}')]
            .iter()
            .any(|&(open, close)| text.matches(open).count() != text.matches(close).count())
    };
    assignment.ends_with('\\')
        || assignment.contains('`')
        || assignment.contains("$'")
        || unbalanced(assignment)
        || assignment.split('"').skip(1).step_by(2).any(unbalanced)
}

/// What `-c` is given, among the options before a script file or a comment.
fn shell_script<'src>(tokens: &[&'src str]) -> Option<&'src str> {
    let mut words = tokens.iter().skip(1);
    while let Some(option) = words.next().filter(|word| word.starts_with('-')) {
        if is_shell_command_flag(option) {
            return words.next().copied();
        }
        // `-o pipefail`
        if option.ends_with('o') {
            words.next();
        }
    }
    None
}

const fn ends_a_shell_word(ch: char) -> bool {
    matches!(
        ch,
        '<' | '>' | '|' | '&' | ';' | '(' | ')' | '$' | '`' | '"' | '\''
    )
}

fn trim_quotes(token: &str) -> &str {
    for quote in ['"', '\''] {
        if let Some(inner) = token
            .strip_prefix(quote)
            .and_then(|rest| rest.strip_suffix(quote))
        {
            return inner;
        }
    }
    token
}

fn basename(command: &str) -> Option<String> {
    let command = trim_quotes(command);
    if command.is_empty() || command.starts_with(['(', '#']) || command.contains('=') {
        return None;
    }
    // `cat<notes.txt` and `cd;` are one word to a whitespace split. Whatever
    // the shell would cut off there is not the program, and may be a file name.
    let program = command.split(ends_a_shell_word).next()?;
    let base = program.rsplit(['/', '\\']).next()?;
    let base = base.split(char::is_whitespace).next()?;
    (!base.is_empty())
        .then_some(base)
        .and_then(ident)
        .map(ToOwned::to_owned)
}

#[cfg(test)]
mod tests {
    use std::fs;

    use tempfile::TempDir;
    use time::UtcOffset;

    use crate::collector::codex::collect;
    use crate::collector::codex::tests::write_lines;
    use crate::collector::json::tests::over_structured_line;
    use crate::model::Collection;

    const META: &str = r#"{"timestamp":"2026-06-01T00:00:00Z","type":"session_meta","payload":{"id":"s1","model_provider":"openai"}}"#;

    fn exec(call: &str) -> String {
        format!(
            r#"{{"timestamp":"2026-06-01T00:00:01Z","type":"response_item","payload":{{"type":"custom_tool_call","call_id":"{call}","name":"exec","input":"run()"}}}}"#
        )
    }

    fn command_item(id: &str, command: &str) -> String {
        format!(
            r#"{{"timestamp":"2026-06-01T00:00:02Z","type":"event_msg","payload":{{"type":"item_completed","thread_id":"s1","turn_id":"t1","item":{{"type":"CommandExecution","id":"{id}","source":"unified_exec_startup",{command}}}}}}}"#
        )
    }

    fn zsh(script: &str) -> String {
        format!(r#""command":["/bin/zsh","-lc","{script}"]"#)
    }

    fn tool_names(collection: &Collection) -> Vec<&str> {
        collection
            .tool_events
            .iter()
            .map(|event| event.tool_name.as_str())
            .collect()
    }

    #[test]
    fn decomposes_exec_command_to_real_command_basename() {
        let temp = TempDir::new().expect("test tempdir should be created");
        let day = temp.path().join("2026/06/01");
        fs::create_dir_all(&day).expect("test dirs should be created");
        let exec = |call: &str, args: &str| {
            format!(
                r#"{{"timestamp":"2026-06-01T00:00:00Z","type":"response_item","payload":{{"type":"function_call","call_id":"{call}","name":"exec_command","arguments":{args}}}}}"#,
            )
        };
        let arg = |inner: &str| serde_json::Value::String(inner.to_owned()).to_string();
        let mut body = String::from(META);
        body.push('\n');
        for (call, inner) in [
            ("c1", r#"{"command":["bash","-lc","grep -rn foo src"]}"#),
            ("c2", r#"{"command":["cargo","build"]}"#),
            ("c3", "not json"),
            ("c4", r#"{"command":["/usr/bin/cat","README.md"]}"#),
            ("c5", r#"{"command":["bash","-c","grep x"]}"#),
            ("c6", r#"{"command":["sudo","cargo","build"]}"#),
            ("c7", r#"{"command":["env","FOO=1","grep","x"]}"#),
            ("c8", r#"{"command":["bash","--norc","-lc","cat y"]}"#),
            ("c9", r#"{"cmd":"ls -la"}"#),
        ] {
            body.push_str(&exec(call, &arg(inner)));
            body.push('\n');
        }
        fs::write(day.join("rollout-session.jsonl"), body).expect("fixture should be written");

        let collection = collect(temp.path(), None, false, UtcOffset::UTC);

        assert_eq!(
            tool_names(&collection),
            vec![
                "grep",         // bash -lc "grep -rn foo src"
                "cargo",        // cargo build
                "exec_command", // non-JSON args -> wrapper fallback
                "cat",          // /usr/bin/cat -> basename
                "grep",         // bash -c "grep x"
                "cargo",        // sudo cargo build -> skip the sudo prefix
                "grep",         // env FOO=1 grep x -> skip env + assignment
                "cat",          // bash --norc -lc "cat y" -> --norc is not the -c flag
                "ls",           // {"cmd":"ls -la"} -> cmd fallback field
            ]
        );
    }

    /// A name shown and sent to other machines is the program's: what the
    /// shell reads as the next word may be a file name.
    #[test]
    fn a_tool_is_named_by_its_program_alone() {
        for (command, name) in [
            ("cat<private-notes.txt", "cat"),
            ("cat\u{a0}private-notes.txt", "cat"),
            ("pwd;ls", "pwd"),
            ("date;", "date"),
            ("/opt/tools/deploy>log.txt", "deploy"),
            ("NOTE=1;cat private.txt", "cat"),
            ("NOTE=1&&cat private.txt", "cat"),
            ("NOTE=a\u{a0}b cargo test", "cargo"),
            ("NOTE=a\rb cargo test", "cargo"),
            ("env> private.txt", "env"),
            ("HOME=${TMP} LEVEL=\"debug\" cargo test", "cargo"),
            (r#"NOTE="a private meeting" cargo test"#, "cargo"),
            (r#"NOTE="a \" private meeting" cargo test"#, "cargo"),
            (r"NOTE='a \' cargo test", "cargo"),
            ("AUTH=$(printf 'private' | base64) cargo test", "cargo"),
            ("TITLE=${TITLE:-Review private} ./publish.sh", "publish.sh"),
            ("bash -euo pipefail -c 'cargo test'", "cargo"),
            ("RUST_LOG=debug \\\n  cargo test", "cargo"),
            ("bash scripts/test.sh # or -c private.yaml", "bash"),
            ("bash -euo pipefail -c 'cargo test'", "cargo"),
            (r"C:\Windows\System32\cmd.exe", "cmd.exe"),
        ] {
            let named = super::command_name(&serde_json::json!(command));
            assert_eq!(named.as_deref(), Some(name), "{command}");
        }
        let argv = serde_json::json!(["/home/me/private work/bin/cargo", "test"]);
        assert_eq!(super::command_name(&argv).as_deref(), Some("cargo"));
        for unnamed in [
            "$(which private)",
            "(cd private && cargo test)",
            "#private note",
            "NOTE=1 \\\n#private-ticket\ncargo test",
            r#"NOTE="`printf "%s private" x`" cargo test"#,
            r#"NOTE="$(printf "%s private" x)" cargo test"#,
            r#"NOTE="$(printf "1) private")" cargo test"#,
            r"BODY=$'It\'s private pricing.' ./publish.sh",
            "NO_PROXY=localhost,\\\nprivate.example.com pytest",
        ] {
            let named = super::command_name(&serde_json::json!(unnamed));
            assert_eq!(named, None, "{unnamed}");
        }
    }

    /// Code Mode's `exec` names no command; the shell commands it starts are
    /// `CommandExecution` items. A shell function call's own item, a command
    /// run from the composer, and one before any `exec` add nothing.
    #[test]
    fn code_mode_exec_counts_the_shell_commands_it_started() {
        let temp = TempDir::new().expect("test tempdir should be created");
        let command = |id: &str, source: &str, command: &str| {
            format!(
                r#"{{"timestamp":"2026-06-01T00:00:02Z","type":"event_msg","payload":{{"type":"item_completed","thread_id":"s1","turn_id":"t1","started_at_ms":1,"completed_at_ms":2,"item":{{"type":"CommandExecution","id":"{id}","source":"{source}",{command}}}}}}}"#
            )
        };
        let lines = [
            META.to_owned(),
            command("exec-0", "unified_exec_startup", &zsh("pwd")),
            r#"{"timestamp":"2026-06-01T00:00:01Z","type":"response_item","payload":{"type":"function_call","call_id":"c1","name":"exec_command","arguments":"{\"cmd\":\"ls -la\"}"}}"#.to_owned(),
            command("c1", "unified_exec_startup", &zsh("ls -la")),
            exec("e1"),
            command("exec-a", "unified_exec_startup", &zsh("rg foo src")),
            command("exec-b", "unified_exec_startup", &zsh("cargo test")),
            exec("e2"),
            command("exec-u", "user_shell", &zsh("git status")),
            exec("e3"),
            command(
                "exec-c",
                "unified_exec_startup",
                r#""command":42,"parsed_cmd":[{"type":"read","cmd":"cat README.md"}]"#,
            ),
        ];
        write_lines(&temp.path().join("rollout-s1.jsonl"), &lines);

        let collection = collect(temp.path(), None, false, UtcOffset::UTC);

        assert_eq!(
            tool_names(&collection),
            vec!["ls", "rg", "cargo", "exec", "cat"]
        );
    }

    /// A command item written again counts once: the first command names the
    /// `exec`, so its replay neither adds a tool under its own id nor names
    /// the next `exec`, and a command from before any `exec` stays outside.
    #[test]
    fn a_replayed_command_counts_once() {
        let temp = TempDir::new().expect("test tempdir should be created");
        let command = |id: &str, script: &str| command_item(id, &zsh(script));
        let lines = [
            META.to_owned(),
            command("exec-0", "pwd"),
            exec("e1"),
            command("exec-a", "rg foo src"),
            command("exec-a", "rg foo src"),
            command("exec-b", "cargo test"),
            command("exec-b", "cargo test"),
            exec("e2"),
            command("exec-0", "pwd"),
            command("exec-a", "rg foo src"),
        ];
        write_lines(&temp.path().join("rollout-s1.jsonl"), &lines);

        let collection = collect(temp.path(), None, false, UtcOffset::UTC);

        assert_eq!(tool_names(&collection), vec!["rg", "cargo", "exec"]);
    }

    /// An item that names no command adds nothing, so a later copy of it that
    /// does still counts.
    #[test]
    fn a_command_item_without_a_command_does_not_settle_its_id() {
        let temp = TempDir::new().expect("test tempdir should be created");
        let lines = [
            META.to_owned(),
            exec("e1"),
            command_item("exec-a", &zsh("ls")),
            command_item("exec-c", r#""command":42"#),
            command_item("exec-c", &zsh("rg foo src")),
        ];
        write_lines(&temp.path().join("rollout-s1.jsonl"), &lines);

        let collection = collect(temp.path(), None, false, UtcOffset::UTC);

        assert_eq!(tool_names(&collection), vec!["ls", "rg"]);
    }

    /// An `exec` call written again goes back to its first tool event: a
    /// command after the replay is the call's next command, not its first.
    #[test]
    fn a_replayed_exec_call_keeps_its_named_tool() {
        let temp = TempDir::new().expect("test tempdir should be created");
        let command = |id: &str, script: &str| command_item(id, &zsh(script));
        let replayed = [
            META.to_owned(),
            exec("e1"),
            command("exec-a", "rg foo src"),
            exec("e1"),
            command("exec-a", "rg foo src"),
        ];
        for (lines, expected) in [
            (replayed.to_vec(), vec!["rg"]),
            (
                [replayed.as_slice(), &[command("exec-b", "cargo test")]].concat(),
                vec!["rg", "cargo"],
            ),
        ] {
            write_lines(&temp.path().join("rollout-s1.jsonl"), &lines);

            let collection = collect(temp.path(), None, false, UtcOffset::UTC);

            assert_eq!(tool_names(&collection), expected);
        }
    }

    /// Arguments are JSON inside a string, invisible to the line's own
    /// structure count, so they are bounded again when parsed.
    #[test]
    fn over_structured_arguments_fall_back_to_the_wrapper() {
        let temp = TempDir::new().expect("test tempdir should be created");
        let inner = format!(r#"{{"command":["ls"],"pad":{}}}"#, over_structured_line());
        let line = format!(
            r#"{{"timestamp":"2026-06-01T00:00:00Z","type":"response_item","payload":{{"type":"function_call","call_id":"c1","name":"exec_command","arguments":{}}}}}"#,
            serde_json::Value::String(inner)
        );
        fs::write(temp.path().join("rollout-s1.jsonl"), line).expect("fixture should be written");

        let collection = collect(temp.path(), None, false, UtcOffset::UTC);

        assert_eq!(collection.tool_events.len(), 1);
        assert_eq!(collection.tool_events[0].tool_name, "exec_command");
    }

    /// Arguments are command text, not an id: a long command still names its
    /// tool.
    #[test]
    fn long_arguments_still_name_the_command() {
        let temp = TempDir::new().expect("test tempdir should be created");
        let script = format!("grep x {}", "y".repeat(4 << 10));
        let inner = serde_json::json!({ "command": ["bash", "-lc", script] }).to_string();
        let line = format!(
            r#"{{"timestamp":"2026-06-01T00:00:00Z","type":"response_item","payload":{{"type":"function_call","call_id":"c1","name":"exec_command","arguments":{}}}}}"#,
            serde_json::Value::String(inner)
        );
        fs::write(temp.path().join("rollout-s1.jsonl"), line).expect("fixture should be written");

        let collection = collect(temp.path(), None, false, UtcOffset::UTC);

        assert_eq!(collection.tool_events[0].tool_name, "grep");
    }

    #[test]
    fn only_the_leading_tokens_are_split() {
        let huge = serde_json::Value::String("a ".repeat(4 << 20));
        let tokens = super::command_tokens(&huge).expect("tokens");
        assert_eq!(tokens.len(), super::MAX_COMMAND_TOKENS);

        let buried = serde_json::Value::String(format!(
            "{}grep x",
            "A=1 ".repeat(super::MAX_COMMAND_TOKENS)
        ));
        let buried_tokens = super::command_tokens(&buried).expect("tokens");
        assert_eq!(super::effective_command(&buried_tokens), None);
    }
}
