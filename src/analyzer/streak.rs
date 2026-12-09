use std::collections::BTreeSet;

use time::Date;

pub(super) fn streaks(
    active_dates: &BTreeSet<Date>,
    period_start: Date,
    period_end: Date,
) -> (usize, usize) {
    let mut longest = 0_usize;
    let mut current_run = 0_usize;
    let mut date = Some(period_start);
    while let Some(day) = date.filter(|day| *day <= period_end) {
        if active_dates.contains(&day) {
            current_run = current_run.saturating_add(1);
            longest = longest.max(current_run);
        } else {
            current_run = 0;
        }
        date = day.next_day();
    }

    let mut current = 0_usize;
    let mut cursor = Some(period_end);
    while let Some(day) = cursor.filter(|day| *day >= period_start && active_dates.contains(day)) {
        current = current.saturating_add(1);
        cursor = day.previous_day();
    }

    (longest, current)
}
