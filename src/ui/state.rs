use std::cell::Cell;

use ratatui::prelude::Color;

use crate::app::Config;
use crate::model::{AppSummary, Provider, Summary};

use super::machines::Machines;
use super::theme;

pub(super) const SHARE_ACTIONS: [&str; 2] = ["Copy image", "Save image to Downloads"];

pub(super) struct UiState {
    pub(super) config: Config,
    pub(super) report: AppSummary,
    pub(super) tab_index: usize,
    pub(super) status: String,
    /// Scroll offset for the sections area (alt-screen TUIs have no terminal
    /// scrollback, so overflow must scroll in-app).
    pub(super) scroll: u16,
    pub(super) max_scroll: Cell<u16>,
    pub(super) share: Option<ShareModal>,
    pub(super) machines: Machines,
}

pub(super) struct ShareModal {
    pub(super) selected: usize,
}

impl ShareModal {
    pub(super) const fn new() -> Self {
        Self { selected: 0 }
    }
}

impl UiState {
    pub(super) const fn tab_count(&self) -> usize {
        self.report.providers.len().saturating_add(2)
    }

    pub(super) const fn is_weekly(&self) -> bool {
        self.tab_index > self.report.providers.len()
    }

    pub(super) fn tabs(&self) -> Vec<(&'static str, Color)> {
        let mut tabs = self
            .report
            .providers
            .iter()
            .map(|summary| {
                (
                    summary.provider.label(),
                    theme::provider_color(summary.provider),
                )
            })
            .collect::<Vec<_>>();
        tabs.push((
            Provider::Combined.label(),
            theme::provider_color(Provider::Combined),
        ));
        tabs.push(("Weekly", theme::TEAL));
        tabs
    }

    pub(super) fn current_summary(&self) -> &Summary {
        self.report
            .providers
            .get(self.tab_index)
            .unwrap_or(&self.report.combined)
    }

    /// Shows new numbers without moving the reader off the tab they are on.
    pub(super) fn show(&mut self, report: AppSummary) {
        if self.is_weekly() {
            self.tab_index = report.providers.len().saturating_add(1);
            self.report = report;
            return;
        }
        let selected = self.current_summary().provider;
        self.tab_index = report
            .providers
            .iter()
            .position(|summary| summary.provider == selected)
            .unwrap_or(report.providers.len());
        if selected != report.combined.provider && self.tab_index == report.providers.len() {
            self.scroll = 0;
        }
        self.report = report;
    }

    pub(super) const fn next_tab(&mut self) {
        self.tab_index = match self
            .tab_index
            .saturating_add(1)
            .checked_rem(self.tab_count())
        {
            Some(index) => index,
            None => 0,
        };
        self.scroll = 0;
    }

    pub(super) const fn previous_tab(&mut self) {
        self.tab_index = if self.tab_index == 0 {
            self.tab_count().saturating_sub(1)
        } else {
            self.tab_index.saturating_sub(1)
        };
        self.scroll = 0;
    }
}
