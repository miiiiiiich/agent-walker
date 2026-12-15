use std::iter;
use std::num::NonZeroU64;

use crate::format::format_tokens;
use crate::model::{ContextReason, ContextSummary, Summary};
use crate::ui::{theme, utils};
use ratatui::prelude::*;

/// Use per-call averages so continuing and starting fresh compare on the same scale.
pub(in crate::ui) fn context_lines(summary: &Summary, width: u16) -> Vec<Line<'static>> {
    let Some(context) = &summary.context else {
        return Vec::new();
    };
    if context.context_tokens == 0 {
        return Vec::new();
    }
    let total = context.effective_tokens;
    // Rows carry a value AND a share column; the shared `bar_width_for`
    // budgets only a count column, so size the bar for label + value + share
    // — and cap it like MODELS / SKILLS so a wide rail doesn't stretch this
    // panel's bars past every other section's.
    let bar_width = usize::from(width).saturating_sub(14 + 9 + 7).clamp(8, 24);
    if total == 0 {
        return vec![utils::section_title(
            "CONTEXT",
            &context_annotation(context, summary, width),
        )];
    }
    let mut lines = vec![
        utils::section_title("CONTEXT", &context_annotation(context, summary, width)),
        // Column legend: the value is input-equivalent tokens per call (so
        // "keep going" and "start fresh" compare directly), the share is the
        // row's slice of the effective total. Without it the values read as
        // raw totals.
        Line::from(Span::styled(
            format!(
                "{:>width$}",
                "per call  share",
                width = bar_width.saturating_add(14 + 9 + 7)
            ),
            Style::default().fg(theme::MUTED),
        )),
    ];
    let max = context
        .bands
        .iter()
        .map(|band| band.cached_effective)
        .chain(context.expired.iter().map(|reason| reason.effective))
        .chain(context.cold_start.iter().map(|reason| reason.effective))
        .chain(iter::once(context.uncached.effective))
        .chain(iter::once(context.unclassified_effective))
        .max()
        .unwrap_or(0);
    for band in context.bands.iter().filter(|band| band.calls > 0) {
        lines.push(utils::stat_bar_line(
            &band.label,
            theme::BLUE,
            utils::bar_fill(band.cached_effective, max, bar_width),
            bar_width,
            &per_call(band.cached_effective, band.calls),
            &share_label(band.cached_effective, total),
        ));
    }
    let uncached = (context.uncached.effective > 0).then_some(context.uncached.clone());
    // Volume from non-call events (sidechains, aggregate providers): part of
    // the share, no call to divide by.
    let unclassified = (context.unclassified_effective > 0).then_some(ContextReason {
        calls: 0,
        effective: context.unclassified_effective,
    });
    for (label, reason) in [
        ("expired", &context.expired),
        ("cold start", &context.cold_start),
        ("uncached", &uncached),
        ("other", &unclassified),
    ] {
        let Some(reason) = reason else { continue };
        lines.push(utils::stat_bar_line(
            label,
            theme::GOLD,
            utils::bar_fill(reason.effective, max, bar_width),
            bar_width,
            &per_call_reason(reason),
            &share_label(reason.effective, total),
        ));
    }
    lines
}

#[expect(
    clippy::cast_precision_loss,
    reason = "Display-only share of a u64 total."
)]
fn share_label(part: u64, total: u64) -> String {
    format!("{:.0}%", part as f64 / total.max(1) as f64 * 100.0)
}

fn per_call(effective: u64, calls: usize) -> String {
    let calls =
        NonZeroU64::new(u64::try_from(calls).unwrap_or(u64::MAX)).unwrap_or(NonZeroU64::MIN);
    let value = format_tokens(effective / calls);
    // A saturated counter must not push the share column off the rail.
    if value.chars().count() > 8 {
        ">999B".to_owned()
    } else {
        value
    }
}

fn per_call_reason(reason: &ContextReason) -> String {
    if reason.calls == 0 {
        return "—".to_owned();
    }
    per_call(reason.effective, reason.calls)
}

fn context_annotation(context: &ContextSummary, summary: &Summary, width: u16) -> String {
    let budget = usize::from(width).saturating_sub("▍ CONTEXT  ".chars().count());
    let cached = format!("{:.0}% cached", context.cached_share() * 100.0);
    // The window is spelled out here like SKILLS / MODES do, so the panel
    // never reads as an all-time figure.
    let effective = format_tokens(context.effective_tokens);
    let window = utils::window_label(summary);
    [
        format!("{window} · {cached} · {effective} effective input"),
        format!("{window} · {cached} · {effective} effective"),
        format!("{window} · {cached}"),
        window,
    ]
    .into_iter()
    .find(|text| text.chars().count() <= budget)
    .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::share::fixtures::sample_summary;

    fn rendered(line: &Line<'_>) -> String {
        line.spans
            .iter()
            .map(|span| span.content.as_ref())
            .collect()
    }

    #[test]
    fn renders_populated_bands_and_reasons_within_width() {
        let summary = sample_summary();
        let lines = context_lines(&summary, 100);
        let text: Vec<String> = lines.iter().map(rendered).collect();
        assert!(text[0].contains("30d · 95% cached"), "{:?}", text[0]);
        assert!(text[0].contains("effective input"), "{:?}", text[0]);
        assert_eq!(lines.len(), 2 + 3 + 4);
        assert!(
            text.iter()
                .any(|line| line.starts_with("other") && line.trim_end().ends_with('%'))
        );
        assert!(text.iter().any(|line| line.starts_with("uncached")));
        assert!(
            text[1].trim_start().starts_with("per call"),
            "{:?}",
            text[1]
        );
        assert!(text.iter().any(|line| line.starts_with("200-500K")));
        assert!(!text.iter().any(|line| line.starts_with("500K+")));
        assert!(text.iter().any(|line| line.starts_with("expired")));
        assert!(text.iter().any(|line| line.starts_with("cold start")));

        for width in [44_u16, 60, 80, 100] {
            let width_lines = context_lines(&summary, width);
            for line in &width_lines {
                let row = rendered(line);
                assert!(
                    row.chars().count() <= usize::from(width),
                    "{width}: {row:?}"
                );
            }
            assert!(rendered(&width_lines[0]).contains("30d"));
        }
    }

    #[test]
    fn saturated_values_stay_within_width() {
        let mut summary = sample_summary();
        if let Some(context) = summary.context.as_mut() {
            context.effective_tokens = u64::MAX;
            context.bands[0].cached_effective = u64::MAX;
            context.bands[0].calls = 1;
            if let Some(expired) = context.expired.as_mut() {
                expired.effective = u64::MAX;
                expired.calls = 1;
            }
        }
        for width in [44_u16, 100] {
            for line in context_lines(&summary, width) {
                let text = rendered(&line);
                assert!(
                    text.chars().count() <= usize::from(width),
                    "{width}: {text:?}"
                );
            }
        }
    }

    #[test]
    fn aggregate_only_and_unpriced_shapes() {
        let mut summary = sample_summary();
        if let Some(context) = summary.context.as_mut() {
            context.calls = 0;
            context.bands.iter_mut().for_each(|band| {
                band.calls = 0;
                band.cached_effective = 0;
            });
            context.expired = None;
            context.cold_start = None;
            context.uncached = ContextReason::default();
            context.unclassified_effective = 7_000_000;
            context.effective_tokens = 7_000_000;
        }
        let lines = context_lines(&summary, 100);
        let text: Vec<String> = lines.iter().map(rendered).collect();
        assert_eq!(lines.len(), 2 + 1, "{text:?}");
        assert!(
            text[2].starts_with("other") && text[2].contains('—'),
            "{:?}",
            text[2]
        );

        if let Some(context) = summary.context.as_mut() {
            context.unclassified_effective = 0;
            context.effective_tokens = 0;
        }
        assert_eq!(context_lines(&summary, 100).len(), 1);
    }

    #[test]
    fn absent_and_sessionless_shapes() {
        let mut summary = sample_summary();
        summary.context = None;
        assert_eq!(context_lines(&summary, 100), Vec::<Line<'_>>::new());

        let mut sessionless = sample_summary();
        if let Some(context) = sessionless.context.as_mut() {
            context.expired = None;
            context.cold_start = None;
        }
        let lines = context_lines(&sessionless, 100);
        assert_eq!(lines.len(), 2 + 3 + 2);
    }
}
