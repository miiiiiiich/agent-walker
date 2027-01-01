//! The program that runs on the other machine: this same release, so both
//! sides mean the same by a record and nothing has to be installed there.

use std::env;
use std::fmt::Write as _;
use std::fs;
use std::io::{Read as _, Write as _};
use std::path::Path;

use anyhow::{Context as _, Result, bail, ensure};
use flate2::Compression;
use flate2::read::MultiGzDecoder;
use flate2::write::GzEncoder;
use sha2::{Digest as _, Sha256};
use tracing::debug;

use super::download;
use super::platform::Platform;
use crate::owned_file;
use crate::paths;

/// Several times over what a build takes.
const MAX_PROGRAM_BYTES: u64 = 64 * 1024 * 1024;

/// Set by the npm launcher: `<package>=<sha256 of its program>` for every
/// build of this release. The values are part of the package npm checked when
/// it installed agent-walker, so a build fetched later is held to that check
/// and not to whatever the registry says by then.
const BUILDS: &str = "AGENT_WALKER_BUILDS";

const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Gzipped, as it is sent.
pub(super) fn packed_for(platform: Platform) -> Result<Vec<u8>> {
    if platform.is_this_one() {
        // Also what lets an unreleased build be tried between two alike.
        let program = env::current_exe()
            .and_then(fs::canonicalize)
            .context("find the running agent-walker")?;
        return pack(&owned_file::read_regular(&program, MAX_PROGRAM_BYTES)?);
    }
    let builds = env::var(BUILDS).unwrap_or_default();
    let expected = checksum(&builds, platform.package()).with_context(|| {
        format!(
            "this copy of agent-walker cannot check a {platform} build; run it with npx or bunx"
        )
    })?;
    let programs = paths::cache_dir()?.join("programs");
    cached(&programs, VERSION, platform, expected, || {
        download::package(platform.package(), VERSION)
    })
}

fn cached(
    programs: &Path,
    version: &str,
    platform: Platform,
    expected: &str,
    download: impl FnOnce() -> Result<Vec<u8>>,
) -> Result<Vec<u8>> {
    let file = programs.join(version).join(format!("{platform}.gz"));
    if let Ok(packed) = owned_file::read_regular(&file, MAX_PROGRAM_BYTES)
        && unpack(&packed).is_ok_and(|program| matches(&program, expected))
    {
        return Ok(packed);
    }
    let program = program_in(&download()?)?;
    ensure!(
        matches(&program, expected),
        "the downloaded {platform} build is not the one this release was published with"
    );
    let packed = pack(&program)?;
    if let Err(error) = keep(&file, &packed) {
        debug!(path = %file.display(), %error, "build not kept; the next run downloads it again");
    }
    drop_other_versions(programs, version);
    Ok(packed)
}

fn keep(file: &Path, packed: &[u8]) -> Result<()> {
    owned_file::create_private_dir(file.parent().context("no folder")?)?;
    owned_file::write_replacing(file, packed, owned_file::PRIVATE_MODE)?;
    Ok(())
}

fn drop_other_versions(programs: &Path, version: &str) {
    let folders = fs::read_dir(programs).into_iter().flatten().flatten();
    for folder in folders.filter(|folder| folder.file_name() != *version) {
        _ = fs::remove_dir_all(folder.path());
    }
}

fn checksum<'builds>(builds: &'builds str, package: &str) -> Option<&'builds str> {
    builds
        .split_whitespace()
        .filter_map(|build| build.split_once('='))
        .find_map(|(name, checksum)| (name == package).then_some(checksum))
}

fn matches(program: &[u8], expected: &str) -> bool {
    sha256(program).eq_ignore_ascii_case(expected)
}

fn sha256(program: &[u8]) -> String {
    let mut hex = String::new();
    for byte in Sha256::digest(program) {
        _ = write!(hex, "{byte:02x}");
    }
    hex
}

fn pack(program: &[u8]) -> Result<Vec<u8>> {
    let mut packed = GzEncoder::new(Vec::new(), Compression::default());
    packed.write_all(program)?;
    Ok(packed.finish()?)
}

/// All of it, as `gzip` does on the other machine: with only the first of
/// several gzip members read here, the rest would be sent unchecked.
fn unpack(packed: &[u8]) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    MultiGzDecoder::new(packed)
        .take(MAX_PROGRAM_BYTES + 1)
        .read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() as u64 <= MAX_PROGRAM_BYTES,
        "larger than any agent-walker build"
    );
    Ok(bytes)
}

/// npm packages are tar archives with plain headers for names this short.
/// Only the checksum decides whether what is found here is used.
fn program_in(package: &[u8]) -> Result<Vec<u8>> {
    const BLOCK: usize = 512;
    let archive = unpack(package)?;
    let mut rest = archive.as_slice();
    while let Some((header, after)) = rest.split_at_checked(BLOCK) {
        let name = header.split(|byte| *byte == 0).next().unwrap_or_default();
        let size = header
            .get(124..135)
            .and_then(|digits| str::from_utf8(digits).ok())
            .and_then(|digits| usize::from_str_radix(digits.trim(), 8).ok())
            .context("the package is damaged")?;
        if name == b"package/bin/agent-walker" {
            return Ok(after
                .get(..size)
                .context("the package is cut short")?
                .to_vec());
        }
        rest = after
            .get(size.next_multiple_of(BLOCK)..)
            .unwrap_or_default();
    }
    bail!("the package holds no agent-walker")
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::*;

    fn tar(files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut archive = Vec::new();
        for (name, content) in files {
            let mut header = [0_u8; 512];
            header[..name.len()].copy_from_slice(name.as_bytes());
            header[124..135].copy_from_slice(format!("{:011o}", content.len()).as_bytes());
            archive.extend(header);
            archive.extend(*content);
            archive.resize(archive.len().next_multiple_of(512), 0);
        }
        archive.extend([0; 1024]);
        pack(&archive).unwrap()
    }

    fn package(program: &[u8]) -> Vec<u8> {
        tar(&[
            ("package/package.json", b"{}"),
            ("package/bin/agent-walker", program),
        ])
    }

    #[test]
    fn a_build_is_downloaded_once_and_checked_every_time() {
        let temp = tempfile::tempdir().unwrap();
        let expected = sha256(b"the program");
        let downloads = Cell::new(0);
        let get = || {
            cached(temp.path(), "1.0.0", Platform::LinuxX64, &expected, || {
                downloads.set(downloads.get() + 1);
                Ok(package(b"the program"))
            })
            .unwrap()
        };
        assert_eq!(unpack(&get()).unwrap(), b"the program");
        assert_eq!(unpack(&get()).unwrap(), b"the program");
        assert_eq!(downloads.get(), 1);

        let kept = temp.path().join("1.0.0").join("linux-x64.gz");
        for changed in [
            pack(b"something else").unwrap(),
            [pack(b"the program").unwrap(), pack(b" and more").unwrap()].concat(),
        ] {
            fs::write(&kept, changed).unwrap();
            assert_eq!(unpack(&get()).unwrap(), b"the program");
        }
        assert_eq!(downloads.get(), 3, "a changed copy is not sent");
    }

    #[test]
    fn a_download_with_another_checksum_is_refused_and_not_kept() {
        let temp = tempfile::tempdir().unwrap();
        let expected = sha256(b"the program");
        let error = cached(temp.path(), "1.0.0", Platform::LinuxX64, &expected, || {
            Ok(package(b"another program"))
        })
        .unwrap_err();
        assert!(error.to_string().contains("not the one"));
        assert!(!temp.path().join("1.0.0").exists());
    }

    #[test]
    fn a_new_version_drops_the_builds_of_the_old_one() {
        let temp = tempfile::tempdir().unwrap();
        let expected = sha256(b"the program");
        for version in ["1.0.0", "1.1.0"] {
            cached(temp.path(), version, Platform::LinuxX64, &expected, || {
                Ok(package(b"the program"))
            })
            .unwrap();
        }
        assert!(!temp.path().join("1.0.0").exists());
        assert!(temp.path().join("1.1.0").exists());
    }

    /// The launcher's values come from Python's hashlib, which writes every
    /// byte as two digits.
    #[test]
    fn a_checksum_is_written_as_the_launcher_has_it() {
        let abc = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        assert_eq!(sha256(b"abc"), abc);
        assert!(matches(b"abc", &abc.to_uppercase()));
        assert!(!matches(b"abcd", abc));
    }

    #[test]
    fn checksums_are_found_by_package() {
        let builds = "linux-x64=aa linux-arm64=bb";
        assert_eq!(checksum(builds, "linux-arm64"), Some("bb"));
        assert_eq!(checksum(builds, "linux"), None);
        assert_eq!(checksum("", "linux-x64"), None);
    }

    #[test]
    fn a_package_without_the_program_or_cut_short_is_an_error() {
        program_in(&tar(&[("package/package.json", b"{}")])).unwrap_err();
        program_in(b"not a package").unwrap_err();
        let mut archive = unpack(&package(&[7; 2000])).unwrap();
        archive.truncate(1600);
        program_in(&pack(&archive).unwrap()).unwrap_err();
    }
}
