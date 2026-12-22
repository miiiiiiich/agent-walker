mod breakdown;

use std::cmp::Reverse;

use ratatui::prelude::*;
use time::{Date, Duration};

use super::badge::badge_with_height;
use super::page::{centre_lines, join_columns};
use super::theme::{self, GOLD, MUTED, TEAL, TEXT};
use super::utils::{bar_fill, month_abbrev, section_title, weekday_index};
use crate::codename::{self, Codename};
use crate::format::{format_hours, format_tokens};
use crate::model::{ActiveTimeSummary, AppSummary, DailyStat, Summary};

struct Metric {
    label: &'static str,
    left: String,
    right: String,
    delta: String,
}

struct Week {
    start: Date,
    end: Date,
}

impl Week {
    const fn ending(end: Date) -> Self {
        Self {
            start: end.saturating_sub(Duration::days(6)),
            end,
        }
    }

    fn days<'data>(&self, summary: &'data Summary) -> impl Iterator<Item = &'data DailyStat> {
        let range = self.start..=self.end;
        summary
            .daily
            .iter()
            .filter(move |day| range.contains(&day.date))
    }

    fn tokens(&self, summary: &Summary) -> u64 {
        self.days(summary)
            .map(|day| day.usage.token_volume())
            .fold(0, u64::saturating_add)
    }

    fn active_ms(&self, time: &ActiveTimeSummary) -> u64 {
        time.daily_active_ms
            .iter()
            .filter(|(date, _)| (self.start..=self.end).contains(date))
            .map(|(_, ms)| *ms)
            .fold(0, u64::saturating_add)
    }

    fn codename(&self, summary: &Summary) -> Option<Codename> {
        let volume = self.tokens(summary);
        if volume == 0 {
            return None;
        }
        let mut hourly = [0_u64; 24];
        let mut active_days = 0_usize;
        for (_, hours) in summary.recent_hourly.range(self.start..=self.end) {
            active_days = active_days.saturating_add(1);
            for (sum, value) in hourly.iter_mut().zip(hours) {
                *sum = sum.saturating_add(*value);
            }
        }
        Some(codename::for_window(volume, 7, active_days, &hourly))
    }

    fn badge(&self, total: &Summary, name: &str, color: Color, width: u16) -> Vec<Line<'static>> {
        let mut lines = vec![self.label(name, color, width)];
        let Some(code) = self.codename(total) else {
            lines.push(Line::from("No tokens recorded").fg(MUTED));
            return lines;
        };
        if width >= 70 {
            lines.extend(badge_with_height(&code, 10));
        } else {
            let rank = code.rank.letters().unwrap_or("—");
            lines.push(
                Line::from(format!("  {rank}  {}", code.title()))
                    .fg(color)
                    .bold(),
            );
        }
        lines
    }

    fn label(&self, name: &str, color: Color, width: u16) -> Line<'static> {
        let dates = if width < 33 {
            format!(
                "{} {} – {} {}",
                month_abbrev(self.start.month()),
                self.start.day(),
                month_abbrev(self.end.month()),
                self.end.day()
            )
        } else {
            format!("{} – {}", self.start, self.end)
        };
        Line::from(vec![format!("{name:<10}").fg(color).bold(), dates.fg(TEXT)])
    }
}

fn change(last: f64, previous: f64) -> String {
    if previous == 0.0 {
        return "—".into();
    }
    let percent = (last / previous - 1.0) * 100.0;
    if percent.abs() < 0.5 {
        "0%".into()
    } else {
        format!("{percent:+.0}%")
    }
}

#[expect(
    clippy::cast_precision_loss,
    reason = "Rounded display percentage only."
)]
fn comparison(
    label: &'static str,
    recent: u64,
    earlier: u64,
    display: fn(u64) -> String,
) -> Metric {
    Metric {
        label,
        left: display(recent),
        right: display(earlier),
        delta: change(recent as f64, earlier as f64),
    }
}

fn overview(width: u16, rows: &[Metric]) -> Vec<Line<'static>> {
    let widest = |field: fn(&Metric) -> &str| {
        rows.iter()
            .map(|row| field(row).chars().count())
            .max()
            .unwrap_or(0)
    };
    let left = widest(|row| &row.left).max("Last".len());
    let right = widest(|row| &row.right).max("Previous".len());
    let label = widest(|row| row.label);
    let room = usize::from(width).saturating_sub(left.saturating_add(right).saturating_add(label));
    if room < 2 {
        let right = usize::from(width)
            .saturating_sub(left)
            .max(right.saturating_add(1));
        let values = |last: &str, previous: &str| {
            Line::from(vec![
                format!("{last:>left$}").fg(GOLD),
                format!("{previous:>right$}").fg(MUTED),
            ])
        };
        let mut lines = vec![values("Last", "Previous")];
        for row in rows {
            lines.push(Line::from(row.label).fg(TEXT));
            lines.push(values(&row.left, &row.right).bold());
        }
        return lines;
    }
    let delta = widest(|row| &row.delta);
    let change = if room >= delta.saturating_add(3) {
        delta.saturating_add(1)
    } else {
        0
    };
    let gap = room.saturating_sub(change).saturating_add(1) / 3;
    let inset = room
        .saturating_sub(change)
        .saturating_sub(gap.saturating_mul(2))
        / 2;
    let render = |last: &str, name: &str, diff: &str, previous: &str| {
        let diff = if change == 0 || diff == "—" {
            ""
        } else {
            diff
        };
        let value = |span: Span<'static>| if name.is_empty() { span } else { span.bold() };
        Line::from(vec![
            value(format!("{:inset$}{last:>left$}", "").fg(GOLD)),
            format!("{:gap$}{name:<label$}{diff:>change$}{:gap$}", "", "").fg(TEXT),
            value(format!("{previous:>right$}").fg(MUTED)),
        ])
    };
    let mut lines = vec![render("Last", "", "", "Previous")];
    lines.extend(
        rows.iter()
            .map(|row| render(&row.left, row.label, &row.delta, &row.right)),
    );
    lines
}

fn bars(
    width: u16,
    label: &str,
    color: Color,
    recent: u64,
    earlier: u64,
    scale: u64,
) -> Line<'static> {
    chart(
        width,
        label,
        color,
        [recent, earlier],
        scale,
        [recent, earlier].map(format_tokens),
        10,
    )
}

fn chart(
    width: u16,
    label: &str,
    color: Color,
    [recent, earlier]: [u64; 2],
    scale: u64,
    [left_value, right_value]: [String; 2],
    center: usize,
) -> Line<'static> {
    let side = usize::from(width).saturating_sub(center.saturating_add(2)) / 2;
    let digits = format_tokens(scale).len().max(7);
    let show_values = side >= digits.saturating_add(5);
    let track = if show_values {
        side.saturating_sub(digits).saturating_sub(1)
    } else {
        side
    };
    let fill = |value, block: &str| match bar_fill(value, scale, track) {
        0 if value > 0 && track > 0 => "·".to_owned(),
        cells => block.repeat(cells),
    };
    let left = fill(recent, "█");
    let right = fill(earlier, "▒");
    let mut row = Line::default();
    if show_values {
        row.push_span(format!("{left_value:>digits$} ").fg(MUTED));
    }
    row.push_span(format!("{left:>track$}").fg(GOLD));
    let mut label = super::utils::compact_label(label, center);
    label.retain(|ch| !ch.is_control());
    if Span::raw(&label).width() > center {
        while Span::raw(&label).width() >= center && !label.is_empty() {
            label.pop();
        }
        label.push('…');
    }
    let label = Span::raw(label);
    let space = center.saturating_sub(label.width());
    row.push_span(" ".repeat((space / 2).saturating_add(1)));
    row.push_span(label.fg(color).bold());
    row.push_span(" ".repeat(space.div_ceil(2).saturating_add(1)));
    row.push_span(format!("{right:<track$}").fg(MUTED));
    if show_values {
        row.push_span(format!(" {right_value:<digits$}").fg(MUTED));
    }
    row
}

pub(super) fn lines(report: &AppSummary, width: u16) -> Vec<Line<'static>> {
    let total = &report.combined;
    let last = Week::ending(total.period_end.saturating_sub(Duration::DAY));
    let previous = Week::ending(last.end.saturating_sub(Duration::weeks(1)));
    let mut out = vec![
        Line::default(),
        section_title("WEEKLY REVIEW", "7 full days"),
    ];
    let left = last.badge(total, "Last", GOLD, width);
    let right = previous.badge(total, "Previous", MUTED, width);
    if width >= 70 {
        let half = usize::from(width) / 2;
        out.extend(join_columns(
            &centre_lines(left, half),
            &centre_lines(right, half),
            half,
        ));
    } else {
        out.extend(left);
        out.extend(right);
    }
    out.push(Line::default());
    let current = last.tokens(total);
    let prior = previous.tokens(total);
    let work = breakdown::work_style(total, width, [current, prior]);
    let has_tokens = current > 0 || prior > 0;
    let work_time = total.active_time.as_ref().and_then(|time| {
        let recent = last.active_ms(time);
        let earlier = previous.active_ms(time);
        (recent > 0 || earlier > 0).then(|| comparison("Work time", recent, earlier, format_hours))
    });
    if !has_tokens && work_time.is_none() && work.is_empty() {
        return out;
    }
    let mut rows = Vec::new();
    if has_tokens {
        rows.push(comparison("Tokens", current, prior, format_tokens));
    }
    rows.extend(work_time);
    let breakdown = has_tokens.then(|| breakdown::Breakdown::new(total, &last, &previous));
    if let Some(data) = &breakdown {
        rows.push(data.cost_metric());
    }
    out.extend(overview(width, &rows));
    let Some(breakdown) = breakdown else {
        out.extend(work);
        return out;
    };
    out.push(Line::default());
    out.push(section_title("AGENTS", "tokens"));
    let mut shifts: Vec<_> = report
        .providers
        .iter()
        .map(|summary| {
            let recent = last.tokens(summary);
            let earlier = previous.tokens(summary);
            (recent.abs_diff(earlier), summary.provider, recent, earlier)
        })
        .filter(|(_, _, recent, earlier)| *recent > 0 || *earlier > 0)
        .collect();
    shifts.sort_by_key(|&(_, provider, recent, earlier)| {
        (Reverse(recent.saturating_add(earlier)), provider.label())
    });
    let scale = shifts
        .iter()
        .map(|&(_, _, recent, earlier)| recent.max(earlier))
        .max()
        .unwrap_or(0);
    for &(_, provider, recent, earlier) in &shifts {
        out.push(bars(
            width,
            provider.label(),
            theme::provider_color(provider),
            recent,
            earlier,
            scale,
        ));
    }
    if let Some((delta, provider, recent, earlier)) = shifts.into_iter().max_by_key(|shift| shift.0)
        && delta > 0
        && current > 0
        && prior > 0
    {
        let sign = if recent > earlier { "+" } else { "−" };
        out.push(
            Line::from(format!(
                "Top shift  {} {sign}{} tokens",
                provider.label(),
                format_tokens(delta)
            ))
            .fg(TEAL),
        );
    }
    out.push(Line::default());
    out.extend(work);
    out.extend(daily_lines(total, &last, &previous, width));
    breakdown.append_rankings(&mut out, width);
    out
}

fn daily_lines(total: &Summary, last: &Week, previous: &Week, width: u16) -> Vec<Line<'static>> {
    let mut out = vec![section_title("DAILY", "tokens · same weekday")];
    let peak = last
        .days(total)
        .map(|day| day.usage.token_volume())
        .max()
        .unwrap_or(0);
    let scale = previous
        .days(total)
        .map(|day| day.usage.token_volume())
        .fold(peak, u64::max);
    let mut pairs: Vec<_> = last.days(total).zip(previous.days(total)).collect();
    pairs.sort_unstable_by_key(|(day, _)| weekday_index(day.date));
    for (day, old) in pairs {
        let volume = day.usage.token_volume();
        let label = format!("{:.3}", day.date.weekday().to_string());
        let color = if volume == peak && peak > 0 {
            GOLD
        } else {
            TEXT
        };
        out.push(bars(
            width,
            &label,
            color,
            volume,
            old.usage.token_volume(),
            scale,
        ));
    }
    if let Some(day) = last
        .days(total)
        .find(|day| peak > 0 && day.usage.token_volume() == peak)
    {
        out.push(Line::default());
        out.push(
            Line::from(format!(
                "Peak  {} {} · {} tokens",
                month_abbrev(day.date.month()),
                day.date.day(),
                format_tokens(peak)
            ))
            .fg(GOLD),
        );
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{Config, load_report};
    use crate::model::TokenUsage;
    use time::macros::date;

    #[test]
    fn both_weeks_share_a_scale_and_distinguish_small_values_from_zero() {
        let row = bars(32, "Mon", TEXT, 5, 10, 10).to_string();
        assert_eq!(row.matches('█').count(), 5);
        assert_eq!(row.matches('▒').count(), 10);
        let small = bars(32, "Tue", TEXT, 1, 0, 100);
        assert_eq!(small.width(), 32);
        assert_eq!(small.to_string().trim(), "·    Tue");
        assert_eq!(bars(32, "Wed", TEXT, 0, 0, 0).to_string().trim(), "Wed");
    }

    #[test]
    fn overview_keeps_columns_when_a_delta_is_missing() {
        let rows = [
            Metric {
                label: "Tokens",
                left: "4.4B".into(),
                right: "4.9B".into(),
                delta: "-10%".into(),
            },
            Metric {
                label: "Work time",
                left: "84h 38m".into(),
                right: "110h 47m".into(),
                delta: "+2%".into(),
            },
            Metric {
                label: "Est. API cost",
                left: "$2,384+".into(),
                right: "$3,154".into(),
                delta: "—".into(),
            },
        ];
        for width in 16..30 {
            let lines = overview(width, &rows);
            assert_eq!(lines.len(), 7);
            assert!(lines.iter().all(|line| line.width() <= usize::from(width)));
        }
        for width in 30..=120 {
            let lines = overview(width, &rows);
            let [header, tokens, work, cost] = lines.as_slice() else {
                panic!("expected four rows")
            };
            for row in &lines {
                assert_eq!(row.width(), header.width());
                assert!(row.width() <= usize::from(width));
            }
            assert_eq!(
                header.to_string().find("Last"),
                tokens.to_string().find("4.4B")
            );
            assert_eq!(
                tokens.to_string().find("Tokens"),
                work.to_string().find("Work time")
            );
            assert_eq!(
                tokens.to_string().find("Tokens"),
                cost.to_string().find("Est. API cost")
            );
            assert_eq!(tokens.to_string().find('%'), work.to_string().find('%'));
            assert_eq!(tokens.to_string().contains('%'), width >= 35);
            assert!(!cost.to_string().contains('%'));
            assert!(header.to_string().ends_with("Previous"));
            assert!(work.to_string().ends_with("110h 47m"));
            assert!(cost.to_string().ends_with("$3,154"));
        }
    }

    #[test]
    fn bar_values_follow_the_legend_and_fit_the_available_width() {
        assert_eq!(
            overview(36, &[])
                .first()
                .unwrap()
                .to_string()
                .split_whitespace()
                .collect::<Vec<_>>(),
            ["Last", "Previous"]
        );
        let row = bars(36, "Mon", TEXT, 1_200_000_000, 600_000_000, 1_200_000_000);
        assert_eq!(row.width(), 36);
        assert_eq!(
            row.to_string().split_whitespace().collect::<Vec<_>>(),
            ["1.2B", "████", "Mon", "▒▒", "600.0M"]
        );
    }

    #[test]
    fn weekly_stats_match_independent_seven_day_reports() {
        use crate::analyzer::summarize;
        use crate::demo::demo_collections;
        use crate::model::{Collection, SourceKind};
        use std::path::PathBuf;
        use time::UtcOffset;
        use time::macros::{datetime, offset};

        let now = datetime!(2027-01-03 14:00 UTC);
        let offset: UtcOffset = offset!(+09:00);
        let yesterday = now.saturating_sub(Duration::DAY);
        let mut logs = Collection::combined(PathBuf::new(), &demo_collections(now, 30));
        for event in &mut logs.usage_events {
            if event
                .timestamp
                .is_some_and(|ts| ts > now.saturating_sub(Duration::days(5)))
            {
                event.source_kind = SourceKind::Background;
            }
        }
        if let Some(event) = logs.usage_events.iter_mut().find(|event| {
            event
                .timestamp
                .is_some_and(|ts| ts > now.saturating_sub(Duration::days(3)) && ts <= yesterday)
        }) {
            event.source_kind = SourceKind::Subagent;
        }
        let total = summarize(&logs, now, 30, offset);
        assert!(total.weeks[0].subagent_tokens > 0);
        for (stats, end) in total
            .weeks
            .iter()
            .zip([yesterday, yesterday.saturating_sub(Duration::weeks(1))])
        {
            let expected = summarize(&logs, end, 7, offset);
            let week = Week::ending(expected.period_end);
            assert_eq!(stats.sessions, u64::try_from(expected.sessions).unwrap());
            assert!((stats.parallel - expected.orchestration.avg_concurrency).abs() < 1e-9);
            for skill in &expected.skills {
                assert_eq!(
                    stats.skills.get(&skill.name),
                    Some(&skill.usage.token_volume())
                );
            }
            assert_eq!(
                stats.subagent_tokens,
                expected
                    .agents
                    .iter()
                    .map(|agent| agent.usage.token_volume())
                    .sum::<u64>()
            );
            assert_eq!(
                week.codename(&total),
                Some(codename::for_summary(&expected))
            );
        }
        assert!(
            Week::ending(date!(2025 - 01 - 01))
                .codename(&total)
                .is_none()
        );
    }

    #[test]
    fn weekly_overview_precedes_model_and_skill_rankings() {
        let report = load_report(&Config::demo()).unwrap();
        let rows = lines(&report, 76);
        let mut rendered = rows.iter().map(ToString::to_string);
        for title in ["AGENTS", "WORK STYLE", "DAILY", "MODELS", "SKILLS"] {
            assert!(
                rendered.any(|line| line.contains(title)),
                "missing or out of order: {title}"
            );
        }
    }

    #[test]
    fn duration_only_weeks_show_work_time() {
        let mut report = load_report(&Config::demo()).unwrap();
        let total = &mut report.combined;
        total.daily.clear();
        total.model_daily.clear();
        total.weeks = Default::default();
        total.active_time = Some(ActiveTimeSummary {
            daily_active_ms: vec![(total.period_end.saturating_sub(Duration::DAY), 3_600_000)],
            ..ActiveTimeSummary::default()
        });
        let rows = lines(&report, 76);
        assert!(rows.iter().any(|line| {
            let text = line.to_string();
            text.contains("Work time") && text.contains("1h 00m")
        }));
        assert!(
            !rows
                .iter()
                .any(|line| line.to_string().contains("API cost"))
        );
    }

    #[test]
    fn todays_usage_does_not_change_the_weekly_review() {
        let mut report = load_report(&Config::demo()).unwrap();
        let before = lines(&report, 80);
        let total = &mut report.combined;
        let day = total.daily.last_mut().unwrap();
        assert_eq!(day.date, total.period_end);
        day.usage.input_tokens = u64::MAX;
        report.providers.reverse();
        assert_eq!(lines(&report, 80), before);
    }

    #[test]
    fn session_only_weeks_still_show_work_style() {
        let mut report = load_report(&Config::demo()).unwrap();
        report.combined.daily.clear();
        report.combined.model_daily.clear();
        report.combined.weeks = Default::default();
        report.combined.weeks[0].sessions = 4;
        let rows = lines(&report, 76);
        assert!(
            rows.iter()
                .any(|line| line.to_string().contains("Sessions"))
        );
        assert!(
            !rows
                .iter()
                .any(|line| line.to_string().contains("API cost"))
        );
    }

    #[test]
    fn daily_rows_stay_monday_first_for_every_rolling_window() {
        let total = load_report(&Config::demo()).unwrap().combined;
        let weekdays = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
        for offset in 0..7 {
            let end = total.period_end.saturating_sub(Duration::days(offset));
            let last = Week::ending(end);
            let previous = Week::ending(end.saturating_sub(Duration::weeks(1)));
            let rows = daily_lines(&total, &last, &previous, 76);
            assert!(rows.len() >= 8);
            for (row, name) in rows.iter().skip(1).zip(weekdays) {
                let text = row.to_string();
                assert!(text.contains(name));
                assert!(!text.contains("today"));
            }
        }
    }

    #[test]
    fn weeks_cross_years_without_overlapping() {
        let mut report = load_report(&Config::demo()).unwrap();
        let total = &mut report.combined;
        total.period_end = date!(2027 - 01 - 04);
        for (index, day) in total.daily.iter_mut().rev().enumerate() {
            day.date = total
                .period_end
                .saturating_sub(Duration::days(i64::try_from(index).unwrap()));
            day.usage = TokenUsage {
                input_tokens: match index {
                    1..=7 => 2,
                    8..=14 => 1,
                    _ => 100,
                },
                ..Default::default()
            };
        }
        let text = lines(&report, 80)
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join("\n");
        assert!(text.contains("2026-12-28 – 2027-01-03"));
        assert!(text.contains("2026-12-21 – 2026-12-27"));
        assert!(
            text.split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
                .contains("14 Tokens +100% 7")
        );
        assert_eq!(change(100.0, 0.0), "—");
        assert_eq!(change(0.0, 100.0), "-100%");
    }
}
