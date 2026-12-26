use std::path::{Path, PathBuf};
use std::thread;
use std::time::SystemTime;

use anyhow::{Result, anyhow};
use time::UtcOffset;

use crate::collector::{ParsedFile, agy, claude, codex, copilot, grok, opencode};
use crate::model::Collection;
use crate::paths;

type Collector = fn(&Path, Option<SystemTime>, bool, UtcOffset) -> Collection;

#[derive(Debug, Clone)]
pub(super) struct Sources {
    claude_dir: PathBuf,
    codex_dir: PathBuf,
    workers: Vec<(&'static str, Option<PathBuf>, Collector)>,
}

/// The logs of the added machines, as they were read there.
#[derive(Default)]
pub(super) struct Elsewhere {
    pub(super) claude: Vec<ParsedFile>,
    pub(super) codex: Vec<ParsedFile>,
}

impl Sources {
    pub(super) fn resolve() -> Result<Self> {
        Ok(Self {
            claude_dir: paths::claude_home()?.join("projects"),
            codex_dir: paths::codex_home()?.join("sessions"),
            workers: vec![
                ("Antigravity", paths::agy_home().ok(), agy::collect),
                ("OpenCode", paths::opencode_home().ok(), opencode::collect),
                ("Copilot", paths::copilot_home().ok(), copilot::collect),
                ("Grok", paths::grok_home().ok(), grok::collect),
            ],
        })
    }

    pub(super) fn collect_all(
        &self,
        mtime_floor: Option<SystemTime>,
        use_cache: bool,
        local_offset: UtcOffset,
        elsewhere: Elsewhere,
    ) -> Result<Vec<Collection>> {
        thread::scope(|scope| {
            let codex = scope.spawn(|| {
                codex::collect_with(
                    &self.codex_dir,
                    mtime_floor,
                    use_cache,
                    local_offset,
                    elsewhere.codex,
                )
            });
            let mut handles = vec![("Codex", codex)];
            for (name, root, collect) in &self.workers {
                if let Some(root) = root {
                    let handle =
                        scope.spawn(move || collect(root, mtime_floor, use_cache, local_offset));
                    handles.push((name, handle));
                }
            }
            let mut collections = vec![claude::collect_with(
                &self.claude_dir,
                mtime_floor,
                use_cache,
                local_offset,
                elsewhere.claude,
            )];
            // Join every worker before propagating a panic so scope cannot rethrow a second one.
            let results: Vec<_> = handles
                .into_iter()
                .map(|(name, handle)| joined(handle.join(), name))
                .collect();
            for result in results {
                collections.push(result?);
            }
            Ok(collections)
        })
    }
}

#[expect(
    clippy::map_err_ignore,
    reason = "The panic hook already printed the payload; the error names the worker that died."
)]
fn joined(result: thread::Result<Collection>, worker: &str) -> Result<Collection> {
    result.map_err(|_| anyhow!("{worker} collector thread panicked"))
}
