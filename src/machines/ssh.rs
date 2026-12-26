//! One run of the person's own `ssh`: their config, keys and known hosts
//! decide who is reached and how; no password or key passes through here.

mod far_side;
mod outcome;
mod running;

use std::env;
use std::ffi::{OsStr, OsString};
use std::io::{self, BufRead as _, BufReader, Read as _};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result};

use super::name::Name;
use far_side::Stop;
use outcome::Said;

pub(super) use far_side::{MARK, READING, RECORD};
pub(crate) use outcome::Failure;
pub(crate) use running::Running;

/// What `ssh` may take to end once the other side has nothing more to say.
const PARTING: Duration = Duration::from_secs(10);

const LAST_WORDS: Duration = Duration::from_millis(500);

const MAX_LINE_BYTES: u64 = 64 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Stage {
    Connecting,
    /// Through a jump host or a proxy, where nothing tells when the machine
    /// itself has answered.
    Relayed,
    /// It answered; the login may be waiting for a key to be approved.
    SigningIn,
    /// Its build may have to come from npm first.
    Preparing,
    Sending,
    Reading,
}

impl Stage {
    pub(crate) const fn doing(self) -> &'static str {
        match self {
            Self::Connecting | Self::Relayed => "connecting",
            Self::SigningIn => "signing in",
            Self::Preparing | Self::Sending => "sending agent-walker",
            Self::Reading => "reading logs",
        }
    }
}

/// What the threads around one `ssh` tell the one that waits for it.
enum Heard {
    /// Of what `ssh` itself says.
    Line(String),
    Bytes,
    Stage(Stage),
    Ended(Result<Vec<u8>, Stop>),
}

/// When to give up with nobody there to press Ctrl-C.
#[derive(Debug, Clone, Copy)]
pub(super) struct Patience {
    /// Without a byte or a word. `ssh` notices a dead connection sooner
    /// (`ServerAlive…` below) and says so itself.
    silence: Duration,
    /// For a machine that says it is reading and never ends, as on a network
    /// disk that went away.
    whole: Duration,
}

impl Default for Patience {
    fn default() -> Self {
        Self {
            silence: Duration::from_secs(60),
            whole: Duration::from_secs(600),
        }
    }
}

impl Patience {
    /// With the person there, who can press Ctrl-C.
    pub(super) const ENDLESS: Self = Self {
        silence: Duration::MAX,
        whole: Duration::MAX,
    };

    fn left(self, waited: Duration, reached: Stage) -> Duration {
        let whole = self.whole.saturating_sub(waited);
        // What is silent then is this side.
        if reached == Stage::Preparing {
            whole
        } else {
            self.silence.min(whole)
        }
    }
}

pub(super) struct Call<'call> {
    /// The `ssh` to run.
    pub program: &'call Path,
    pub name: &'call Name,
    pub utc_offset_seconds: i32,
    /// Ask nothing, as when nobody is at a prompt, and say what is happening.
    pub unattended: Option<Patience>,
    pub running: &'call Running,
}

impl Call<'_> {
    /// The record, once `send` has turned the other side's `uname` into the
    /// program to run there.
    pub(super) fn run(
        &self,
        stage: &dyn Fn(Stage),
        send: impl FnOnce(&str) -> Result<Vec<u8>> + Send,
    ) -> Result<Vec<u8>, Failure> {
        stage(Stage::Connecting);
        let mut child = self
            .command(&[])
            .spawn()
            .map_err(|error| Failure::Unusable(format!("could not start ssh: {error}")))?;
        let pipes = (child.stdin.take(), child.stdout.take(), child.stderr.take());
        let connection = self.running.watch(child);
        let (Some(stdin), Some(stdout), stderr) = pipes else {
            connection.end();
            return Err(Failure::Unusable("ssh gave no pipes".to_owned()));
        };

        let (sender, heard) = mpsc::channel();
        if let Some(stderr) = stderr {
            let sender = sender.clone();
            // Never waited for: with `ControlPersist` in the person's config,
            // the connection to a jump host stays open after `ssh` has ended
            // and holds this pipe.
            thread::spawn(move || listen(stderr, &sender));
        }
        let started = Instant::now();
        let mut said = Said::default();
        let mut given_up = false;
        let answer = thread::scope(|scope| {
            scope.spawn(move || {
                let answer = far_side::converse(stdin, stdout, send, &sender);
                _ = sender.send(Heard::Ended(answer));
            });
            let mut reached = Stage::Connecting;
            loop {
                let left = self
                    .unattended
                    .filter(|_| !given_up)
                    .map(|patience| patience.left(started.elapsed(), reached));
                let next = match next(&heard, left) {
                    Some(Heard::Ended(answer)) => return answer,
                    Some(Heard::Line(line)) => said.hear(&line),
                    Some(Heard::Stage(next)) => Some(next),
                    Some(Heard::Bytes) => None,
                    None => {
                        given_up = true;
                        connection.end();
                        None
                    }
                };
                if let Some(next) = next.filter(|next| *next > reached) {
                    reached = next;
                    stage(next);
                }
            }
        });
        if matches!(answer, Err(Stop::Here(_))) {
            connection.end();
        }
        let exit_code = connection.exit_code(PARTING);
        self.running.forget(&connection);
        if answer.is_err() || exit_code != Some(0) {
            while let Ok(Heard::Line(line)) = heard.recv_timeout(LAST_WORDS) {
                said.hear(&line);
            }
        }
        outcome::outcome(answer, exit_code, given_up, said)
    }

    /// Whether nothing on the way can ask by itself: no jump host, whose own
    /// `ssh` asks on the terminal before 8.4, and no program of the person's.
    /// `ssh` reads its config for this and connects to nothing; one that
    /// cannot tell, before 6.8, counts as not direct.
    pub(super) fn is_direct(&self) -> bool {
        const MAY_ASK: [&str; 3] = ["proxyjump ", "proxycommand ", "knownhostscommand "];
        let config = self
            .command(&["-G"])
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output();
        config.is_ok_and(|config| {
            config.status.success()
                && !String::from_utf8_lossy(&config.stdout)
                    .lines()
                    .any(|line| MAY_ASK.iter().any(|option| line.starts_with(option)))
        })
    }

    fn command(&self, more: &[&str]) -> Command {
        let mut command = Command::new(self.program);
        if let Some(path) = own_path() {
            command.env("PATH", path);
        }
        command
            // No terminal, and neither the person's keys nor their screen nor
            // a port of theirs lent to the other side, whatever their config
            // says. A `RemoteCommand` there (tmux on login) would take the
            // script's place. A connection already open is used, but none is
            // left open behind.
            .args(["-T", "-a", "-x"])
            .args(["-o", "ClearAllForwardings=yes"])
            .args(["-o", "RemoteCommand=none"])
            .args(["-o", "ControlMaster=no"])
            .args(["-o", "ConnectTimeout=10"])
            .args(["-o", "ServerAliveInterval=15"])
            .args(["-o", "ServerAliveCountMax=3"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped());
        if self.unattended.is_some() {
            // `BatchMode` covers this host only. A jump host's own ssh asked
            // on the terminal, across the screen drawn there; a program that
            // answers nothing takes every question of both.
            command
                .args(["-v", "-o", "BatchMode=yes"])
                .env("SSH_ASKPASS_REQUIRE", "force")
                .env("SSH_ASKPASS", "/usr/bin/false")
                .stderr(Stdio::piped());
        }
        command
            .args(more)
            .args(["--", self.name.as_str()])
            .arg(far_side::command_line(self.utc_offset_seconds));
        command
    }
}

fn next(heard: &Receiver<Heard>, limit: Option<Duration>) -> Option<Heard> {
    match limit {
        Some(limit) => heard.recv_timeout(limit).ok(),
        None => heard.recv().ok(),
    }
}

fn listen(stderr: impl io::Read, heard: &Sender<Heard>) {
    let mut stderr = BufReader::new(stderr);
    loop {
        let mut line = Vec::new();
        let read = stderr
            .by_ref()
            .take(MAX_LINE_BYTES)
            .read_until(b'\n', &mut line);
        if !matches!(read, Ok(1..)) {
            return;
        }
        let line = String::from_utf8_lossy(&line).into_owned();
        if heard.send(Heard::Line(line)).is_err() {
            return;
        }
    }
}

/// The person's `ssh`. Run through `npx` inside a project, that project's
/// `node_modules/.bin` comes first on the path, and a package may put its own
/// `ssh` there.
pub(super) fn find() -> Result<PathBuf> {
    let program = if cfg!(windows) { "ssh.exe" } else { "ssh" };
    own_path()
        .as_deref()
        .into_iter()
        .flat_map(env::split_paths)
        .map(|folder| folder.join(program))
        .find(|file| file.is_file())
        .context("found no ssh to connect with")
}

fn own_path() -> Option<OsString> {
    without_packages(&env::var_os("PATH")?)
}

fn without_packages(path: &OsStr) -> Option<OsString> {
    let folders = env::split_paths(path).filter(|folder| {
        folder.is_absolute()
            && folder
                .components()
                .all(|part| part.as_os_str() != "node_modules")
    });
    env::join_paths(folders).ok()
}

#[cfg(test)]
#[cfg(unix)]
mod tests {
    use std::fs;
    use std::io::Write as _;
    use std::os::unix::fs::PermissionsExt as _;
    use std::sync::Mutex;

    use super::*;

    /// A stand-in for `ssh`: `behaves` runs in place of the connection, with
    /// the remote command line in `$command`.
    fn ssh(folder: &Path, behaves: &str) -> PathBuf {
        let program = folder.join("ssh");
        fs::write(
            &program,
            format!("#!/bin/sh\nfor command; do :; done\n{behaves}\n"),
        )
        .unwrap();
        fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
        program
    }

    fn call(
        program: &Path,
        running: &Running,
        send: impl FnOnce(&str) -> Result<Vec<u8>> + Send,
    ) -> (Result<Vec<u8>, Failure>, Vec<Stage>) {
        call_with(Patience::default(), program, running, send)
    }

    fn call_with(
        patience: Patience,
        program: &Path,
        running: &Running,
        send: impl FnOnce(&str) -> Result<Vec<u8>> + Send,
    ) -> (Result<Vec<u8>, Failure>, Vec<Stage>) {
        let stages = Mutex::new(Vec::new());
        let name = "server".parse().unwrap();
        let answer = Call {
            program,
            name: &name,
            utc_offset_seconds: 32_400,
            unattended: Some(patience),
            running,
        }
        .run(&|stage| stages.lock().unwrap().push(stage), send);
        (answer, stages.into_inner().unwrap())
    }

    fn gzipped(program: &str) -> Vec<u8> {
        use flate2::{Compression, write::GzEncoder};
        let mut packed = GzEncoder::new(Vec::new(), Compression::fast());
        packed.write_all(program.as_bytes()).unwrap();
        packed.finish().unwrap()
    }

    /// The real script, run by a shell in an empty home as sshd would.
    fn sshd(home: &Path) -> String {
        format!(
            "echo 'debug1: Connection established.' >&2\nexec env -i HOME='{}' PATH=/usr/bin:/bin sh -c \"$command\"",
            home.display()
        )
    }

    #[test]
    fn the_program_runs_there_and_leaves_nothing() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path().join("a home");
        fs::create_dir_all(&home).unwrap();
        fs::write(home.join("notes"), "mine").unwrap();
        let program = ssh(temp.path(), &sshd(&home));
        let (answer, stages) = call(&program, &Running::default(), |uname| {
            assert!(uname.starts_with("Darwin ") || uname.starts_with("Linux "));
            Ok(gzipped(
                "#!/bin/sh\necho agent-walker:reading\necho agent-walker:record\nprintf '%s|%s' \"$*\" \"$(ls -A \"$HOME\" | wc -l | tr -d ' ')\"",
            ))
        });
        assert_eq!(
            String::from_utf8(answer.unwrap()).unwrap(),
            "export --utc-offset 32400|2",
            "its own folder is there while it runs"
        );
        assert_eq!(
            stages,
            [
                Stage::Connecting,
                Stage::SigningIn,
                Stage::Preparing,
                Stage::Sending,
                Stage::Reading
            ]
        );
        let left: Vec<_> = fs::read_dir(&home)
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        assert_eq!(left, ["notes"]);
    }

    #[test]
    fn a_program_that_fails_there_is_reported_and_leaves_nothing() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path().join("home");
        fs::create_dir_all(&home).unwrap();
        let program = ssh(temp.path(), &sshd(&home));
        // Its `Permission denied` is about a folder, not about the login.
        let (answer, _) = call(&program, &Running::default(), |_| {
            Ok(gzipped(
                "#!/bin/sh\necho 'Error: read projects: Permission denied' >&2\nexit 3",
            ))
        });
        assert_eq!(
            answer,
            Err(Failure::Unusable(
                "read projects: Permission denied".to_owned()
            ))
        );
        assert_eq!(fs::read_dir(&home).unwrap().count(), 0);
    }

    #[test]
    fn words_that_come_with_the_exit_are_still_heard() {
        let temp = tempfile::tempdir().unwrap();
        let program = ssh(
            temp.path(),
            "echo 'debug1: Connection established.' >&2; exec 1>&-; sleep 0.1\n\
             echo 'me@server: Permission denied (publickey).' >&2; exit 255",
        );
        let (answer, _) = call(&program, &Running::default(), |_| Ok(Vec::new()));
        assert_eq!(answer, Err(Failure::Refused));
    }

    /// What `ssh` leaves behind for a jump host with `ControlPersist` has its
    /// stderr: waiting for that to close spun for as long as it stayed.
    #[test]
    fn a_connection_left_open_behind_it_is_not_waited_for() {
        let temp = tempfile::tempdir().unwrap();
        let program = ssh(
            temp.path(),
            "sleep 30 >/dev/null </dev/null &\n\
             echo agent-walker:platform Linux x86_64\ncat >/dev/null\n\
             echo agent-walker:reading\necho agent-walker:record\nprintf answer",
        );
        let started = Instant::now();
        let (answer, _) = call(&program, &Running::default(), |_| Ok(b"program".to_vec()));
        assert_eq!(answer.unwrap(), b"answer");
        assert!(started.elapsed() < Duration::from_secs(20));
    }

    #[test]
    fn a_machine_without_a_build_is_left_at_once() {
        let temp = tempfile::tempdir().unwrap();
        let program = ssh(
            temp.path(),
            "echo 'agent-walker:platform Linux armv7l'; exec sleep 30",
        );
        let started = Instant::now();
        let (answer, _) = call(&program, &Running::default(), |uname| {
            anyhow::bail!("no build for {uname}")
        });
        assert_eq!(
            answer,
            Err(Failure::Unusable("no build for Linux armv7l".to_owned()))
        );
        assert!(started.elapsed() < Duration::from_secs(20));
    }

    #[test]
    fn a_machine_that_says_nothing_is_given_up_on() {
        let temp = tempfile::tempdir().unwrap();
        let program = ssh(temp.path(), "exec sleep 30");
        let patience = Patience {
            silence: Duration::from_millis(100),
            whole: Duration::from_secs(60),
        };
        let started = Instant::now();
        let send = |_: &str| Ok(Vec::new());
        let (answer, _) = call_with(patience, &program, &Running::default(), send);
        assert_eq!(answer, Err(Failure::Offline(Vec::new())));
        assert!(started.elapsed() < Duration::from_secs(20));
    }

    /// Fetching the build from npm is this side's silence, and a machine that
    /// keeps saying it reads is still held to the whole.
    #[test]
    fn patience_is_with_the_other_side_and_ends() {
        let [silence, whole] = [60, 600].map(Duration::from_secs);
        let patience = Patience { silence, whole };
        let left = |waited, stage| patience.left(Duration::from_secs(waited), stage);
        assert_eq!(left(0, Stage::Connecting), silence);
        assert_eq!(left(0, Stage::Preparing), whole);
        assert_eq!(left(0, Stage::Sending), silence);
        assert_eq!(left(590, Stage::Reading), Duration::from_secs(10));
        assert_eq!(left(700, Stage::Reading), Duration::ZERO);
    }

    #[test]
    fn stopping_ends_a_connection_and_starts_no_other() {
        let temp = tempfile::tempdir().unwrap();
        let program = ssh(temp.path(), "exec sleep 30");
        let running = Running::default();
        let started = Instant::now();
        thread::scope(|scope| {
            let waiting = scope.spawn(|| call(&program, &running, |_| Ok(Vec::new())).0);
            while running.is_idle() {
                thread::sleep(Duration::from_millis(5));
            }
            running.stop();
            waiting.join().unwrap().unwrap_err();
        });
        call(&program, &running, |_| Ok(Vec::new())).0.unwrap_err();
        assert!(started.elapsed() < Duration::from_secs(20));
    }

    #[test]
    fn a_relay_on_the_way_is_noticed_and_so_is_an_ssh_that_cannot_tell() {
        let temp = tempfile::tempdir().unwrap();
        for (config, expected) in [
            ("echo hostname server; echo proxyusefdpass no", true),
            ("echo hostname server; echo proxyjump jump", false),
            ("echo 'proxycommand cloudflared access ssh'", false),
            // A `Match command` in the config sees what is going to be run.
            ("case $command in sh*) echo proxycommand relay; esac", false),
            ("echo 'unknown option -- G' >&2; exit 255", false),
        ] {
            let program = ssh(temp.path(), config);
            let call = Call {
                program: &program,
                name: &"server".parse().unwrap(),
                utc_offset_seconds: 0,
                unattended: Some(Patience::ENDLESS),
                running: &Running::default(),
            };
            assert_eq!(call.is_direct(), expected, "{config}");
        }
    }

    #[test]
    fn nothing_of_the_persons_is_lent_to_the_other_side() {
        let name: Name = "server".parse().unwrap();
        let call = Call {
            program: Path::new("ssh"),
            name: &name,
            utc_offset_seconds: 0,
            unattended: Some(Patience::default()),
            running: &Running::default(),
        };
        let command = call.command(&[]);
        let arguments: Vec<_> = command
            .get_args()
            .map(|argument| argument.to_string_lossy())
            .collect();
        for expected in ["-a", "-x", "ClearAllForwardings=yes", "BatchMode=yes"] {
            assert!(arguments.contains(&expected.into()), "{expected}");
        }
        let name_at = arguments
            .iter()
            .position(|argument| argument == "server")
            .unwrap();
        assert_eq!(arguments[name_at - 1], "--");
    }

    #[test]
    fn a_projects_own_ssh_is_not_taken_for_the_persons() {
        let path = env::join_paths([
            "/work/app/node_modules/.bin",
            "relative/bin",
            "/usr/local/bin",
            "/usr/bin",
        ])
        .unwrap();
        assert_eq!(
            without_packages(&path).unwrap(),
            env::join_paths(["/usr/local/bin", "/usr/bin"]).unwrap()
        );
    }
}
