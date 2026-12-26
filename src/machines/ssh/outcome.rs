//! What became of a connection, told from the words of `ssh` and its exit.

use super::Stage;
use super::far_side::{Stop, one_line};

/// What `ssh` says when the other side answered and turned the login down.
const REFUSALS: [&str; 4] = [
    "Permission denied",
    "Host key verification failed",
    "HOST IDENTIFICATION HAS CHANGED",
    "Too many authentication failures",
];

/// What only `ssh -v` says: progress, and a summary after the reason it ended.
const CHATTER: [&str; 5] = [
    "debug",
    "OpenSSH_",
    "Authenticated ",
    "Transferred: ",
    "Bytes per second: ",
];

/// The exit code `ssh` keeps for its own failures; any other is the remote
/// command's.
const OWN_FAILURE: i32 = 255;

/// Lines of `ssh` kept, the last ones.
const MAX_WORDS: usize = 10;

const NO_SHELL: &str = "could not run `sh` there; only Linux and Apple silicon Macs can be added";

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Failure {
    /// Nothing answered: asleep, switched off or on another network, which
    /// look the same from here. With what `ssh` said, line by line.
    Offline(Vec<String>),
    /// It answered and did not let us in.
    Refused,
    /// Signed in, but its logs could not be read.
    Unusable(String),
}

#[derive(Debug, Default)]
pub(super) struct Said {
    relayed: bool,
    answered: bool,
    refused: bool,
    words: Vec<String>,
}

impl Said {
    /// The stage that a line of `ssh -v` tells of.
    pub(super) fn hear(&mut self, line: &str) -> Option<Stage> {
        // Whatever answers first is the relay: the machine behind it may
        // still be asleep.
        if line.contains("Executing proxy") {
            self.relayed = true;
            return Some(Stage::Relayed);
        }
        if line.contains("Connection established") && !self.relayed {
            self.answered = true;
            return Some(Stage::SigningIn);
        }
        self.refused |= REFUSALS.iter().any(|refusal| line.contains(refusal));
        let line = line.trim();
        if !line.is_empty() && !CHATTER.iter().any(|chatter| line.starts_with(chatter)) {
            if self.words.len() >= MAX_WORDS {
                self.words.remove(0);
            }
            self.words.push(one_line(line));
        }
        None
    }

    fn lost(mut self) -> Failure {
        Failure::Unusable(
            self.words
                .pop()
                .unwrap_or_else(|| "the connection was lost".to_owned()),
        )
    }
}

pub(super) fn outcome(
    answer: Result<Vec<u8>, Stop>,
    exit_code: Option<i32>,
    given_up: bool,
    said: Said,
) -> Result<Vec<u8>, Failure> {
    let by_ssh = given_up || exit_code == Some(OWN_FAILURE);
    if given_up && (said.answered || !matches!(answer, Err(Stop::Unheard))) {
        return Err(Failure::Unusable("it stopped answering".to_owned()));
    }
    Err(match answer {
        Ok(record) if !by_ssh => return Ok(record),
        Err(Stop::Here(reason)) => Failure::Unusable(reason),
        Err(Stop::There(reason)) if !reason.is_empty() => Failure::Unusable(reason),
        Err(Stop::There(_)) if !by_ssh => {
            Failure::Unusable("agent-walker stopped there without a word".to_owned())
        }
        Err(Stop::Unheard) if said.refused => Failure::Refused,
        Err(Stop::Unheard) if !by_ssh => Failure::Unusable(NO_SHELL.to_owned()),
        Err(Stop::Unheard) if !said.answered => Failure::Offline(said.words),
        Ok(_) | Err(Stop::Unheard | Stop::There(_)) => said.lost(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const ANSWERED: &str = "debug1: Connection established.";

    fn said(lines: &[&str]) -> Said {
        let mut said = Said::default();
        for line in lines {
            said.hear(line);
        }
        said
    }

    fn unheard(lines: &[&str], exit_code: i32) -> Failure {
        outcome(Err(Stop::Unheard), Some(exit_code), false, said(lines)).unwrap_err()
    }

    #[test]
    fn a_machine_that_never_answered_is_offline() {
        for line in [
            "ssh: connect to host server port 22: Operation timed out",
            "ssh: Could not resolve hostname server: nodename nor servname provided, or not known",
        ] {
            assert_eq!(
                unheard(&[line], 255),
                Failure::Offline(vec![line.to_owned()])
            );
        }
        let waiting = outcome(Err(Stop::Unheard), None, true, said(&[]));
        assert_eq!(waiting, Err(Failure::Offline(Vec::new())), "given up on");
    }

    #[test]
    fn a_machine_given_up_on_after_it_answered_is_not_offline() {
        let stopped = Err(Failure::Unusable("it stopped answering".to_owned()));
        let signing_in = outcome(Err(Stop::Unheard), None, true, said(&[ANSWERED]));
        assert_eq!(signing_in, stopped);
        let reading = Err(Stop::There(String::new()));
        assert_eq!(outcome(reading, None, true, said(&[])), stopped);
    }

    #[test]
    fn a_login_turned_down_is_refused() {
        for lines in [
            ["me@server: Permission denied (publickey).", ""],
            [
                "@    WARNING: REMOTE HOST IDENTIFICATION HAS CHANGED!     @",
                "Host key verification failed.",
            ],
            [
                "Received disconnect from 10.0.0.5 port 22:2: Too many authentication failures",
                "Disconnected from 10.0.0.5 port 22",
            ],
        ] {
            let lines = [&[ANSWERED], lines.as_slice()].concat();
            assert_eq!(unheard(&lines, 255), Failure::Refused);
        }
    }

    #[test]
    fn a_machine_that_answered_and_dropped_the_line_is_not_offline() {
        let reason = "kex_exchange_identification: Connection closed by remote host";
        assert_eq!(
            unheard(&[ANSWERED, reason], 255),
            Failure::Unusable(reason.to_owned())
        );
    }

    #[test]
    fn a_machine_without_a_shell_is_named_as_such() {
        let failure = unheard(
            &["'sh' is not recognized as an internal or external command,"],
            1,
        );
        assert_eq!(failure, Failure::Unusable(NO_SHELL.to_owned()));
    }

    #[test]
    fn the_reason_is_not_the_summary_after_it() {
        let lines = [
            ANSWERED,
            "Authenticated to server ([10.0.0.5]:22) using \"publickey\".",
            "Timeout, server 10.0.0.5 not responding.",
            "Transferred: sent 6712345, received 2724 bytes, in 50.1 seconds",
            "Bytes per second: sent 134246.9, received 54.4",
            "debug1: Exit status -1",
        ];
        for answer in [Ok(b"half a rec".to_vec()), Err(Stop::There(String::new()))] {
            assert_eq!(
                outcome(answer, Some(255), false, said(&lines)),
                Err(Failure::Unusable(
                    "Timeout, server 10.0.0.5 not responding.".to_owned()
                ))
            );
        }
    }

    #[test]
    fn a_relay_that_answers_does_not_speak_for_the_machine_behind_it() {
        let mut said = Said::default();
        assert_eq!(
            said.hear("debug1: Executing proxy command: exec ssh -W '[server]:22' jump"),
            Some(Stage::Relayed)
        );
        assert_eq!(said.hear(ANSWERED), None);
        assert_eq!(
            outcome(Err(Stop::Unheard), Some(255), false, said),
            Err(Failure::Offline(Vec::new()))
        );
    }
}
