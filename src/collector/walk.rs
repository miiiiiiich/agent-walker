use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use tracing::debug;

use crate::model::ScanStats;

pub(crate) fn list_files(
    dir: &Path,
    extension: &str,
    mtime_floor: Option<SystemTime>,
    stats: &mut ScanStats,
) -> Vec<PathBuf> {
    list_files_matching(
        dir,
        &|path| path.extension().is_some_and(|value| value == extension),
        mtime_floor,
        stats,
    )
}

/// `list_files` for names a single extension can't express (`.jsonl.zst`).
pub(crate) fn list_files_matching(
    dir: &Path,
    matches: &dyn Fn(&Path) -> bool,
    mtime_floor: Option<SystemTime>,
    stats: &mut ScanStats,
) -> Vec<PathBuf> {
    let mut files = Vec::new();
    walk(dir, matches, mtime_floor, stats, &mut files);
    files.sort();
    files
}

fn walk(
    dir: &Path,
    matches: &dyn Fn(&Path) -> bool,
    mtime_floor: Option<SystemTime>,
    stats: &mut ScanStats,
    files: &mut Vec<PathBuf>,
) {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) => {
            stats.unreadable_dirs = stats.unreadable_dirs.saturating_add(1);
            debug!(path = %dir.display(), %error, "skipping unreadable directory");
            return;
        }
    };

    for entry in entries {
        let Ok(entry) = entry else {
            stats.unreadable_files = stats.unreadable_files.saturating_add(1);
            continue;
        };
        let path = entry.path();
        let file_type = match entry.file_type() {
            Ok(file_type) => file_type,
            Err(error) => {
                stats.unreadable_files = stats.unreadable_files.saturating_add(1);
                debug!(path = %path.display(), %error, "skipping path with unreadable file type");
                continue;
            }
        };
        if file_type.is_dir() {
            walk(&path, matches, mtime_floor, stats, files);
            continue;
        }
        if !matches(&path) {
            continue;
        }
        if let Some(floor) = mtime_floor
            && fs::metadata(&path)
                .and_then(|metadata| metadata.modified())
                .is_ok_and(|modified| modified < floor)
        {
            continue;
        }
        files.push(path);
    }
}

#[cfg(unix)]
#[cfg(test)]
mod tests {
    use std::os::unix::fs::symlink;
    use std::time::Duration;

    use super::*;

    #[test]
    fn linked_logs_use_the_target_modification_time() {
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join("target");
        let link = dir.path().join("session.jsonl");
        fs::write(&log, "").unwrap();
        symlink(&log, &link).unwrap();
        let floor =
            fs::symlink_metadata(&link).unwrap().modified().unwrap() + Duration::from_secs(1);
        fs::File::options()
            .write(true)
            .open(log)
            .unwrap()
            .set_modified(floor + Duration::from_secs(1))
            .unwrap();
        let files = list_files(dir.path(), "jsonl", Some(floor), &mut ScanStats::default());
        assert_eq!(files, [link]);
    }
}
