//! Reads the added machines again while the screen shows what they said last.
//! The screen's own thread never waits, and every machine says what is
//! happening to it before a number changes: a screen that stands still looks
//! frozen.

use std::iter;
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::Result;
use ratatui::prelude::*;
use time::OffsetDateTime;

use super::theme::{GOLD, GREEN, HOT, MUTED};
use crate::app::{Config, load_report};
use crate::format::format_count;
use crate::machines::{Failure, Fetcher, Name, Running, Stage, Store};
use crate::model::{AppSummary, Machine};
use crate::timestamp::elapsed;

/// A machine that is up accepts a connection within a round trip, 0.26 s from
/// the far side of the world. The login takes seconds from there and is not
/// judged by this. `ssh` keeps trying, so a late answer still counts.
const OFFLINE_AFTER: Duration = Duration::from_secs(1);

/// Opening the screen again right away connects no second time.
const FRESH_FOR: time::Duration = time::Duration::minutes(10);

pub(super) const TICK: Duration = Duration::from_millis(80);

const SPINNER: [&str; 10] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];

enum Update {
    Stage(Name, Stage),
    Failed(Name, Failure),
    /// The new numbers, and the machines they were waited for.
    Counted(Box<AppSummary>, Vec<Name>),
}

pub(super) enum News {
    None,
    Status,
    Report(Box<AppSummary>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Phase {
    Asking(Stage),
    Counted,
    Failed(Failure),
}

#[derive(Debug)]
struct Live {
    name: Name,
    since: Instant,
    phase: Phase,
}

/// The machines being read, or as they were left when that ended.
pub(super) struct Machines {
    live: Vec<Live>,
    updates: Receiver<Update>,
    running: Running,
}

/// How much there is room to say about each machine.
#[derive(Clone, Copy)]
enum Room {
    Ample,
    Tight,
    Names,
}

struct Status {
    mark: &'static str,
    name: String,
    /// Follows the name, separator included.
    doing: String,
    /// How old the numbers on screen are while they wait to be replaced, and
    /// what the person can do about it.
    more: String,
    color: Color,
}

impl Drop for Machines {
    fn drop(&mut self) {
        self.running.stop();
    }
}

impl Machines {
    pub(super) fn idle() -> Self {
        Self {
            live: Vec::new(),
            updates: mpsc::channel().1,
            running: Running::default(),
        }
    }

    /// Asks every machine whose record is not fresh; `at_once` asks the fresh
    /// ones too. One that refused the login is left alone either way.
    pub(super) fn refresh(&mut self, config: &Config, machines: &[Machine], at_once: bool) {
        if self.busy() {
            return;
        }
        let due = due(machines, OffsetDateTime::now_utc(), at_once);
        self.live = due.iter().cloned().map(Live::new).collect();
        if due.is_empty() {
            return;
        }
        let (sender, updates) = mpsc::channel();
        self.updates = updates;
        self.running = Running::default();
        let fetcher = Store::open()
            .and_then(|store| Fetcher::new(store, config.offset(), self.running.clone()));
        let config = config.clone();
        thread::spawn(move || match fetcher {
            Ok(fetcher) => ask_all(
                due,
                |name, stage| fetcher.refresh(name, stage),
                || load_report(&config),
                &sender,
            ),
            Err(error) => {
                for name in due {
                    let failure = Failure::Unusable(format!("{error:#}"));
                    _ = sender.send(Update::Failed(name, failure));
                }
            }
        });
    }

    pub(super) fn busy(&self) -> bool {
        self.live
            .iter()
            .any(|live| matches!(live.phase, Phase::Asking(_)))
    }

    pub(super) fn poll(&mut self) -> News {
        let mut news = News::None;
        loop {
            match self.updates.try_recv() {
                Ok(Update::Stage(name, stage)) => self.set(&name, &Phase::Asking(stage)),
                Ok(Update::Failed(name, failure)) => self.set(&name, &Phase::Failed(failure)),
                Ok(Update::Counted(report, names)) => {
                    for name in names {
                        self.set(&name, &Phase::Counted);
                    }
                    return News::Report(report);
                }
                // The reading thread is gone: whoever it still owed an answer
                // would spin for good.
                Err(TryRecvError::Disconnected) if self.busy() => {
                    self.live
                        .iter_mut()
                        .filter(|live| matches!(live.phase, Phase::Asking(_)))
                        .for_each(|live| {
                            live.phase = Phase::Failed(Failure::Unusable("stopped".to_owned()));
                        });
                }
                Err(TryRecvError::Empty | TryRecvError::Disconnected) => return news,
            }
            news = News::Status;
        }
    }

    fn set(&mut self, name: &Name, phase: &Phase) {
        for live in &mut self.live {
            if live.name == *name {
                live.phase = phase.clone();
            }
        }
    }

    /// One row, the same on every tab and while scrolled. `shown` is what the
    /// numbers on screen were counted from.
    pub(super) fn line(&self, shown: &[Machine], width: u16) -> Line<'static> {
        let now = OffsetDateTime::now_utc();
        let statuses: Vec<_> = shown
            .iter()
            .map(|machine| {
                let live = self
                    .live
                    .iter()
                    .find(|live| live.name.as_str() == machine.name);
                status(machine, live, now)
            })
            .collect();
        let line = |room| {
            Line::from_iter(statuses.iter().enumerate().flat_map(|(index, status)| {
                let gap = if index == 0 { "" } else { "   " };
                let style = Style::default().fg(status.color);
                [Span::raw(gap), Span::styled(status.text(room), style)]
            }))
        };
        [Room::Ample, Room::Tight]
            .into_iter()
            .map(line)
            .find(|line| line.width() <= usize::from(width))
            .unwrap_or_else(|| line(Room::Names))
    }
}

impl Live {
    fn new(name: Name) -> Self {
        Self {
            name,
            since: Instant::now(),
            phase: Phase::Asking(Stage::Connecting),
        }
    }
}

impl Status {
    fn text(&self, room: Room) -> String {
        const TIGHT: usize = 40;
        let Self {
            mark,
            name,
            doing,
            more,
            color: _,
        } = self;
        match room {
            Room::Ample if !more.is_empty() => format!("{mark} {name}{doing} · {more}"),
            Room::Tight if doing.chars().count() > TIGHT => {
                let cut: String = doing.chars().take(TIGHT).collect();
                format!("{mark} {name}{cut}…")
            }
            Room::Ample | Room::Tight => format!("{mark} {name}{doing}"),
            Room::Names => format!("{mark} {name}"),
        }
    }
}

fn due(machines: &[Machine], now: OffsetDateTime, at_once: bool) -> Vec<Name> {
    machines
        .iter()
        .filter(|machine| {
            // Taken in what is now the future, by a clock set right since, a
            // record is not fresh, or it would be until that day comes.
            let fresh = machine.taken_at.is_some_and(|taken_at| {
                (time::Duration::ZERO..FRESH_FOR).contains(&elapsed(taken_at, now))
            });
            !machine.refused && (at_once || !fresh)
        })
        .filter_map(|machine| machine.name.parse().ok())
        .collect()
}

/// The machines are read side by side, but what they said is counted by this
/// one thread: counted by each on its own, the older of two reports could
/// arrive last and take the newer numbers back.
fn ask_all(
    due: Vec<Name>,
    ask: impl Fn(&Name, &dyn Fn(Stage)) -> Result<(), Failure> + Sync,
    count: impl Fn() -> Result<AppSummary>,
    updates: &Sender<Update>,
) {
    let asking = &ask;
    thread::scope(|scope| {
        let (answered, answers) = mpsc::channel();
        for name in due {
            let answered = answered.clone();
            scope.spawn(move || {
                let stage = |stage| _ = updates.send(Update::Stage(name.clone(), stage));
                match asking(&name, &stage) {
                    // One removed in the meantime is counted out just as one
                    // with a new record is counted in.
                    Ok(()) => _ = answered.send(name),
                    Err(failure) => _ = updates.send(Update::Failed(name, failure)),
                }
            });
        }
        drop(answered);
        while let Ok(first) = answers.recv() {
            let names: Vec<Name> = iter::once(first).chain(answers.try_iter()).collect();
            match count() {
                Ok(report) => _ = updates.send(Update::Counted(Box::new(report), names)),
                Err(error) => {
                    for name in names {
                        let failure = Failure::Unusable(format!("{error:#}"));
                        _ = updates.send(Update::Failed(name, failure));
                    }
                }
            }
        }
    });
}

fn status(machine: &Machine, live: Option<&Live>, now: OffsetDateTime) -> Status {
    const REFUSED: &str = " refused the login";
    const OFFLINE: &str = " offline";
    let age = machine.taken_at.map(|taken_at| age(taken_at, now));
    let counted = age.clone().unwrap_or_else(|| "not counted yet".to_owned());
    let showing = age.map_or_else(|| counted.clone(), |age| format!("showing {age}"));
    let say = |mark, color, doing: &str, more: String| Status {
        mark,
        name: machine.name.clone(),
        doing: doing.to_owned(),
        more,
        color,
    };
    let settled = |mark, color| {
        let missing = match machine.unreadable {
            0 => String::new(),
            some => format!("{} logs unreadable", format_count(some)),
        };
        say(mark, color, &format!(" {counted}"), missing)
    };
    let add_again = || format!("add it again · {showing}");
    let waited = live.map(|live| live.since.elapsed()).unwrap_or_default();
    let doing = match live.map(|live| &live.phase) {
        None if machine.refused => return say("!", HOT, REFUSED, add_again()),
        None => return settled("+", MUTED),
        Some(Phase::Counted) => return settled("✓", GREEN),
        Some(Phase::Failed(Failure::Refused)) => return say("!", HOT, REFUSED, add_again()),
        Some(Phase::Failed(Failure::Unusable(reason))) => {
            return say("!", HOT, &format!(": {reason}"), showing);
        }
        Some(Phase::Asking(Stage::Connecting)) if waited >= OFFLINE_AFTER => {
            return say("○", HOT, OFFLINE, showing);
        }
        Some(Phase::Failed(Failure::Offline)) => return say("○", HOT, OFFLINE, showing),
        Some(Phase::Asking(Stage::Connecting | Stage::Relayed)) => " connecting…",
        Some(Phase::Asking(Stage::SigningIn)) => " signing in…",
        Some(Phase::Asking(Stage::Preparing | Stage::Sending)) => " sending agent-walker…",
        Some(Phase::Asking(Stage::Reading)) => " reading logs…",
    };
    say(spinner(waited), GOLD, doing, showing)
}

fn spinner(waited: Duration) -> &'static str {
    let turns = waited
        .as_millis()
        .checked_div(TICK.as_millis())
        .and_then(|turns| usize::try_from(turns).ok())
        .unwrap_or(0);
    let shape = turns.checked_rem(SPINNER.len()).unwrap_or(0);
    SPINNER.get(shape).copied().unwrap_or("·")
}

fn age(taken_at: OffsetDateTime, now: OffsetDateTime) -> String {
    match elapsed(taken_at, now).whole_minutes() {
        ..1 => "just now".to_owned(),
        minutes @ 1..60 => format!("{minutes}m ago"),
        minutes @ 60..1440 => format!("{}h ago", minutes / 60),
        minutes => format!("{}d ago", minutes / 1440),
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use time::macros::datetime;

    use super::*;

    const NOW: OffsetDateTime = datetime!(2026-12-26 12:00 UTC);

    fn name(raw: &str) -> Name {
        raw.parse().unwrap()
    }

    fn machine(raw: &str, minutes_ago: i64) -> Machine {
        Machine {
            name: raw.to_owned(),
            taken_at: NOW.checked_sub(time::Duration::minutes(minutes_ago)),
            refused: false,
            unreadable: 0,
        }
    }

    fn report() -> AppSummary {
        load_report(&Config::demo()).unwrap()
    }

    fn being_read(names: &[&str]) -> (Machines, Sender<Update>) {
        let (sender, updates) = mpsc::channel();
        let machines = Machines {
            live: names.iter().map(|raw| Live::new(name(raw))).collect(),
            updates,
            running: Running::default(),
        };
        (machines, sender)
    }

    #[test]
    fn only_stale_machines_are_asked_unless_it_is_asked_for() {
        let refused = Machine {
            refused: true,
            ..machine("refused", 500)
        };
        let unread = Machine {
            taken_at: None,
            ..machine("unread", 0)
        };
        let all = [
            machine("fresh", 9),
            machine("stale", 10),
            machine("ahead", -60),
            refused,
            unread,
        ];
        let due_names = ["stale", "ahead", "unread"].map(name);
        assert_eq!(due(&all, NOW, false), due_names);
        assert_eq!(due(&all, NOW, true)[0], name("fresh"));
        assert_eq!(due(&all, NOW, true)[1..], due_names);
    }

    #[test]
    fn each_phase_says_what_happens_and_what_is_on_screen() {
        let live = |phase, waited_ms| Live {
            name: name("server"),
            since: Instant::now()
                .checked_sub(Duration::from_millis(waited_ms))
                .unwrap(),
            phase,
        };
        let text =
            |now: Option<&Live>, machine: &Machine| status(machine, now, NOW).text(Room::Ample);
        let shown = machine("server", 130);
        for (phase, waited, expected) in [
            (
                Phase::Asking(Stage::Connecting),
                0,
                "⠋ server connecting… · showing 2h ago",
            ),
            (
                Phase::Asking(Stage::Connecting),
                1000,
                "○ server offline · showing 2h ago",
            ),
            (
                Phase::Asking(Stage::SigningIn),
                3205,
                "⠋ server signing in… · showing 2h ago",
            ),
            (
                Phase::Asking(Stage::Reading),
                90,
                "⠙ server reading logs… · showing 2h ago",
            ),
            (
                Phase::Asking(Stage::Relayed),
                4005,
                "⠋ server connecting… · showing 2h ago",
            ),
            (
                Phase::Failed(Failure::Offline),
                0,
                "○ server offline · showing 2h ago",
            ),
            (
                Phase::Failed(Failure::Refused),
                0,
                "! server refused the login · add it again · showing 2h ago",
            ),
            (Phase::Counted, 0, "✓ server 2h ago"),
        ] {
            assert_eq!(text(Some(&live(phase, waited)), &shown), expected);
        }
        assert_eq!(text(None, &shown), "+ server 2h ago");
        let partly = Machine {
            unreadable: 3,
            ..shown.clone()
        };
        assert_eq!(text(None, &partly), "+ server 2h ago · 3 logs unreadable");
        let unread = Machine {
            taken_at: None,
            ..shown
        };
        assert_eq!(
            text(Some(&live(Phase::Asking(Stage::Reading), 0)), &unread),
            "⠋ server reading logs… · not counted yet"
        );
    }

    #[test]
    fn a_narrow_screen_keeps_every_machine_and_says_less_of_each() {
        let (mut machines, _sender) = being_read(&["server", "mac-mini"]);
        machines.live[0].phase = Phase::Failed(Failure::Unusable(
            "read /home/me/.claude/projects: Permission denied (os error 13)".to_owned(),
        ));
        let shown = [machine("server", 130), machine("mac-mini", 130)];
        let line = |width| {
            let line = machines.line(&shown, width);
            assert!(line.width() <= usize::from(width), "{line}");
            line.to_string()
        };
        assert!(line(150).contains("(os error 13) · showing"));
        assert!(line(80).ends_with("projects: Permis…   ⠋ mac-mini connecting…"));
        assert_eq!(line(40), "! server   ⠋ mac-mini");
    }

    #[test]
    fn a_machine_is_done_only_with_the_report_that_counts_it() {
        let (mut machines, sender) = being_read(&["server", "gpu"]);
        sender
            .send(Update::Stage(name("server"), Stage::Reading))
            .unwrap();
        assert!(matches!(machines.poll(), News::Status));
        assert!(matches!(machines.poll(), News::None));
        sender
            .send(Update::Counted(Box::new(report()), vec![name("server")]))
            .unwrap();
        assert!(matches!(machines.poll(), News::Report(_)));
        assert_eq!(machines.live[0].phase, Phase::Counted);
        assert!(machines.busy(), "gpu has not answered");
        sender
            .send(Update::Failed(name("gpu"), Failure::Offline))
            .unwrap();
        assert!(matches!(machines.poll(), News::Status));
        assert!(!machines.busy());
    }

    #[test]
    fn a_reader_that_dies_leaves_no_spinner_behind() {
        let (mut machines, sender) = being_read(&["server"]);
        drop(sender);
        assert!(matches!(machines.poll(), News::Status));
        assert!(!machines.busy());
        assert!(matches!(machines.poll(), News::None));
    }

    #[test]
    fn reports_are_counted_one_after_another() {
        let counting = Mutex::new(());
        let counts = Mutex::new(0);
        let (sender, updates) = mpsc::channel();
        ask_all(
            vec![name("one"), name("two"), name("three")],
            |name, _| match name.as_str() {
                "three" => Err(Failure::Refused),
                _ => Ok(()),
            },
            || {
                let _alone = counting.try_lock().expect("one count at a time");
                *counts.lock().unwrap() += 1;
                Ok(report())
            },
            &sender,
        );
        drop(sender);
        let mut counted = Vec::new();
        let mut failed = Vec::new();
        for update in updates {
            match update {
                Update::Counted(_, names) => counted.extend(names),
                Update::Failed(name, _) => failed.push(name),
                Update::Stage(..) => {}
            }
        }
        counted.sort();
        assert_eq!(counted, [name("one"), name("two")]);
        assert_eq!(failed, [name("three")]);
        assert!(*counts.lock().unwrap() <= 2);
    }
}
