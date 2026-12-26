//! Which build runs on the other machine.

use std::fmt;

/// Named as in the npm packages (`@agent-walker/linux-x64`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Platform {
    LinuxX64,
    LinuxArm64,
    MacArm64,
}

impl Platform {
    /// From what `uname -s` and `uname -m` print there.
    pub(super) fn from_uname(system: &str, processor: &str) -> Option<Self> {
        match (system, processor) {
            ("Linux", "x86_64" | "amd64") => Some(Self::LinuxX64),
            ("Linux", "aarch64" | "arm64") => Some(Self::LinuxArm64),
            ("Darwin", "arm64") => Some(Self::MacArm64),
            _ => None,
        }
    }

    pub(super) const fn package(self) -> &'static str {
        match self {
            Self::LinuxX64 => "linux-x64",
            Self::LinuxArm64 => "linux-arm64",
            Self::MacArm64 => "darwin-arm64",
        }
    }

    pub(super) const fn is_this_one(self) -> bool {
        match self {
            Self::LinuxX64 => cfg!(all(target_os = "linux", target_arch = "x86_64")),
            Self::LinuxArm64 => cfg!(all(target_os = "linux", target_arch = "aarch64")),
            Self::MacArm64 => cfg!(all(target_os = "macos", target_arch = "aarch64")),
        }
    }
}

impl fmt::Display for Platform {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.package())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uname_picks_the_build() {
        for (system, processor, package) in [
            ("Linux", "x86_64", "linux-x64"),
            ("Linux", "aarch64", "linux-arm64"),
            ("Darwin", "arm64", "darwin-arm64"),
        ] {
            let platform = Platform::from_uname(system, processor).expect("a build exists");
            assert_eq!(platform.to_string(), package);
        }
        for (system, processor) in [
            ("Linux", "armv7l"),
            ("Darwin", "x86_64"),
            ("FreeBSD", "amd64"),
        ] {
            assert_eq!(Platform::from_uname(system, processor), None);
        }
    }
}
