//! What crosses from another machine: single calls, tools and turns with
//! their times and ids. `what_crosses` lists every field; a new one fails it
//! until someone decides that it may leave the machine it was read on.

use std::io::{self, BufWriter, IntoInnerError, Read as _, Write};

use anyhow::{Context as _, Result, ensure};
use flate2::Compression;
use flate2::read::GzDecoder;
use flate2::write::GzEncoder;
use serde::{Deserialize, Serialize};

use crate::collector::{CACHE_VERSION, FileEvents};

/// How far back a record reaches: the 30 days on screen and the 30 before
/// them that they are compared with, plus a day for the time zones.
pub(crate) const WINDOW_DAYS: u16 = 61;

/// Several times over what a heavy user's window unpacks to.
const MAX_BYTES: u64 = 512 * 1024 * 1024;

#[derive(Debug, Default, Serialize, Deserialize)]
pub(crate) struct Record {
    /// Events mean what the build that parsed them meant by them.
    pub build: u32,
    pub claude: Folder,
    pub codex: Folder,
}

/// One agent's logs on that machine.
#[derive(Debug, Default, Serialize, Deserialize)]
pub(crate) struct Folder {
    /// `false`: that machine has no such folder, which is not the same as
    /// one that could not be read.
    pub found: bool,
    pub files: Vec<FileEvents>,
    pub unreadable: usize,
}

impl Record {
    pub(super) const fn new(claude: Folder, codex: Folder) -> Self {
        Self {
            build: CACHE_VERSION,
            claude,
            codex,
        }
    }

    pub(crate) const fn unreadable(&self) -> usize {
        self.claude.unreadable.saturating_add(self.codex.unreadable)
    }

    pub(super) fn pack(&self, out: impl Write) -> Result<()> {
        // Buffered: the encoder hands over a few bytes at a time, and
        // compressing each lot on its own took longer than reading the logs.
        let mut packed = BufWriter::new(GzEncoder::new(out, Compression::default()));
        postcard::to_io(self, &mut packed).context("write the record")?;
        let packed = packed
            .into_inner()
            .map_err(IntoInnerError::into_error)
            .context("write the record")?;
        packed.finish().context("write the record")?.flush()?;
        Ok(())
    }

    /// The other machine may be compromised: nothing here is run, and what is
    /// not exactly one record of what logs can hold is refused.
    pub(super) fn unpack(packed: &[u8]) -> Result<Self> {
        let mut bytes = Vec::new();
        GzDecoder::new(packed)
            .take(MAX_BYTES + 1)
            .read_to_end(&mut bytes)
            .context("the record is cut short or damaged")?;
        ensure!(bytes.len() as u64 <= MAX_BYTES, "the record is too large");
        let (build, _) = postcard::take_from_bytes::<u32>(&bytes).map_err(io::Error::other)?;
        ensure!(build == CACHE_VERSION, "the record is from another version");
        let (record, rest) = postcard::take_from_bytes::<Self>(&bytes).map_err(io::Error::other)?;
        let mut files = record.claude.files.iter().chain(&record.codex.files);
        ensure!(
            rest.is_empty() && files.all(FileEvents::within_bounds),
            "the record is damaged"
        );
        Ok(record)
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use serde_json::Value;

    use super::*;
    use crate::collector::one_of_each;

    fn record() -> Record {
        let folder = || Folder {
            found: true,
            files: vec![one_of_each()],
            unreadable: 2,
        };
        Record::new(folder(), folder())
    }

    fn packed(record: &Record) -> Vec<u8> {
        let mut bytes = Vec::new();
        record.pack(&mut bytes).unwrap();
        bytes
    }

    fn field_names(value: &Value, under: &str, names: &mut BTreeSet<String>) {
        match value {
            Value::Object(fields) => {
                for (name, field) in fields {
                    field_names(field, &format!("{under}.{name}"), names);
                }
            }
            Value::Array(items) if items.iter().any(Value::is_object) => {
                for item in items {
                    field_names(item, under, names);
                }
            }
            Value::Null
            | Value::Bool(_)
            | Value::Number(_)
            | Value::String(_)
            | Value::Array(_) => {
                names.insert(under.trim_start_matches('.').to_owned());
            }
        }
    }

    /// The whole list of what leaves the other machine. No prompt, answer,
    /// command line, tool output or file content; a tool is a program's name
    /// and a project a folder's.
    #[test]
    fn what_crosses() {
        let mut names = BTreeSet::new();
        field_names(
            &serde_json::to_value(one_of_each()).unwrap(),
            "",
            &mut names,
        );
        let expected: Vec<_> = include_str!("record/what-crosses.txt").lines().collect();
        assert_eq!(names.into_iter().collect::<Vec<_>>(), expected);
    }

    #[test]
    fn a_record_survives_the_trip() {
        let sent = record();
        let received = Record::unpack(&packed(&sent)).unwrap();
        assert_eq!(
            serde_json::to_value(&received).unwrap(),
            serde_json::to_value(&sent).unwrap()
        );
    }

    #[test]
    fn a_record_of_more_than_a_log_can_hold_is_refused() {
        let long = "x".repeat(5000);
        let spoiled: [fn(&mut FileEvents, String); 4] = [
            |events, name| events.usage_events[0].event.model = Some(name),
            |events, name| events.tool_events[0].event.tool_name = name,
            |events, name| events.session_touches[0].session_id = name,
            |events, name| events.duration_events[0].key = Some(name),
        ];
        for spoil in spoiled {
            let mut sent = record();
            spoil(&mut sent.codex.files[0], long.clone());
            let error = Record::unpack(&packed(&sent)).unwrap_err();
            assert_eq!(error.to_string(), "the record is damaged");
        }
    }

    #[test]
    fn a_damaged_cut_or_foreign_record_is_refused() {
        let whole = packed(&record());
        let half = &whole[..whole.len() / 2];
        assert!(Record::unpack(half).is_err(), "cut short");
        let mut flipped = whole.clone();
        let middle = flipped.len() / 2;
        flipped[middle] ^= 0xff;
        assert!(Record::unpack(&flipped).is_err(), "a changed byte");
        assert!(Record::unpack(b"Welcome to server\n").is_err(), "not one");
        let mut other_build = record();
        other_build.build = CACHE_VERSION + 1;
        let error = Record::unpack(&packed(&other_build)).unwrap_err();
        assert!(error.to_string().contains("another version"));
    }
}
