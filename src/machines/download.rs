//! Keep network egress here so changes to what leaves the machine can be
//! audited by file. The one request: this release's build for an added
//! machine's platform, from where agent-walker itself is installed.

use std::io::Read as _;
use std::time::Duration;

use anyhow::{Context as _, Result, ensure};

/// Several times over what a package takes.
const MAX_PACKAGE_BYTES: u64 = 64 * 1024 * 1024;

pub(super) fn package(name: &str, version: &str) -> Result<Vec<u8>> {
    fetch(
        &agent(),
        &format!("https://registry.npmjs.org/@agent-walker/{name}/-/{name}-{version}.tgz"),
    )
}

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        // As for the price table (cost/remote.rs): no environment proxy, and
        // never plain http, a redirect included.
        .proxy(None)
        .https_only(true)
        .max_redirects(3)
        .timeout_global(Some(Duration::from_secs(120)))
        .build()
        .new_agent()
}

fn fetch(agent: &ureq::Agent, url: &str) -> Result<Vec<u8>> {
    #[expect(
        clippy::disallowed_methods,
        reason = "The build for another machine is the one download besides the price table."
    )]
    let mut response = agent
        .get(url)
        .call()
        .with_context(|| format!("download {url}"))?;
    let mut bytes = Vec::new();
    response
        .body_mut()
        .as_reader()
        .take(MAX_PACKAGE_BYTES + 1)
        .read_to_end(&mut bytes)
        .with_context(|| format!("download {url}"))?;
    ensure!(
        bytes.len() as u64 <= MAX_PACKAGE_BYTES,
        "{url} is larger than any agent-walker build"
    );
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use std::io;
    use std::net::TcpListener;

    use super::*;

    #[test]
    fn plain_http_is_refused_without_connecting() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let url = format!("http://{}/x.tgz", listener.local_addr().unwrap());
        let agent = agent();
        fetch(&agent, &url).unwrap_err();
        assert_eq!(
            listener.accept().err().map(|error| error.kind()),
            Some(io::ErrorKind::WouldBlock)
        );
        let config = agent.config();
        assert!(config.https_only());
        assert!(config.proxy().is_none());
    }
}
