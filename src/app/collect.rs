use std::path::Path;
use std::thread;
use std::time::SystemTime;

use anyhow::{Result, anyhow};
use time::UtcOffset;

use super::Config;
use crate::collector::{agy, claude, codex, copilot, grok, opencode};
use crate::model::Collection;

type Collector = fn(&Path, Option<SystemTime>, bool, UtcOffset) -> Collection;

pub(super) fn collect_all(
    config: &Config,
    mtime_floor: Option<SystemTime>,
) -> Result<Vec<Collection>> {
    let workers: &[(&str, Option<&Path>, Collector)] = &[
        ("Codex", Some(&config.codex_dir), codex::collect),
        ("Antigravity", config.agy_dir.as_deref(), agy::collect),
        (
            "OpenCode",
            config.opencode_dir.as_deref(),
            opencode::collect,
        ),
        ("Copilot", config.copilot_dir.as_deref(), copilot::collect),
        ("Grok", config.grok_dir.as_deref(), grok::collect),
    ];
    thread::scope(|scope| {
        let mut handles = Vec::new();
        for &(name, root, collect) in workers {
            if let Some(root) = root {
                let handle = scope.spawn(move || {
                    collect(root, mtime_floor, config.use_cache, config.local_offset)
                });
                handles.push((name, handle));
            }
        }
        let mut collections = vec![claude::collect(
            &config.claude_dir,
            mtime_floor,
            config.use_cache,
            config.local_offset,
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

#[expect(
    clippy::map_err_ignore,
    reason = "The panic hook already printed the payload; the error names the worker that died."
)]
fn joined(result: thread::Result<Collection>, worker: &str) -> Result<Collection> {
    result.map_err(|_| anyhow!("{worker} collector thread panicked"))
}
