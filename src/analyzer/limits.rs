use std::collections::{BTreeMap, HashSet};

use time::{Date, UtcOffset};

use crate::model::{Collection, LimitDay, LimitsHistory};
use crate::timestamp::local_date;

/// Keep measured zero, missing samples, and no activity distinct so an unused
/// day cannot be mistaken for measured 0%.
pub(super) fn limits_history(
    collection: &Collection,
    window_start: Date,
    period_end: Date,
    local_offset: UtcOffset,
    active_days: &HashSet<Date>,
) -> Option<LimitsHistory> {
    let mut daily_peak: BTreeMap<Date, f64> = BTreeMap::new();
    for sample in &collection.rate_limit_samples {
        let Some(date) = local_date(sample.timestamp, local_offset) else {
            continue;
        };
        if date < window_start || date > period_end {
            continue;
        }
        let entry = daily_peak.entry(date).or_insert(0.0);
        if sample.used_percent > *entry {
            *entry = sample.used_percent;
        }
    }
    if daily_peak.is_empty() {
        return None;
    }

    let mut days = Vec::new();
    let mut peak: Option<(Date, f64)> = None;
    let mut date = window_start;
    while date <= period_end {
        let day = match daily_peak.get(&date) {
            Some(&value) => {
                if peak.is_none_or(|(_, best)| value > best) {
                    peak = Some((date, value));
                }
                LimitDay::Measured(value)
            }
            None if active_days.contains(&date) => LimitDay::NoSample,
            None => LimitDay::NoUse,
        };
        days.push((date, day));
        let Some(next) = date.next_day() else {
            break;
        };
        date = next;
    }
    Some(LimitsHistory { days, peak })
}
