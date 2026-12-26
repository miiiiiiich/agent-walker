//! What runs on the other machine and how it answers: lines that start with
//! `MARK`, then the record.

use std::io::{self, BufRead, BufReader, Read, Write};
use std::sync::mpsc::Sender;

use anyhow::Result;

use super::{Heard, Stage};
use crate::printed::clean;

/// Tells this program's lines from whatever a login file there prints.
pub(in crate::machines) const MARK: &str = "agent-walker:";
/// Repeated for as long as it reads.
pub(in crate::machines) const READING: &str = "reading";
/// The rest of the stream is the record.
pub(in crate::machines) const RECORD: &str = "record";
const PLATFORM: &str = "platform ";

const MAX_LINE_BYTES: u64 = 64 * 1024;
const MAX_LINES_BETWEEN_MARKS: usize = 1000;
/// Several times over what a heavy user's window comes to.
const MAX_RECORD_BYTES: u64 = 256 * 1024 * 1024;
const CHUNK_BYTES: usize = 64 * 1024;

/// Run by `sh` whatever the login shell is, and passed in single quotes, so
/// it holds none, and no `!`, backslash or line break: csh and fish read those
/// inside quotes too. The program goes into the home folder because `/tmp`
/// may refuse to run programs, and only that new folder is removed again. Its
/// messages join the marks on one stream, apart from those of `ssh`: read as
/// one, a `Permission denied` from there passed for a refused login.
const SCRIPT: &str = "set -e; umask 077; echo; \
    echo agent-walker:platform $(uname -s) $(uname -m); exec 2>&1; \
    d=$(mktemp -d \"$HOME/.agent-walker.XXXXXX\"); \
    c() { rm -rf \"$d\"; }; trap c EXIT; trap \"exit 1\" HUP INT TERM; \
    gzip -dc > \"$d/agent-walker\"; chmod 700 \"$d/agent-walker\"; \
    nice \"$d/agent-walker\" export --utc-offset ";

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Stop {
    /// The script never spoke.
    Unheard,
    /// The script or the program gave up over there. Its last words, if any.
    There(String),
    /// This side has nothing to send there.
    Here(String),
}

/// Tells of every read, so that a slow line is not taken for a dead one.
struct Watched<'heard, R> {
    stdout: R,
    heard: &'heard Sender<Heard>,
}

impl<R: Read> Read for Watched<'_, R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let read = self.stdout.read(buf)?;
        _ = self.heard.send(Heard::Bytes);
        Ok(read)
    }
}

struct FarSide<R> {
    stdout: R,
    last_words: String,
}

impl<R: BufRead> FarSide<R> {
    fn next_mark(&mut self) -> Option<String> {
        for _ in 0..MAX_LINES_BETWEEN_MARKS {
            let mut line = Vec::new();
            let read = self
                .stdout
                .by_ref()
                .take(MAX_LINE_BYTES)
                .read_until(b'\n', &mut line)
                .ok()?;
            if read == 0 {
                return None;
            }
            let line = String::from_utf8_lossy(&line);
            let line = line.trim();
            if let Some(mark) = line.strip_prefix(MARK) {
                return Some(one_line(mark));
            }
            if !line.is_empty() {
                self.last_words = one_line(line);
            }
        }
        None
    }
}

pub(super) fn command_line(utc_offset_seconds: i32) -> String {
    format!("sh -c '{SCRIPT}{utc_offset_seconds}'")
}

/// The record, once `send` has turned the other side's `uname` into the
/// program to run there.
pub(super) fn converse(
    stdin: impl Write,
    stdout: impl Read,
    send: impl FnOnce(&str) -> Result<Vec<u8>>,
    heard: &Sender<Heard>,
) -> Result<Vec<u8>, Stop> {
    let mut far_side = FarSide {
        stdout: BufReader::with_capacity(CHUNK_BYTES, Watched { stdout, heard }),
        last_words: String::new(),
    };
    let platform = far_side.next_mark().ok_or(Stop::Unheard)?;
    let uname = platform.strip_prefix(PLATFORM).ok_or(Stop::Unheard)?;
    _ = heard.send(Heard::Stage(Stage::Preparing));
    let program = send(uname).map_err(|error| Stop::Here(format!("{error:#}")))?;
    _ = heard.send(Heard::Stage(Stage::Sending));
    // Fails when the script has given up: what it said is read below.
    _ = write(stdin, &program, heard);
    loop {
        match far_side.next_mark().as_deref() {
            Some(READING) => _ = heard.send(Heard::Stage(Stage::Reading)),
            Some(RECORD) => break,
            _ => return Err(Stop::There(far_side.last_words)),
        }
    }
    let mut record = Vec::new();
    match far_side
        .stdout
        .take(MAX_RECORD_BYTES)
        .read_to_end(&mut record)
    {
        Ok(_) => Ok(record),
        Err(_) => Err(Stop::There(far_side.last_words)),
    }
}

/// `stdin` is closed at the end: the script reads the program to there.
fn write(mut stdin: impl Write, program: &[u8], heard: &Sender<Heard>) -> io::Result<()> {
    for chunk in program.chunks(CHUNK_BYTES) {
        stdin.write_all(chunk)?;
        _ = heard.send(Heard::Bytes);
    }
    stdin.flush()
}

/// What the other side says ends up on the terminal.
pub(super) fn one_line(message: &str) -> String {
    let message = message.strip_prefix("Error: ").unwrap_or(message);
    clean(message).chars().take(200).collect()
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;

    use super::*;

    fn conversation(stdout: &str) -> (Result<Vec<u8>, Stop>, Vec<u8>, Vec<Stage>) {
        let (sender, heard) = mpsc::channel();
        let mut sent = Vec::new();
        let answer = converse(
            &mut sent,
            stdout.as_bytes(),
            |uname| Ok(uname.as_bytes().to_vec()),
            &sender,
        );
        drop(sender);
        let stages = heard
            .into_iter()
            .filter_map(|heard| match heard {
                Heard::Stage(stage) => Some(stage),
                Heard::Line(_) | Heard::Bytes | Heard::Ended(_) => None,
            })
            .collect();
        (answer, sent, stages)
    }

    #[test]
    fn a_greeting_before_the_script_is_skipped() {
        let (answer, sent, stages) = conversation(
            "Welcome!\nno line break\nagent-walker:platform Linux x86_64\n\
             agent-walker:reading\nagent-walker:reading\nagent-walker:record\n\nraw\n",
        );
        assert_eq!(answer.unwrap(), b"\nraw\n", "to the last byte");
        assert_eq!(sent, b"Linux x86_64");
        assert_eq!(
            stages,
            [
                Stage::Preparing,
                Stage::Sending,
                Stage::Reading,
                Stage::Reading
            ]
        );
    }

    #[test]
    fn the_last_words_from_there_say_why_it_stopped() {
        for (stdout, expected) in [
            ("", Stop::Unheard),
            ("This account is not available.\n", Stop::Unheard),
            (
                "hello\nagent-walker:platform Linux x86_64\nagent-walker:reading\n\
                 Error: read \u{1b}[31m/home/me/.claude/projects: Permission denied\n",
                Stop::There("read [31m/home/me/.claude/projects: Permission denied".to_owned()),
            ),
        ] {
            assert_eq!(conversation(stdout).0, Err(expected), "{stdout:?}");
        }
    }

    #[test]
    fn what_uname_prints_there_moves_no_cursor_here() {
        let (_, sent, _) = conversation("agent-walker:platform Linux \u{1b}[2Jx86_64\n");
        assert_eq!(sent, b"Linux [2Jx86_64");
    }

    #[test]
    fn a_far_side_that_never_stops_talking_is_left() {
        let endless = "x\n".repeat(MAX_LINES_BETWEEN_MARKS * 2);
        assert_eq!(conversation(&endless).0, Err(Stop::Unheard));
    }

    #[test]
    fn the_script_survives_every_login_shells_quotes() {
        assert!(!SCRIPT.contains(['\'', '!', '\\', '\n']));
    }
}
