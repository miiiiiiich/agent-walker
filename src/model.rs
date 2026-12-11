mod events;
mod summary;

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

pub(crate) use events::*;
pub(crate) use summary::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Provider {
    Combined,
    Claude,
    Codex,
    Agy,
    OpenCode,
    Copilot,
    Grok,
}

impl Provider {
    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::Combined => "Total",
            Self::Claude => "Claude",
            Self::Codex => "Codex",
            Self::Agy => "Agy",
            Self::OpenCode => "OpenCode",
            Self::Copilot => "Copilot",
            Self::Grok => "Grok",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub(crate) enum SourceKind {
    Main,
    Subagent,
    /// A harness's always-on helper (the claude-mem observer). Its calls are
    /// usage and cost, but not the person's activity: no sessions, active
    /// days, hourly profile or working time.
    Background,
}

/// Input excludes cache reads and writes. Reasoning is included in output;
/// ephemeral cache-write counters are subsets of total cache creation.
/// Do not add these subset counters again when calculating volume.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct TokenUsage {
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub reasoning_output_tokens: u64,
    pub cache_creation_input_tokens: u64,
    pub cache_read_input_tokens: u64,
    pub cache_creation_ephemeral_1h_input_tokens: u64,
    pub cache_creation_ephemeral_5m_input_tokens: u64,
    pub server_tool_use: BTreeMap<String, u64>,
}

impl TokenUsage {
    // All arithmetic saturates: token counts come from untrusted log files,
    // and a poisoned value must degrade to a pinned number, never wrap or
    // panic the whole dashboard.
    pub(crate) const fn token_volume(&self) -> u64 {
        self.input_tokens
            .saturating_add(self.output_tokens)
            .saturating_add(self.cache_creation_input_tokens)
            .saturating_add(self.cache_read_input_tokens)
    }

    pub(crate) fn add_assign(&mut self, other: &Self) {
        let add = |target: &mut u64, value: u64| *target = target.saturating_add(value);
        add(&mut self.input_tokens, other.input_tokens);
        add(&mut self.output_tokens, other.output_tokens);
        add(
            &mut self.reasoning_output_tokens,
            other.reasoning_output_tokens,
        );
        add(
            &mut self.cache_creation_input_tokens,
            other.cache_creation_input_tokens,
        );
        add(
            &mut self.cache_read_input_tokens,
            other.cache_read_input_tokens,
        );
        add(
            &mut self.cache_creation_ephemeral_1h_input_tokens,
            other.cache_creation_ephemeral_1h_input_tokens,
        );
        add(
            &mut self.cache_creation_ephemeral_5m_input_tokens,
            other.cache_creation_ephemeral_5m_input_tokens,
        );
        for (key, value) in &other.server_tool_use {
            let entry = self.server_tool_use.entry(key.clone()).or_default();
            *entry = entry.saturating_add(*value);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_arithmetic_saturates_instead_of_wrapping() {
        let poisoned = TokenUsage {
            input_tokens: u64::MAX,
            output_tokens: u64::MAX,
            ..TokenUsage::default()
        };
        assert_eq!(poisoned.token_volume(), u64::MAX);

        let mut total = TokenUsage {
            input_tokens: u64::MAX - 1,
            ..TokenUsage::default()
        };
        total.add_assign(&poisoned);
        assert_eq!(total.input_tokens, u64::MAX);
    }
}
