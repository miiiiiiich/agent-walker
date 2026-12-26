//! `agent-walker add` and `remove`, and what the added machines bring to a
//! report.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Result, bail};
use time::UtcOffset;

use super::ANALYSIS_WINDOW_DAYS;
use super::collect::Elsewhere;
use super::waiting::waiting;
use crate::analyzer::summarize;
use crate::collector::{ParsedFile, claude, codex};
use crate::format::{format_count, format_tokens};
use crate::machines::{
    Failure, Fetcher, Folder, Login, Name, Record, Running, Stage, Store, WINDOW_DAYS,
};
use crate::model::{Collection, Machine, Summary};
use crate::printed;
use crate::timestamp::now_local;

pub(super) fn add(name: &Name, offset: UtcOffset) -> Result<()> {
    let fetcher = Fetcher::new(Store::open()?, offset, Running::default())?;
    let record = match fetched(&fetcher, name) {
        Ok(record) => record,
        Err(Failure::Unusable(reason)) => bail!("{name} was not added: {reason}"),
        // With what it said, unless that went to the terminal by itself.
        Err(failure) => {
            if let Failure::Offline(said) = failure {
                for line in said {
                    printed::eprint_text(&format!("{line}\n"))?;
                }
            }
            bail!("{name} was not added. `ssh {name}` has to work first")
        }
    };
    let files = record.unreadable();
    let summary = summary_of(record, offset);
    let mut text = format!(
        "{name}: added. {} sessions, {} tokens in the last {ANALYSIS_WINDOW_DAYS} days\n",
        format_count(summary.sessions),
        format_tokens(summary.total_usage.token_volume()),
    );
    if files > 0 {
        writeln!(text, "{}", unreadable(files))?;
    }
    printed::print_text(&text)
}

fn unreadable(files: usize) -> String {
    format!(
        "{} of its log files or folders could not be read and are not counted",
        format_count(files)
    )
}

pub(super) fn remove(name: &Name) -> Result<()> {
    let store = Store::open()?;
    if store.remove(name)? {
        return printed::print_text(&format!(
            "{name}: removed. Its record is deleted from this machine\n"
        ));
    }
    let added: Vec<_> = store.names().iter().map(ToString::to_string).collect();
    if added.is_empty() {
        bail!("{name} is not added; no machine is");
    }
    bail!("{name} is not added. Added: {}", added.join(", "))
}

/// The added machines' records, and what the screen says about each.
pub(super) fn kept() -> (Vec<Machine>, Elsewhere) {
    let mut machines = Vec::new();
    let mut elsewhere = Elsewhere::default();
    let Ok(store) = Store::open() else {
        return (machines, elsewhere);
    };
    for name in store.names() {
        let kept = store.load(name);
        let mut taken_at = None;
        let mut unreadable = 0;
        if let Some((at, record)) = kept.taken {
            taken_at = Some(at);
            unreadable = record.unreadable();
            elsewhere.claude.extend(files(&kept.name, record.claude));
            elsewhere.codex.extend(files(&kept.name, record.codex));
        }
        machines.push(Machine {
            name: kept.name.to_string(),
            taken_at,
            refused: kept.refused,
            unreadable,
        });
    }
    (machines, elsewhere)
}

fn files(name: &Name, folder: Folder) -> impl Iterator<Item = ParsedFile> {
    let name = PathBuf::from(name.as_str());
    folder
        .files
        .into_iter()
        .map(move |events| (name.clone(), Some(events)))
}

fn summary_of(record: Record, offset: UtcOffset) -> Summary {
    // No folder of this machine: only what the other one sent.
    let nowhere = Path::new("");
    let name = PathBuf::new();
    let from = |folder: Folder| -> Vec<ParsedFile> {
        folder
            .files
            .into_iter()
            .map(|events| (name.clone(), Some(events)))
            .collect()
    };
    let collections = [
        claude::collect_with(nowhere, None, false, offset, from(record.claude)),
        codex::collect_with(nowhere, None, false, offset, from(record.codex)),
    ];
    summarize(
        &Collection::combined(name.clone(), &collections),
        now_local(offset),
        ANALYSIS_WINDOW_DAYS,
        offset,
    )
}

/// `ssh` does not tell when it is about to ask something, and a line that keeps
/// moving would run over the question. So the login is tried without questions
/// first, and again, under a line that stands still, only if that is refused.
fn fetched(fetcher: &Fetcher, name: &Name) -> Result<Record, Failure> {
    let line = |doing: Option<&str>, since: Duration| {
        doing.map(|doing| format!("{name}: {doing}… {}s", since.as_secs()))
    };
    if !printed::can_redraw() {
        return fetcher.add(name, Login::Asking, &|_| {});
    }
    let first = Some(Stage::Connecting.doing());
    let quiet = waiting(Duration::ZERO, first, line, |now| {
        fetcher.add(name, Login::Quiet, &|stage| now(Some(stage.doing())))
    });
    if !matches!(quiet, Err(Failure::Refused)) {
        return quiet;
    }
    _ = printed::eprint_text(&format!("{name}: connecting…\n"));
    waiting(Duration::ZERO, None, line, |now| {
        fetcher.add(name, Login::Asking, &|stage| {
            now((stage >= Stage::Preparing).then(|| stage.doing()));
        })
    })
}

/// What of the added machines the printed numbers lack. Left unsaid, a rank
/// that fell after an update, or days before a record begins, read as less use.
pub(super) fn missing(machines: &[Machine], days: u16) -> String {
    let mut lines = String::new();
    for machine in machines {
        let name = &machine.name;
        if machine.taken_at.is_none() {
            let again = if machine.refused {
                format!("run `agent-walker add {name}`")
            } else {
                "open agent-walker".to_owned()
            };
            _ = writeln!(
                lines,
                "{name}: not counted. This version cannot read its record; {again} to read it again"
            );
            continue;
        }
        if days > WINDOW_DAYS {
            _ = writeln!(
                lines,
                "{name}: only its last {WINDOW_DAYS} days are counted"
            );
        }
        if machine.unreadable > 0 {
            _ = writeln!(lines, "{name}: {}", unreadable(machine.unreadable));
        }
    }
    lines
}

#[cfg(test)]
mod tests {
    use std::slice;

    use time::macros::datetime;
    use time::{OffsetDateTime, PrimitiveDateTime};

    use super::*;
    use crate::collector::one_of_each;

    #[test]
    fn printed_numbers_say_which_machines_they_lack() {
        let machine = |name: &str, taken_at| Machine {
            name: name.to_owned(),
            taken_at,
            refused: false,
            unreadable: 0,
        };
        let read = machine("server", Some(OffsetDateTime::UNIX_EPOCH));
        let unread = machine("mac-mini", None);
        assert_eq!(missing(slice::from_ref(&read), WINDOW_DAYS), "");
        assert_eq!(
            missing(slice::from_ref(&read), 90),
            "server: only its last 61 days are counted\n"
        );
        let partly = Machine {
            unreadable: 1200,
            ..read.clone()
        };
        assert_eq!(
            missing(&[partly], 30),
            "server: 1,200 of its log files or folders could not be read and are not counted\n"
        );
        let refused = Machine {
            refused: true,
            ..unread.clone()
        };
        assert!(missing(&[read, unread], 30).contains("; open agent-walker"));
        assert!(missing(&[refused], 30).contains("`agent-walker add mac-mini`"));
    }

    /// The other machine may be compromised, and what it sends skips the
    /// bounds a log line is held to.
    #[test]
    fn a_record_with_impossible_numbers_does_not_break_the_report() {
        for at in [
            PrimitiveDateTime::MIN.assume_utc(),
            datetime!(2026-12-25 05:03:11 UTC),
            PrimitiveDateTime::MAX.assume_utc(),
        ] {
            let mut events = one_of_each();
            let call = &mut events.usage_events[0].event;
            call.timestamp = Some(at);
            call.usage.input_tokens = u64::MAX;
            call.usage.output_tokens = u64::MAX;
            call.usage.cache_read_input_tokens = u64::MAX;
            let turn = &mut events.duration_events[0].event;
            turn.timestamp = Some(at);
            turn.duration_ms = u64::MAX;
            turn.model_ms = Some(u64::MAX);
            events.pace_events[0].event.gap_ms = u64::MAX;
            events.session_touches[0].timestamp = at;
            events.tool_events[0].event.timestamp = Some(at);
            events.rate_limit_samples[0].event.timestamp = at;
            events.rate_limit_samples[0].event.used_percent = f64::NAN;
            events.lines_seen = usize::MAX;
            let folder = || Folder {
                found: true,
                files: vec![events.clone(), events.clone()],
                unreadable: usize::MAX,
            };
            let record = Record {
                claude: folder(),
                codex: folder(),
                ..Record::default()
            };
            assert!(summary_of(record, UtcOffset::UTC).sessions <= 1);
        }
    }
}
