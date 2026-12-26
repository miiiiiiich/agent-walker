//! The other side of a connection: what this program does on the machine it
//! was sent to. It reads that machine's own logs and nothing it was told about
//! other machines, so two machines that added each other do not echo.

use std::fs;
use std::io::{self, ErrorKind, Write as _};
use std::path::{Path, PathBuf};
use std::process;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::thread;
use std::time::{Duration, SystemTime};

use anyhow::{Context as _, Result, anyhow};
use time::UtcOffset;

use super::record::{Folder, Record, WINDOW_DAYS};
use super::ssh::{MARK, READING, RECORD};
use crate::collector::{ParsedFile, claude, codex};
use crate::model::ScanStats;
use crate::paths;

type Reader = fn(&Path, Option<SystemTime>, bool, UtcOffset, &mut ScanStats) -> Vec<ParsedFile>;

/// Days are cut in `offset`, the asking machine's: cut in this one's, the
/// calls around midnight landed on the wrong day there.
pub(crate) fn export(offset: UtcOffset) -> Result<()> {
    // The asking side shows one line.
    let record = heard_while(|| own_logs(offset)).map_err(|error| anyhow!("{error:#}"))?;
    say(RECORD).context("answer")?;
    record.pack(&mut io::stdout().lock())
}

fn own_logs(offset: UtcOffset) -> Result<Record> {
    let window = Duration::from_hours(u64::from(WINDOW_DAYS).saturating_mul(24));
    let floor = SystemTime::now().checked_sub(window);
    let claude_home = paths::claude_home()?;
    let codex_home = paths::codex_home()?;
    Ok(Record::new(
        folder(
            &[claude_home.join("projects")],
            floor,
            offset,
            claude::parse_root,
        )?,
        folder(
            &["sessions", "archived_sessions"].map(|name| codex_home.join(name)),
            floor,
            offset,
            codex::parse_root,
        )?,
    ))
}

fn heard_while<T>(work: impl FnOnce() -> T) -> T {
    let (finishing, finished) = mpsc::channel();
    thread::scope(|scope| {
        scope.spawn(move || keep_saying(READING, &finished));
        let answer = work();
        drop(finishing);
        answer
    })
}

/// A mark that no longer gets through means that the asking side has left:
/// opening its screen again and again would otherwise pile up readers here,
/// each going through all the logs for no one.
#[expect(
    clippy::exit,
    reason = "Nothing is held that needs undoing, and the script that started this removes it."
)]
fn keep_saying(mark: &str, finished: &Receiver<()>) {
    loop {
        if say(mark).is_err() {
            process::exit(1);
        }
        if finished.recv_timeout(Duration::from_secs(1)) != Err(RecvTimeoutError::Timeout) {
            return;
        }
    }
}

fn say(mark: &str) -> io::Result<()> {
    let mut out = io::stdout().lock();
    writeln!(out, "{MARK}{mark}")?;
    out.flush()
}

/// One agent's logs, kept in `roots`; its reader takes the first and knows the
/// rest. An error for a folder that is there and cannot be read: sent as
/// empty, it would erase that agent's numbers on the asking machine.
fn folder(
    roots: &[PathBuf],
    floor: Option<SystemTime>,
    offset: UtcOffset,
    parse: Reader,
) -> Result<Folder> {
    let mut there = false;
    for root in roots {
        match fs::read_dir(root) {
            Ok(_) => there = true,
            Err(error) if error.kind() == ErrorKind::NotFound && !leads_nowhere(root) => {}
            Err(error) => return Err(error).with_context(|| format!("read {}", root.display())),
        }
    }
    let Some(root) = roots.first().filter(|_| there) else {
        return Ok(Folder::default());
    };
    let mut stats = ScanStats::default();
    // No parse cache: nothing of this visit stays on the machine.
    let parsed = parse(root, floor, false, offset, &mut stats);
    let found = parsed.len();
    let files: Vec<_> = parsed
        .into_iter()
        .filter_map(|(_, events)| events)
        .collect();
    let unreadable = found
        .saturating_sub(files.len())
        .saturating_add(stats.unreadable_files)
        .saturating_add(stats.unreadable_dirs);
    Ok(Folder {
        found: true,
        files,
        unreadable,
    })
}

/// Logs linked to a disk that is not mounted right now.
fn leads_nowhere(root: &Path) -> bool {
    root.ancestors()
        .any(|folder| folder.is_symlink() && !folder.exists())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(root: &Path) -> Result<Folder> {
        folder(&[root.to_owned()], None, UtcOffset::UTC, claude::parse_root)
    }

    #[test]
    fn logs_that_are_all_archived_are_found() {
        let temp = tempfile::tempdir().unwrap();
        let roots = ["sessions", "archived_sessions"].map(|name| temp.path().join(name));
        let log = "rollout-2026-12-25T09-00-00-01a22636-2802-7080-8de2-c2ffb15e3113.jsonl";
        fs::create_dir_all(&roots[1]).unwrap();
        fs::write(roots[1].join(log), "{}\n").unwrap();
        let read = folder(&roots, None, UtcOffset::UTC, codex::parse_root).unwrap();
        assert!(read.found);
        assert_eq!(read.files.len(), 1);
    }

    #[test]
    fn a_missing_folder_is_not_an_empty_one() {
        let temp = tempfile::tempdir().unwrap();
        assert!(!read(&temp.path().join("projects")).unwrap().found);
        assert!(read(temp.path()).unwrap().found);
    }

    #[cfg(unix)]
    #[test]
    fn a_folder_on_a_disk_that_is_not_mounted_is_an_error() {
        use std::os::unix::fs::symlink;
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path().join(".codex");
        symlink(temp.path().join("disk"), &home).unwrap();
        read(&home.join("sessions")).unwrap_err();
        assert!(!read(&temp.path().join("projects")).unwrap().found);
    }

    #[cfg(unix)]
    #[test]
    fn a_folder_that_cannot_be_read_is_an_error() {
        use std::os::unix::fs::PermissionsExt as _;
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("projects");
        fs::create_dir_all(&root).unwrap();
        fs::set_permissions(&root, fs::Permissions::from_mode(0o000)).unwrap();
        let answer = read(&root);
        fs::set_permissions(&root, fs::Permissions::from_mode(0o700)).unwrap();
        // Root reads it all the same, as in some CI containers.
        assert!(answer.is_err() || fs::read_dir("/root").is_ok());
    }
}
