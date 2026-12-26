use std::path::PathBuf;

use anyhow::Context as _;
use time::{OffsetDateTime, UtcOffset};

use super::name::Name;
use super::platform::Platform;
use super::program;
use super::record::Record;
use super::ssh::{self, Call, Failure, Patience, Running};
use super::store::Store;

pub(crate) use super::ssh::Stage;

/// How to log in where a person is at the prompt.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Login {
    /// What needs a question is refused, and so is what may ask by itself.
    Quiet,
    /// `ssh` may ask for a password, or whether the host is to be trusted.
    Asking,
}

/// Reads machines and keeps what they answer.
pub(crate) struct Fetcher {
    store: Store,
    ssh: PathBuf,
    offset: UtcOffset,
    running: Running,
}

impl Fetcher {
    pub(crate) fn new(store: Store, offset: UtcOffset, running: Running) -> anyhow::Result<Self> {
        Ok(Self {
            store,
            ssh: ssh::find()?,
            offset,
            running,
        })
    }

    /// Nothing is kept unless it worked.
    pub(crate) fn add(
        &self,
        name: &Name,
        login: Login,
        stage: &dyn Fn(Stage),
    ) -> Result<Record, Failure> {
        let unattended = match login {
            Login::Quiet => Some(Patience::ENDLESS),
            Login::Asking => None,
        };
        if unattended.is_some() && !self.call(name, unattended).is_direct() {
            return Err(Failure::Refused);
        }
        let (packed, record) = self.fetch(name, unattended, stage)?;
        self.store
            .add(name, packed, OffsetDateTime::now_utc())
            .map_err(|error| unusable(&error))?;
        Ok(record)
    }

    /// With nobody at a prompt. Connects to no machine that was removed since
    /// the screen last looked.
    pub(crate) fn refresh(&self, name: &Name, stage: &dyn Fn(Stage)) -> Result<(), Failure> {
        let Some(began_with) = self.store.revision(name) else {
            return Ok(());
        };
        match self.fetch(name, Some(Patience::default()), stage) {
            Ok((packed, _)) => self
                .store
                .refresh(name, packed, OffsetDateTime::now_utc(), began_with)
                .map_err(|error| unusable(&error)),
            Err(failure) => {
                if failure == Failure::Refused {
                    _ = self.store.mark_refused(name, began_with);
                }
                Err(failure)
            }
        }
    }

    fn call<'call>(&'call self, name: &'call Name, unattended: Option<Patience>) -> Call<'call> {
        Call {
            program: &self.ssh,
            name,
            utc_offset_seconds: self.offset.whole_seconds(),
            unattended,
            running: &self.running,
        }
    }

    fn fetch(
        &self,
        name: &Name,
        unattended: Option<Patience>,
        stage: &dyn Fn(Stage),
    ) -> Result<(Vec<u8>, Record), Failure> {
        let packed = self.call(name, unattended).run(stage, |uname| {
            let platform = uname
                .split_once(' ')
                .and_then(|(system, processor)| Platform::from_uname(system, processor))
                .with_context(|| format!("there is no agent-walker build for {uname}"))?;
            program::packed_for(platform)
        })?;
        let record = Record::unpack(&packed).map_err(|error| unusable(&error))?;
        // Kept, it would erase what was read before: a home on a disk that is
        // not mounted looks like this too.
        if !record.claude.found && !record.codex.found {
            return Err(Failure::Unusable(
                "it has no Claude Code or Codex logs (~/.claude/projects, ~/.codex/sessions)"
                    .to_owned(),
            ));
        }
        Ok((packed, record))
    }
}

fn unusable(error: &anyhow::Error) -> Failure {
    Failure::Unusable(format!("{error:#}"))
}
