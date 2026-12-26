use std::cell::Cell;
use std::io;
use std::panic;

use anyhow::{Context as _, Result};
use crossterm::cursor::{Hide, Show};
use crossterm::event::{self, Event, KeyEventKind};
use crossterm::execute;
use crossterm::terminal::{
    EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode,
};
use ratatui::Terminal;
use ratatui::backend::{CrosstermBackend, TestBackend};

use crate::app::{Config, load_first_report};
use crate::format::SPIN;
use crate::model::AppSummary;

use super::draw::draw;
use super::input::handle_key;
use super::machines::{Machines, News};
use super::state::UiState;

/// Render one provider tab of an already-loaded report to plain text. Used by the
/// hidden `--render` flag; keeps the TUI inspectable without a terminal session.
/// Takes the report by reference so the caller can load once and render every
/// tab from it, rather than re-scanning the logs per tab.
pub(crate) fn render_report_tab(
    config: &Config,
    report: &AppSummary,
    width: u16,
    height: u16,
    tab_index: usize,
) -> Result<String> {
    let state = UiState {
        config: config.clone(),
        tab_index: tab_index.min(report.providers.len().saturating_add(1)),
        report: report.clone(),
        status: String::new(),
        scroll: 0,
        max_scroll: Cell::new(0),
        share: None,
        machines: Machines::idle(),
    };
    let backend = TestBackend::new(width, height);
    let mut terminal = Terminal::new(backend).context("create test terminal backend")?;
    terminal
        .draw(|frame| draw(frame, &state))
        .context("draw Agent Walker UI to test backend")?;

    let buffer = terminal.backend().buffer();
    let mut out = String::new();
    for y in 0..buffer.area.height {
        let mut row = String::new();
        for x in 0..buffer.area.width {
            row.push_str(buffer[(x, y)].symbol());
        }
        out.push_str(row.trim_end());
        out.push('\n');
    }
    Ok(out)
}

pub(crate) fn run(config: Config) -> Result<()> {
    let report = load_first_report(&config)?;
    let mut state = UiState {
        config,
        report,
        tab_index: 0,
        status: String::new(),
        scroll: 0,
        max_scroll: Cell::new(0),
        share: None,
        machines: Machines::idle(),
    };

    let mut terminal = setup_terminal()?;
    install_panic_hook();
    state
        .machines
        .refresh(&state.config, &state.report.machines, false);
    let run_result = run_loop(&mut terminal, &mut state);
    let restore_result = restore_terminal(&mut terminal);
    run_result.and(restore_result)
}

/// crossterm's raw mode and alternate screen survive an unwind, so a panic
/// inside the draw/event loop would otherwise drop the user back to a dead
/// shell — no echo, no prompt. The hook leaves the alternate screen first, then
/// defers to the previous hook so the panic message prints on the normal screen
/// instead of the discarded alternate buffer.
fn install_panic_hook() {
    let original = panic::take_hook();
    panic::set_hook(Box::new(move |info| {
        _ = disable_raw_mode();
        _ = execute!(io::stdout(), LeaveAlternateScreen, Show);
        original(info);
    }));
}

fn setup_terminal() -> Result<Terminal<CrosstermBackend<io::Stdout>>> {
    enable_raw_mode().context("enable terminal raw mode")?;
    let mut stdout = io::stdout();
    let setup_result = execute!(stdout, EnterAlternateScreen, Hide)
        .context("enter alternate terminal screen")
        .and_then(|()| {
            let backend = CrosstermBackend::new(stdout);
            Terminal::new(backend).context("create terminal backend")
        });
    if setup_result.is_err() {
        _ = disable_raw_mode();
        _ = execute!(io::stdout(), LeaveAlternateScreen, Show);
    }
    setup_result
}

fn restore_terminal(terminal: &mut Terminal<CrosstermBackend<io::Stdout>>) -> Result<()> {
    let raw_result = disable_raw_mode().context("disable terminal raw mode");
    let screen_result = execute!(terminal.backend_mut(), LeaveAlternateScreen, Show)
        .context("leave alternate terminal screen");
    let cursor_result = terminal.show_cursor().context("restore terminal cursor");

    raw_result.and(screen_result).and(cursor_result)
}

fn run_loop(
    terminal: &mut Terminal<CrosstermBackend<io::Stdout>>,
    state: &mut UiState,
) -> Result<()> {
    loop {
        terminal
            .draw(|frame| draw(frame, state))
            .context("draw Agent Walker UI")?;
        // Nothing on screen changes by itself unless a machine is being read,
        // so otherwise block until the terminal delivers a key or a resize,
        // then draw once.
        loop {
            match state.machines.poll() {
                News::None => {}
                News::Status => break,
                News::Report(report) => {
                    // A reload in the meantime has counted what this one did.
                    if report.generated_at >= state.report.generated_at {
                        state.show(*report);
                    }
                    break;
                }
            }
            if state.machines.busy() && !event::poll(SPIN).context("wait for the terminal")? {
                break;
            }
            #[expect(
                clippy::wildcard_enum_match_arm,
                reason = "Any other event (focus, mouse, paste, a key release) does nothing; paste exists only with a crossterm feature"
            )]
            match event::read().context("read terminal event")? {
                Event::Key(key) if key.kind != KeyEventKind::Release => {
                    if handle_key(state, key.code, key.modifiers) {
                        return Ok(());
                    }
                    break;
                }
                Event::Resize(_, _) => break,
                _ => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use crossterm::event::{KeyCode, KeyModifiers};
    use ratatui::buffer::Cell as BufferCell;

    use super::*;
    use crate::app::load_report;

    fn state() -> UiState {
        let config = Config::demo();
        UiState {
            report: load_report(&config).unwrap(),
            config,
            tab_index: 0,
            status: String::new(),
            scroll: 0,
            max_scroll: Cell::new(0),
            share: None,
            machines: Machines::idle(),
        }
    }

    #[test]
    fn weekly_follows_total_and_survives_reload() {
        let mut state = state();
        state.report.providers.clear();
        state.previous_tab();
        assert!(state.is_weekly());
        handle_key(&mut state, KeyCode::Char('r'), KeyModifiers::NONE);
        assert!(state.is_weekly());
        assert_eq!(state.tabs().last().unwrap().0, "Weekly");
        state.previous_tab();
        assert_eq!(state.tab_index, state.report.providers.len());
        state.next_tab();
        assert!(state.is_weekly());
        state.next_tab();
        assert_eq!(state.tab_index, 0);
    }

    #[test]
    fn reload_preserves_the_provider_and_total() {
        let mut state = state();
        state.report.providers.reverse();
        let provider = state.current_summary().provider;
        handle_key(&mut state, KeyCode::Char('r'), KeyModifiers::NONE);
        assert_eq!(state.current_summary().provider, provider);
        state.report.providers.clear();
        state.tab_index = 0;
        handle_key(&mut state, KeyCode::Char('r'), KeyModifiers::NONE);
        assert_eq!(state.tab_index, state.report.providers.len());
    }

    #[test]
    fn status_and_shortcuts_are_visible_on_narrow_terminals() {
        let mut state = state();
        state.report.combined.scan_stats.files_seen = 0;
        for width in [32, 80, 140] {
            let mut terminal = Terminal::new(TestBackend::new(width, 44)).unwrap();
            terminal.draw(|frame| draw(frame, &state)).unwrap();
            let text: String = terminal
                .backend()
                .buffer()
                .content
                .iter()
                .map(BufferCell::symbol)
                .collect();
            assert!(text.contains("no agent logs found"));
            assert!(text.contains("CODEX_HOME"));
            assert!(text.contains("quit"));
            assert!(text.contains("s share"));
            assert!(text.contains("←→"));
        }
    }
}
