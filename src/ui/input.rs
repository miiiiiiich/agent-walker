use crossterm::event::{KeyCode, KeyModifiers};

use crate::app::load_report;
use crate::share::{self, ShareCard};

use super::state::{SHARE_ACTIONS, ShareModal, UiState};

pub(super) fn handle_key(state: &mut UiState, code: KeyCode, modifiers: KeyModifiers) -> bool {
    if modifiers.contains(KeyModifiers::CONTROL) && code == KeyCode::Char('c') {
        return true;
    }
    if state.share.is_some() {
        handle_share_key(state, code);
        return false;
    }
    #[expect(
        clippy::wildcard_enum_match_arm,
        reason = "Any other key does nothing; listing crossterm's other key codes would bury the bound ones"
    )]
    match code {
        KeyCode::Esc | KeyCode::Char('q') => return true,
        KeyCode::Char('s') => state.share = Some(ShareModal::new()),
        KeyCode::Tab | KeyCode::Right | KeyCode::Char('l') => state.next_tab(),
        KeyCode::BackTab | KeyCode::Left | KeyCode::Char('h') => state.previous_tab(),
        KeyCode::Down | KeyCode::Char('j') => {
            state.scroll = state.scroll.saturating_add(1).min(state.max_scroll.get());
        }
        KeyCode::Up | KeyCode::Char('k') => {
            state.scroll = state.scroll.saturating_sub(1);
        }
        KeyCode::PageDown => {
            state.scroll = state.scroll.saturating_add(8).min(state.max_scroll.get());
        }
        KeyCode::PageUp => {
            state.scroll = state.scroll.saturating_sub(8);
        }
        KeyCode::Char(digit @ '1'..='9') => {
            let index = (digit as usize).saturating_sub('1' as usize);
            if index < state.tab_count() {
                state.tab_index = index;
                state.scroll = 0;
            }
        }
        KeyCode::Char('r') => match load_report(&state.config) {
            Ok(report) if state.is_weekly() => {
                state.tab_index = report.providers.len().saturating_add(1);
                state.report = report;
                state.status.clear();
            }
            Ok(report) => {
                let selected = state.current_summary().provider;
                state.tab_index = report
                    .providers
                    .iter()
                    .position(|summary| summary.provider == selected)
                    .unwrap_or(report.providers.len());
                if selected != report.combined.provider && state.tab_index == report.providers.len()
                {
                    state.scroll = 0;
                }
                state.report = report;
                state.status = String::new();
            }
            Err(error) => {
                state.status = format!("reload failed: {error:#}");
            }
        },
        _ => {}
    }
    false
}

fn handle_share_key(state: &mut UiState, code: KeyCode) {
    let Some(modal) = state.share.as_mut() else {
        return;
    };
    #[expect(
        clippy::wildcard_enum_match_arm,
        reason = "Any other key does nothing; listing crossterm's other key codes would bury the bound ones"
    )]
    match code {
        KeyCode::Esc | KeyCode::Char('q' | 's') => {
            state.share = None;
        }
        KeyCode::Down | KeyCode::Char('j') => {
            modal.selected = modal
                .selected
                .saturating_add(1)
                .checked_rem(SHARE_ACTIONS.len())
                .unwrap_or(0);
        }
        KeyCode::Up | KeyCode::Char('k') => {
            modal.selected = modal
                .selected
                .checked_sub(1)
                .unwrap_or(SHARE_ACTIONS.len().saturating_sub(1));
        }
        KeyCode::Enter => {
            let status = execute_share(state);
            state.status = status;
            state.share = None;
        }
        _ => {}
    }
}

fn execute_share(state: &UiState) -> String {
    let Some(modal) = state.share.as_ref() else {
        return String::new();
    };
    // Share always exports the Total card, whichever tab is open — one
    // canonical card per person, same as the CLI `--share` path.
    let card = ShareCard::from_summary(&state.report.combined);
    let result = if modal.selected == 0 {
        share::copy_image(&card).map(|()| "card image copied to clipboard".to_owned())
    } else {
        let path = share::default_save_path();
        share::save(&card, &path).map(|()| format!("saved card to {}", path.display()))
    };
    result.unwrap_or_else(|error| format!("share failed: {error:#}"))
}
