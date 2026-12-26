use ratatui::prelude::*;
use ratatui::widgets::{Block, Paragraph, Wrap};

use crate::format::format_count;
use crate::model::Summary;

use super::hero;
use super::modal;
use super::page;
use super::state::UiState;
use super::theme::{BLACK, DIM, HOT, MUTED, TEXT};

pub(super) fn draw(frame: &mut Frame<'_>, state: &UiState) {
    let area = frame.area();
    frame.render_widget(
        Block::default().style(Style::default().fg(TEXT).bg(BLACK)),
        area,
    );
    let padded = area.inner(Margin {
        horizontal: 2,
        vertical: 1,
    });

    let summary = state.current_summary();
    let width = padded.width;
    let status = if !state.status.is_empty() {
        &state.status
    } else if state.report.combined.scan_stats.files_seen == 0 {
        "no agent logs found · check ~/.claude and ~/.codex (CLAUDE_CONFIG_DIR / CODEX_HOME)"
    } else {
        ""
    };
    let status_height = if status.is_empty() {
        0
    } else if Line::raw(status).width() <= usize::from(width) {
        1
    } else if width >= 60 {
        2
    } else {
        4
    };
    let machines = state.machines.line(&state.report.machines, width);
    let [header, machine_row, body, message, footer] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(u16::from(!state.report.machines.is_empty())),
        Constraint::Min(4),
        Constraint::Length(status_height),
        Constraint::Length(1),
    ])
    .areas(padded);

    frame.render_widget(Paragraph::new(hero::header_line(state, width)), header);
    frame.render_widget(Paragraph::new(machines), machine_row);
    let lines = if state.is_weekly() {
        super::weekly::lines(&state.report, width)
    } else {
        page::page_lines(summary, width)
    };
    let scroll = clamp_scroll(state, lines.len(), body.height);
    frame.render_widget(Paragraph::new(lines).scroll((scroll, 0)), body);
    frame.render_widget(
        Paragraph::new(status)
            .style(Style::default().fg(HOT))
            .wrap(Wrap { trim: true }),
        message,
    );
    draw_footer(frame, footer, state, summary);

    if state.share.is_some() {
        modal::draw_share_modal(frame, padded, state);
    }
}

fn clamp_scroll(state: &UiState, content_lines: usize, viewport_height: u16) -> u16 {
    let max_scroll = u16::try_from(content_lines)
        .unwrap_or(u16::MAX)
        .saturating_sub(viewport_height);
    state.max_scroll.set(max_scroll);
    state.scroll.min(max_scroll)
}

fn draw_footer(frame: &mut Frame<'_>, area: Rect, state: &UiState, summary: &Summary) {
    let mut key_spans = vec![
        Span::styled("←→", Style::default().fg(MUTED)),
        Span::styled(" tabs   ", Style::default().fg(DIM)),
    ];
    if state.max_scroll.get() > 0 {
        key_spans.push(Span::styled("↑↓", Style::default().fg(MUTED)));
        key_spans.push(Span::styled(" scroll   ", Style::default().fg(DIM)));
    }
    key_spans.extend([
        Span::styled("s", Style::default().fg(MUTED)),
        Span::styled(
            if state.is_weekly() {
                " share Total   "
            } else {
                " share   "
            },
            Style::default().fg(DIM),
        ),
        Span::styled("r", Style::default().fg(MUTED)),
        Span::styled(" reload   ", Style::default().fg(DIM)),
        Span::styled("q", Style::default().fg(MUTED)),
        Span::styled(" quit", Style::default().fg(DIM)),
    ]);
    let keys = Line::from(key_spans);
    if keys.width() > usize::from(area.width) {
        frame.render_widget(
            Paragraph::new(if area.width >= 34 {
                "←→ tabs  r reload  q quit  s share"
            } else {
                "←→ r reload s share q quit"
            })
            .style(Style::default().fg(MUTED)),
            area,
        );
        return;
    }

    let scan = Line::from(Span::styled(
        format!(
            "{} files · {} lines · loaded in {}ms",
            format_count(summary.scan_stats.files_seen),
            format_count(summary.scan_stats.lines_seen),
            state.report.load_duration_ms
        ),
        Style::default().fg(DIM),
    ));

    frame.render_widget(Paragraph::new(keys.clone()), area);
    if keys.width().saturating_add(scan.width()).saturating_add(3) <= usize::from(area.width) {
        frame.render_widget(Paragraph::new(scan).alignment(Alignment::Right), area);
    }
}
