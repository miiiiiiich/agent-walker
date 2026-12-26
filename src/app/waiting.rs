//! One line that keeps moving while the person waits: a terminal on which
//! nothing changes looks frozen.

use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use super::report::Awaited;
use crate::collector::logs_read;
use crate::format::{SPIN, spinner};
use crate::printed::{can_redraw, redraw};

/// Does `work`, which tells its steps, and says meanwhile what `line` makes of
/// the step and the time since it began, if anything. Nothing is said for the
/// first `quiet` of it, and no line is left behind.
pub(super) fn waiting<Step, Answer>(
    quiet: Duration,
    first: Step,
    line: impl Fn(Step, Duration) -> Option<String> + Sync,
    work: impl FnOnce(&dyn Fn(Step)) -> Answer,
) -> Answer
where
    Step: Copy + PartialEq + Send,
{
    if !can_redraw() {
        return work(&|_| {});
    }
    let started = Instant::now();
    let now = Mutex::new((first, started));
    let (finishing, finished) = mpsc::channel::<()>();
    let say = || {
        let (step, since) = *now.lock().unwrap_or_else(PoisonError::into_inner);
        let waited = started.elapsed();
        (waited >= quiet)
            .then(|| line(step, since.elapsed()))
            .flatten()
            .map(|line| format!("{} {line}", spinner(waited)))
    };
    thread::scope(|scope| {
        scope.spawn(move || {
            let mut shown = false;
            while finished.recv_timeout(SPIN) == Err(RecvTimeoutError::Timeout) {
                let text = say();
                if shown || text.is_some() {
                    redraw(text.as_deref().unwrap_or_default());
                }
                shown = text.is_some();
            }
            if shown {
                redraw("");
            }
        });
        let answer = work(&|step| {
            let mut now = now.lock().unwrap_or_else(PoisonError::into_inner);
            if now.0 != step {
                *now = (step, Instant::now());
            }
        });
        drop(finishing);
        answer
    })
}

/// Months of logs take seconds to read when the cache does not hold them: on
/// the first start, and after an update that reads them differently. An
/// ordinary start is through within the quiet second.
pub(super) fn waiting_for_numbers<Answer>(work: impl FnOnce(&dyn Fn(Awaited)) -> Answer) -> Answer {
    let line = |awaited, _| {
        Some(match awaited {
            Awaited::Logs => {
                let (read, found) = logs_read();
                reading(read, found)
            }
            Awaited::Prices => "fetching prices…".to_owned(),
        })
    };
    waiting(Duration::from_secs(1), Awaited::Logs, line, work)
}

/// The share of what has been found. It falls when more turns up: each agent's
/// logs are found on their own, and what is read may lead to earlier ones.
/// Never all of it: the sums are still to come.
fn reading(read: u64, found: u64) -> String {
    let percent = read.saturating_mul(100).checked_div(found);
    percent.map_or_else(
        || "reading logs…".to_owned(),
        |percent| format!("reading logs… {}%", percent.min(99)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_line_says_how_much_is_read_of_what_was_found() {
        assert_eq!(reading(0, 0), "reading logs…");
        assert_eq!(reading(7_999, 17_600), "reading logs… 45%");
        assert_eq!(reading(17_600, 17_600), "reading logs… 99%");
    }
}
