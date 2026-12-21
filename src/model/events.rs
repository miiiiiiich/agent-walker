use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use time::OffsetDateTime;

use super::{Provider, SourceKind, TokenUsage};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct UsageEvent {
    pub timestamp: Option<OffsetDateTime>,
    pub session_id: Option<String>,
    pub model: Option<String>,
    pub source_kind: SourceKind,
    pub attribution_agent: Option<String>,
    pub attribution_skill: Option<String>,
    pub project: Option<String>,
    pub usage: TokenUsage,
    pub granularity: UsageGranularity,
    #[serde(default)]
    pub billing: Billing,
}

/// The options a call was billed with that change its rates. A log that
/// records none leaves the standard ones.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Billing {
    pub tier: ServiceTier,
    /// Claude's `inference_geo: "us"`.
    pub us_only: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum ServiceTier {
    #[default]
    Standard,
    /// Claude's fast mode, `speed: "fast"`.
    Fast,
    /// Codex's Fast, `service_tier: "priority"`.
    Priority,
    /// Codex's `service_tier: "ultrafast"`.
    Ultrafast,
}

/// Whether a usage row is one model request or a sum of several. Rules that
/// hold per request (long-context pricing, CONTEXT call rows) apply only to
/// `Call`: a sum's size says nothing about any one request in it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum UsageGranularity {
    Call,
    Aggregate,
    /// The part of a running total over the calls the log has rows for
    /// (Claude Code's cost-state). Priced like an aggregate, but it is not a
    /// call: how many calls made it up is not recorded.
    Remainder,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct ToolEvent {
    pub timestamp: Option<OffsetDateTime>,
    pub session_id: Option<String>,
    pub tool_name: String,
    pub subagent_type: Option<String>,
    pub source_kind: SourceKind,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct SessionTouch {
    pub timestamp: OffsetDateTime,
    pub session_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct DurationEvent {
    pub timestamp: Option<OffsetDateTime>,
    pub session_id: Option<String>,
    pub duration_ms: u64,
    pub human_wait_ms: u64,
    pub model_ms: Option<u64>,
    pub status: Option<String>,
}

impl DurationEvent {
    pub(crate) const fn active_ms(&self) -> u64 {
        self.duration_ms.saturating_sub(self.human_wait_ms)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct RateLimitSample {
    pub timestamp: OffsetDateTime,
    pub used_percent: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct CreditSample {
    pub timestamp: OffsetDateTime,
    pub nano_aiu: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct EffortEvent {
    pub timestamp: Option<OffsetDateTime>,
    pub effort: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct PermissionEvent {
    pub timestamp: Option<OffsetDateTime>,
    pub mode: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct InterruptEvent {
    pub timestamp: Option<OffsetDateTime>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct PaceEvent {
    pub timestamp: Option<OffsetDateTime>,
    pub gap_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct ModeEvent {
    pub timestamp: Option<OffsetDateTime>,
    pub has_thinking: bool,
    pub fast: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub(crate) struct ScanStats {
    pub files_seen: usize,
    pub lines_seen: usize,
    pub usage_events: usize,
    pub tool_events: usize,
    pub duration_events: usize,
    pub parse_errors: usize,
    pub unreadable_files: usize,
    pub unreadable_dirs: usize,
}

impl ScanStats {
    pub(crate) const fn add_assign(&mut self, other: &Self) {
        self.files_seen = self.files_seen.saturating_add(other.files_seen);
        self.lines_seen = self.lines_seen.saturating_add(other.lines_seen);
        self.usage_events = self.usage_events.saturating_add(other.usage_events);
        self.tool_events = self.tool_events.saturating_add(other.tool_events);
        self.duration_events = self.duration_events.saturating_add(other.duration_events);
        self.parse_errors = self.parse_errors.saturating_add(other.parse_errors);
        self.unreadable_files = self.unreadable_files.saturating_add(other.unreadable_files);
        self.unreadable_dirs = self.unreadable_dirs.saturating_add(other.unreadable_dirs);
    }
}

#[derive(Debug, Clone)]
pub(crate) struct Collection {
    pub provider: Provider,
    pub root: PathBuf,
    pub usage_events: Vec<UsageEvent>,
    /// Event index and alternate model ID, consumed after the pricing refresh.
    pub model_fallbacks: Vec<(usize, String)>,
    pub tool_events: Vec<ToolEvent>,
    pub session_touches: Vec<SessionTouch>,
    pub duration_events: Vec<DurationEvent>,
    pub rate_limit_samples: Vec<RateLimitSample>,
    pub credit_samples: Vec<CreditSample>,
    pub effort_events: Vec<EffortEvent>,
    pub mode_events: Vec<ModeEvent>,
    pub permission_events: Vec<PermissionEvent>,
    pub interrupt_events: Vec<InterruptEvent>,
    pub pace_events: Vec<PaceEvent>,
    pub stats: ScanStats,
}

impl Collection {
    pub(crate) fn new(provider: Provider, root: PathBuf) -> Self {
        Self {
            provider,
            root,
            usage_events: Vec::new(),
            model_fallbacks: Vec::new(),
            tool_events: Vec::new(),
            session_touches: Vec::new(),
            duration_events: Vec::new(),
            rate_limit_samples: Vec::new(),
            credit_samples: Vec::new(),
            effort_events: Vec::new(),
            mode_events: Vec::new(),
            permission_events: Vec::new(),
            interrupt_events: Vec::new(),
            pace_events: Vec::new(),
            stats: ScanStats::default(),
        }
    }

    pub(crate) fn combined(root: PathBuf, collections: &[Self]) -> Self {
        let mut combined = Self::new(Provider::Combined, root);
        for collection in collections {
            combined
                .usage_events
                .extend(collection.usage_events.iter().cloned());
            combined
                .tool_events
                .extend(collection.tool_events.iter().cloned());
            combined
                .session_touches
                .extend(collection.session_touches.iter().cloned());
            combined
                .duration_events
                .extend(collection.duration_events.iter().cloned());
            combined
                .rate_limit_samples
                .extend(collection.rate_limit_samples.iter().cloned());
            combined
                .credit_samples
                .extend(collection.credit_samples.iter().cloned());
            combined
                .effort_events
                .extend(collection.effort_events.iter().cloned());
            combined
                .mode_events
                .extend(collection.mode_events.iter().cloned());
            combined
                .permission_events
                .extend(collection.permission_events.iter().cloned());
            combined
                .interrupt_events
                .extend(collection.interrupt_events.iter().cloned());
            combined
                .pace_events
                .extend(collection.pace_events.iter().cloned());
            combined.stats.add_assign(&collection.stats);
        }
        combined.stats.usage_events = combined.usage_events.len();
        combined.stats.tool_events = combined.tool_events.len();
        combined.stats.duration_events = combined.duration_events.len();
        combined
    }
}
