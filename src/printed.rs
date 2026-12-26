//! What the commands that print and exit write to the terminal.

mod clean;
#[cfg(test)]
mod tests;
mod text;

use std::env;
use std::io::{self, ErrorKind, IsTerminal as _, Write};

use anyhow::{Context as _, Result};
use crossterm::cursor::MoveToColumn;
use crossterm::execute;
use crossterm::style::Print;
use crossterm::terminal::{self, Clear, ClearType};
use ratatui::text::Line;
use tracing::level_filters::LevelFilter;

pub(crate) use clean::clean;

/// Narrower terminals draw at this width: below it a row cannot hold an ordinary value.
const MIN_WIDTH: u16 = 24;
const DEFAULT_WIDTH: u16 = 80;

pub(crate) struct Output {
    pub(crate) width: u16,
    pub(crate) color: bool,
}

pub(crate) fn output() -> Output {
    let is_terminal = io::stdout().is_terminal();
    Output {
        width: terminal_width(is_terminal).max(MIN_WIDTH),
        color: text::color_allowed(
            is_terminal,
            env::var_os("NO_COLOR").as_deref(),
            env::var_os("TERM").as_deref(),
        ),
    }
}

pub(crate) fn print(lines: &[Line<'_>], color: bool) -> Result<()> {
    print_bytes(&mut io::stdout().lock(), &render(lines, color)?).context("write to stdout")
}

pub(crate) fn print_text(text: &str) -> Result<()> {
    print_bytes(&mut io::stdout().lock(), text.as_bytes()).context("write to stdout")
}

pub(crate) fn eprint_text(text: &str) -> Result<()> {
    print_bytes(&mut io::stderr().lock(), text.as_bytes()).context("write to stderr")
}

/// Whether someone is looking at stderr, on a terminal that can draw over a
/// line it has shown, and no log lines come in between (`--verbose`).
pub(crate) fn can_redraw() -> bool {
    LevelFilter::current() < LevelFilter::DEBUG
        && text::color_allowed(
            io::stderr().is_terminal(),
            None,
            env::var_os("TERM").as_deref(),
        )
}

/// Puts `text` in place of the line the cursor is on. Cut to the terminal: the
/// rows of one that wraps would pile up.
pub(crate) fn redraw(text: &str) {
    let room = usize::from(terminal_width(true)).saturating_sub(1);
    let text: String = text.chars().take(room).collect();
    _ = execute!(
        io::stderr().lock(),
        MoveToColumn(0),
        Clear(ClearType::CurrentLine),
        Print(text)
    );
}

fn render(lines: &[Line<'_>], color: bool) -> Result<Vec<u8>> {
    let mut bytes = vec![b'\n'];
    bytes.extend(text::lines(lines, color)?);
    Ok(bytes)
}

fn print_bytes(out: &mut impl Write, bytes: &[u8]) -> io::Result<()> {
    match out.write_all(bytes).and_then(|()| out.flush()) {
        Err(error) if error.kind() == ErrorKind::BrokenPipe => Ok(()),
        other => other,
    }
}

fn terminal_width(is_terminal: bool) -> u16 {
    if !is_terminal {
        return DEFAULT_WIDTH;
    }
    // A pty nobody sized reports zero columns.
    terminal::size()
        .ok()
        .map(|(columns, _)| columns)
        .filter(|&columns| columns > 0)
        .unwrap_or(DEFAULT_WIDTH)
}
