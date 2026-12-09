use std::collections::BTreeMap;

use time::{Date, UtcOffset};

use crate::model::{Collection, CreditsHistory};
use crate::timestamp::local_date;

#[expect(
    clippy::cast_precision_loss,
    reason = "Credits are shown rounded; a day would need millions of AIU before rounding could tie two peak days."
)]
pub(super) fn credits_history(
    collection: &Collection,
    window_start: Date,
    period_end: Date,
    local_offset: UtcOffset,
) -> Option<CreditsHistory> {
    let mut daily: BTreeMap<Date, u64> = BTreeMap::new();
    for sample in &collection.credit_samples {
        let Some(date) = local_date(sample.timestamp, local_offset) else {
            continue;
        };
        if date < window_start || date > period_end {
            continue;
        }
        let entry = daily.entry(date).or_insert(0);
        *entry = entry.saturating_add(sample.nano_aiu);
    }
    if daily.is_empty() {
        return None;
    }

    let mut days = Vec::new();
    let mut total_nano = 0_u64;
    let mut peak: Option<(Date, f64)> = None;
    let mut date = window_start;
    while date <= period_end {
        let nano = daily.get(&date).copied().unwrap_or(0);
        total_nano = total_nano.saturating_add(nano);
        let credits = nano as f64 / 1e9;
        if nano > 0 && peak.is_none_or(|(_, best)| credits > best) {
            peak = Some((date, credits));
        }
        days.push((date, credits));
        let Some(next) = date.next_day() else {
            break;
        };
        date = next;
    }
    Some(CreditsHistory {
        days,
        total: total_nano as f64 / 1e9,
        peak,
    })
}
