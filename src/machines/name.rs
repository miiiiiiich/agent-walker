//! A machine's name is handed to `ssh` as an argument and used as a file
//! name, so it is held to what is harmless as both: `-oProxyCommand=…` read
//! as an option runs a command here, and `../x` leaves the folder.

use std::fmt;
use std::str::FromStr;

const MAX_BYTES: usize = 128;

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct Name(String);

impl Name {
    pub(crate) fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for Name {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl FromStr for Name {
    type Err = String;

    fn from_str(raw: &str) -> Result<Self, Self::Err> {
        let plain = raw
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"._-@".contains(&byte));
        if raw.is_empty() || raw.len() > MAX_BYTES || raw.starts_with(['-', '.']) || !plain {
            return Err(
                "use the name you type after `ssh`, such as `mac-mini` or `me@192.168.1.5`. \
                 A port or a key goes in ~/.ssh/config"
                    .to_owned(),
            );
        }
        Ok(Self(raw.to_owned()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_ssh_takes_as_a_destination_is_a_name() {
        for raw in ["server", "me@mac-mini.local", "10.0.0.5", "gpu_box-2"] {
            assert_eq!(raw.parse::<Name>().unwrap().as_str(), raw);
        }
    }

    #[test]
    fn an_option_a_path_or_a_command_is_not() {
        let long = "x".repeat(MAX_BYTES + 1);
        for raw in [
            "",
            "-oProxyCommand=touch x",
            "../x",
            ".hidden",
            "a/b",
            "a b",
            "a;b",
            "$(x)",
            "a\nb",
            "server:2222",
            &long,
        ] {
            raw.parse::<Name>()
                .expect_err(&format!("{raw:?} should be refused"));
        }
    }
}
