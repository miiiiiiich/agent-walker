//! `<data dir>/machines/<name>.bin`: a machine is added while its file is
//! there. No list and no settings of its own, so nothing can disagree with
//! what is counted; how to reach a machine stays in the person's ssh config.

use std::fs::{self, File};
use std::io::{self, ErrorKind};
use std::path::PathBuf;
use std::time::SystemTime;

use anyhow::{Context as _, Result};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use tracing::debug;

use super::name::Name;
use super::record::Record;
use crate::owned_file;
use crate::paths;
use crate::timestamp::from_unix_seconds;

const MAX_FILE_BYTES: u64 = 256 * 1024 * 1024;

const RECORD: &str = "bin";
/// Beside the record of a machine that turned the login down. Trying again on
/// every start got the person's address blocked by the other side, so only
/// adding the machine again clears it.
const REFUSED: &str = "refused";

#[derive(Debug)]
pub(crate) struct Store {
    dir: PathBuf,
}

#[derive(Debug)]
pub(crate) struct Kept {
    pub name: Name,
    /// `None` for a record this build cannot read. The machine stays added,
    /// or an update of agent-walker would drop it without a word.
    pub taken: Option<(OffsetDateTime, Record)>,
    pub refused: bool,
}

#[derive(Serialize, Deserialize)]
struct Envelope {
    /// This machine's clock: the other one's may be wrong.
    fetched_at: i64,
    packed: Vec<u8>,
}

impl Store {
    pub(crate) fn open() -> Result<Self> {
        Ok(Self {
            dir: paths::data_dir()?.join("machines"),
        })
    }

    #[cfg(test)]
    pub(crate) const fn at(dir: PathBuf) -> Self {
        Self { dir }
    }

    pub(crate) fn names(&self) -> Vec<Name> {
        let Ok(entries) = fs::read_dir(&self.dir) else {
            return Vec::new();
        };
        let mut names: Vec<Name> = entries
            .flatten()
            .filter_map(|entry| {
                let name = entry.file_name();
                let (name, extension) = name.to_str()?.rsplit_once('.')?;
                (extension == RECORD).then(|| name.parse().ok())?
            })
            .collect();
        names.sort();
        names
    }

    pub(crate) fn load(&self, name: Name) -> Kept {
        let taken = self
            .read(&name)
            .inspect_err(|error| debug!(%name, %error, "record not read"))
            .ok();
        let refused = self.path(&name, REFUSED).exists();
        Kept {
            name,
            taken,
            refused,
        }
    }

    fn read(&self, name: &Name) -> Result<(OffsetDateTime, Record)> {
        let bytes = owned_file::read_regular(&self.path(name, RECORD), MAX_FILE_BYTES)?;
        let envelope: Envelope = postcard::from_bytes(&bytes).map_err(io::Error::other)?;
        let fetched_at = from_unix_seconds(envelope.fetched_at).context("no valid time")?;
        Ok((fetched_at, Record::unpack(&envelope.packed)?))
    }

    pub(super) fn add(&self, name: &Name, packed: Vec<u8>, now: OffsetDateTime) -> Result<()> {
        let _held = self.lock()?;
        self.write(name, packed, now)?;
        match fs::remove_file(self.path(name, REFUSED)) {
            Err(error) if error.kind() != ErrorKind::NotFound => Err(error.into()),
            _ => Ok(()),
        }
    }

    /// Which reading of the machine is kept. `None` when it is not added.
    pub(super) fn revision(&self, name: &Name) -> Option<SystemTime> {
        fs::metadata(self.path(name, RECORD)).ok()?.modified().ok()
    }

    /// Writes nothing when the machine was removed, or removed and added
    /// again, since the refresh began: it would be back and connected to on
    /// the next start, or hold what another machine of that name said.
    pub(super) fn refresh(
        &self,
        name: &Name,
        packed: Vec<u8>,
        now: OffsetDateTime,
        began_with: SystemTime,
    ) -> Result<()> {
        let _held = self.lock()?;
        if self.revision(name) == Some(began_with) {
            self.write(name, packed, now)?;
        }
        Ok(())
    }

    pub(super) fn mark_refused(&self, name: &Name, began_with: SystemTime) -> Result<()> {
        let _held = self.lock()?;
        if self.revision(name) == Some(began_with) {
            owned_file::write_replacing(&self.path(name, REFUSED), &[], owned_file::PRIVATE_MODE)?;
        }
        Ok(())
    }

    /// `false` when no such machine was added.
    pub(crate) fn remove(&self, name: &Name) -> Result<bool> {
        if !self.dir.exists() {
            return Ok(false);
        }
        let _held = self.lock()?;
        let mut removed = false;
        for extension in [RECORD, REFUSED] {
            match fs::remove_file(self.path(name, extension)) {
                Ok(()) => removed = true,
                Err(error) if error.kind() == ErrorKind::NotFound => {}
                Err(error) => {
                    return Err(error).with_context(|| format!("remove the record of {name}"));
                }
            }
        }
        Ok(removed)
    }

    fn write(&self, name: &Name, packed: Vec<u8>, now: OffsetDateTime) -> Result<()> {
        let envelope = Envelope {
            fetched_at: now.unix_timestamp(),
            packed,
        };
        let bytes = postcard::to_stdvec(&envelope).map_err(io::Error::other)?;
        let path = self.path(name, RECORD);
        owned_file::write_replacing(&path, &bytes, owned_file::PRIVATE_MODE)
            .with_context(|| format!("write {}", path.display()))
    }

    fn path(&self, name: &Name, extension: &str) -> PathBuf {
        self.dir.join(format!("{name}.{extension}"))
    }

    /// Held while a file is looked at and then replaced, so that a removal
    /// cannot fall in between. Released when the handle drops.
    fn lock(&self) -> Result<File> {
        owned_file::create_private_dir(&self.dir)
            .with_context(|| format!("create {}", self.dir.display()))?;
        let lock = File::options()
            .write(true)
            .create(true)
            .truncate(false)
            .open(self.dir.join(".lock"))
            .context("open the lock file")?;
        lock.lock().context("lock the machines folder")?;
        Ok(lock)
    }
}

#[cfg(test)]
mod tests {
    use time::macros::datetime;

    use super::*;
    use crate::machines::record::Folder;

    const NOW: OffsetDateTime = datetime!(2026-12-26 09:00 UTC);

    fn name(raw: &str) -> Name {
        raw.parse().unwrap()
    }

    fn packed() -> Vec<u8> {
        let mut bytes = Vec::new();
        let folder = Folder {
            found: true,
            ..Folder::default()
        };
        Record::new(folder, Folder::default())
            .pack(&mut bytes)
            .unwrap();
        bytes
    }

    fn store() -> (tempfile::TempDir, Store) {
        let temp = tempfile::tempdir().unwrap();
        let store = Store::at(temp.path().join("share").join("machines"));
        (temp, store)
    }

    #[test]
    fn an_added_machine_is_listed_and_read_back() {
        let (_temp, store) = store();
        assert_eq!(store.names(), []);
        store.add(&name("server"), packed(), NOW).unwrap();
        store
            .add(&name("me@mac-mini.local"), packed(), NOW)
            .unwrap();
        assert_eq!(store.names(), [name("me@mac-mini.local"), name("server")]);
        let kept = store.load(name("server"));
        let (taken_at, record) = kept.taken.expect("readable");
        assert_eq!(taken_at, NOW);
        assert!(record.claude.found);
        assert!(!kept.refused);
    }

    #[test]
    fn a_machine_removed_while_being_read_does_not_come_back() {
        let (_temp, store) = store();
        store.add(&name("server"), packed(), NOW).unwrap();
        let began_with = store.revision(&name("server")).unwrap();
        assert!(store.remove(&name("server")).unwrap());
        assert_eq!(store.revision(&name("server")), None);
        finish(&store, began_with);
        assert_eq!(store.names(), []);
        assert!(!store.remove(&name("server")).unwrap(), "already gone");
    }

    #[test]
    fn a_refresh_does_not_touch_a_machine_added_anew_meanwhile() {
        let (_temp, store) = store();
        store.add(&name("server"), packed(), NOW).unwrap();
        // Written long before the next: some disks keep time in coarse steps.
        File::options()
            .write(true)
            .open(store.path(&name("server"), RECORD))
            .unwrap()
            .set_modified(SystemTime::UNIX_EPOCH)
            .unwrap();
        let began_with = store.revision(&name("server")).unwrap();
        store.remove(&name("server")).unwrap();
        store.add(&name("server"), packed(), NOW).unwrap();
        finish(&store, began_with);
        let kept = store.load(name("server"));
        assert_eq!(kept.taken.unwrap().0, NOW);
        assert!(!kept.refused);
    }

    /// Either way a refresh may end.
    fn finish(store: &Store, began_with: SystemTime) {
        let later = NOW.checked_add(time::Duration::HOUR).unwrap();
        let name = name("server");
        store.refresh(&name, packed(), later, began_with).unwrap();
        store.mark_refused(&name, began_with).unwrap();
    }

    #[test]
    fn an_unreadable_record_keeps_its_machine_added() {
        let (_temp, store) = store();
        store.add(&name("server"), packed(), NOW).unwrap();
        fs::write(store.path(&name("server"), RECORD), b"from another build").unwrap();
        assert_eq!(store.names(), [name("server")]);
        assert!(store.load(name("server")).taken.is_none());
        let began_with = store.revision(&name("server")).unwrap();
        store
            .refresh(&name("server"), packed(), NOW, began_with)
            .unwrap();
        assert!(store.load(name("server")).taken.is_some());
    }

    #[test]
    fn a_refused_login_is_remembered_until_the_machine_is_added_again() {
        let (_temp, store) = store();
        store.add(&name("server"), packed(), NOW).unwrap();
        let began_with = store.revision(&name("server")).unwrap();
        store.mark_refused(&name("server"), began_with).unwrap();
        let kept = store.load(name("server"));
        assert!(kept.refused);
        assert!(kept.taken.is_some(), "the last record still counts");
        store.add(&name("server"), packed(), NOW).unwrap();
        assert!(!store.load(name("server")).refused);
    }

    #[test]
    fn other_files_are_not_machines() {
        let (_temp, store) = store();
        store.add(&name("server"), packed(), NOW).unwrap();
        for stray in [".server.bin.tmp123", "notes.txt", "-x.bin", ".bin"] {
            fs::write(store.dir.join(stray), b"x").unwrap();
        }
        assert_eq!(store.names(), [name("server")]);
    }

    #[cfg(unix)]
    #[test]
    fn records_are_for_the_owner_only() {
        use std::os::unix::fs::PermissionsExt as _;
        let (_temp, store) = store();
        store.add(&name("server"), packed(), NOW).unwrap();
        let mode = |path: PathBuf| fs::metadata(path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(store.dir.clone()), 0o700);
        assert_eq!(mode(store.path(&name("server"), RECORD)), 0o600);
    }
}
