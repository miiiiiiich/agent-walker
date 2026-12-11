use crate::format::{format_count, format_duration_ms};
use crate::model::{DurationSummary, Summary};
use crate::ui::{theme, utils};
use ratatui::prelude::*;

/// An interrupt-only window keeps its count visible without zero percentiles or empty bars.
pub(in crate::ui) fn duration_lines(summary: &Summary, width: u16) -> Vec<Line<'static>> {
    let duration = summary.completion_duration.as_ref();
    if duration.is_none() && summary.interrupted == 0 {
        return Vec::new();
    }
    let title = utils::section_title(
        "TURN LENGTH",
        &completion_annotation(duration, summary.interrupted, width),
    );
    let Some(duration) = duration else {
        return vec![title];
    };
    let max = duration
        .buckets
        .iter()
        .map(|bucket| bucket.count)
        .max()
        .unwrap_or(0);
    let mut lines = vec![
        title,
        Line::from(vec![
            Span::styled("p50 ", Style::default().fg(theme::MUTED)),
            Span::styled(
                format_duration_ms(duration.p50_ms),
                Style::default()
                    .fg(theme::TEXT)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled("   p90 ", Style::default().fg(theme::MUTED)),
            Span::styled(
                format_duration_ms(duration.p90_ms),
                Style::default().fg(theme::TEXT),
            ),
            Span::styled("   max ", Style::default().fg(theme::MUTED)),
            Span::styled(
                format_duration_ms(duration.max_ms),
                Style::default().fg(theme::TEXT),
            ),
        ]),
    ];
    let bar_width = utils::bar_width_for(width);
    for bucket in &duration.buckets {
        lines.push(utils::count_bar_line(
            &bucket.label,
            bucket.count,
            max,
            bar_width,
            theme::BLUE,
        ));
    }
    lines
}

/// Drop annotations that do not fit rather than clipping them mid-word.
fn completion_annotation(
    duration: Option<&DurationSummary>,
    interrupted: usize,
    width: u16,
) -> String {
    let budget = usize::from(width).saturating_sub("▍ TURN LENGTH  ".chars().count());
    let fitted = |candidates: [String; 2], fallback: String| {
        candidates
            .into_iter()
            .find(|text| text.chars().count() <= budget)
            .unwrap_or(fallback)
    };
    let interrupted_label = format_count(interrupted);
    let Some(duration) = duration else {
        return fitted(
            [
                format!("{interrupted_label} interrupted"),
                format!("{interrupted_label} esc"),
            ],
            String::new(),
        );
    };
    let autonomous = duration.long_turns();
    let base = format!(
        "{} turns · {} ran ≥20m",
        format_count(duration.count),
        format_count(autonomous)
    );
    if interrupted == 0 {
        return base;
    }
    fitted(
        [
            format!("{base} · {interrupted_label} interrupted"),
            format!("{base} · {interrupted_label} esc"),
        ],
        base,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::share::fixtures::sample_summary;

    fn summary_with_interrupts(interrupted: usize) -> Summary {
        let mut summary = sample_summary();
        summary.interrupted = interrupted;
        summary
    }

    fn rendered(line: &Line<'_>) -> String {
        line.spans
            .iter()
            .map(|span| span.content.as_ref())
            .collect()
    }

    #[test]
    fn completion_title_fits_narrow_rails() {
        let summary = summary_with_interrupts(12);

        let wide = duration_lines(&summary, 100);
        let title = rendered(&wide[0]);
        assert!(title.contains("12 interrupted"), "{title:?}");

        let narrow = duration_lines(&summary, 44);
        let narrow_title = rendered(&narrow[0]);
        assert!(narrow_title.chars().count() <= 44, "{narrow_title:?}");
        assert!(!narrow_title.contains("interrupted"), "{narrow_title:?}");

        let zero = duration_lines(&summary_with_interrupts(0), 100);
        let zero_title = rendered(&zero[0]);
        assert!(!zero_title.contains("esc") && !zero_title.contains("interrupted"));
    }

    #[test]
    fn interrupt_only_window_renders_title_only() {
        let mut summary = summary_with_interrupts(3);
        summary.completion_duration = None;

        let lines = duration_lines(&summary, 100);

        assert_eq!(lines.len(), 1);
        let title = rendered(&lines[0]);
        assert!(title.contains("3 interrupted"), "{title:?}");
        assert!(!title.contains("turns"), "{title:?}");

        let narrow = duration_lines(&summary, 20);
        let narrow_title = rendered(&narrow[0]);
        assert!(narrow_title.chars().count() <= 20, "{narrow_title:?}");
        assert!(!narrow_title.contains("interrupted"), "{narrow_title:?}");

        let mut silent = summary_with_interrupts(0);
        silent.completion_duration = None;
        assert_eq!(duration_lines(&silent, 100), Vec::<Line<'_>>::new());
    }
}
