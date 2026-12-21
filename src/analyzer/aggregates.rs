use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use time::{Date, UtcOffset};

use crate::cost;
use crate::model::{
    AgentStat, CostTally, ModelStat, ProjectStat, SessionTouch, SourceKind, TokenUsage, ToolEvent,
    UsageEvent, UsageGranularity, WeekStats,
};
use crate::timestamp::{local_date, to_local};

#[derive(Default)]
pub(super) struct Aggregates {
    pub(super) total_usage: TokenUsage,
    pub(super) daily_usage: BTreeMap<Date, TokenUsage>,
    pub(super) model_daily_usage: BTreeMap<(Date, String), TokenUsage>,
    pub(super) model_daily_estimated: BTreeMap<(Date, String), CostTally>,
    pub(super) model_map: HashMap<String, ModelAccumulator>,
    pub(super) agent_map: HashMap<String, AgentAccumulator>,
    pub(super) tool_map: HashMap<String, usize>,
    pub(super) project_map: HashMap<String, ProjectAccumulator>,
    pub(super) period_sessions: HashMap<String, [bool; 2]>,
    pub(super) weeks: [WeekStats; 2],
    pub(super) weekly: bool,
    pub(super) daily_session_ids: BTreeMap<Date, HashSet<String>>,
    pub(super) active_dates: BTreeSet<Date>,
    pub(super) hourly_usage: [u64; 24],
    pub(super) previous_total_volume: u64,
}

impl Aggregates {
    fn record_session(&mut self, id: &str, date: Date, end: Date) {
        let seen = self.period_sessions.entry(id.to_owned()).or_default();
        if self.weekly
            && let Some(index) = week_index(date, end)
            && let Some(flag) = seen.get_mut(index)
        {
            *flag = true;
        }
    }

    pub(super) fn add_usage_event(
        &mut self,
        event: &UsageEvent,
        period_start: Date,
        period_end: Date,
        previous_start: Date,
        local_offset: UtcOffset,
    ) {
        let Some(timestamp) = event
            .timestamp
            .and_then(|timestamp| to_local(timestamp, local_offset))
        else {
            return;
        };
        let date = timestamp.date();
        if date >= previous_start && date < period_start {
            self.previous_total_volume = self
                .previous_total_volume
                .saturating_add(event.usage.token_volume());
            return;
        }
        if date < period_start || date > period_end {
            return;
        }

        self.total_usage.add_assign(&event.usage);
        if let Some(daily) = self.daily_usage.get_mut(&date) {
            daily.add_assign(&event.usage);
        }
        if event.source_kind != SourceKind::Background {
            if event.usage.token_volume() > 0 {
                self.active_dates.insert(date);
            }
            if let Some(hourly) = self.hourly_usage.get_mut(usize::from(timestamp.hour())) {
                *hourly = hourly.saturating_add(event.usage.token_volume());
            }
            if let Some(session_id) = &event.session_id {
                self.record_session(session_id, date, period_end);
            }
        }

        let model_name = event.model.clone().unwrap_or_else(|| "unknown".to_owned());
        let estimated = cost::estimate(&model_name, &event.usage, event.granularity, event.billing);
        self.model_map.entry(model_name.clone()).or_default().add(
            &event.usage,
            &estimated,
            event.granularity != UsageGranularity::Remainder,
        );
        self.model_daily_usage
            .entry((date, model_name.clone()))
            .or_default()
            .add_assign(&event.usage);
        self.model_daily_estimated
            .entry((date, model_name))
            .or_default()
            .add(&estimated);

        if let Some(project) = &event.project {
            self.project_map
                .entry(project.clone())
                .or_default()
                .add(&event.usage);
        }

        let subagent =
            event.source_kind == SourceKind::Subagent || event.attribution_agent.is_some();
        if self.weekly
            && let Some(index) = week_index(date, period_end)
            && let Some(week) = self.weeks.get_mut(index)
        {
            let volume = event.usage.token_volume();
            if subagent {
                week.subagent_tokens = week.subagent_tokens.saturating_add(volume);
            }
            if let Some(name) = &event.attribution_skill
                && volume > 0
            {
                let tokens = week.skills.entry(name.clone()).or_default();
                *tokens = tokens.saturating_add(volume);
            }
        }
        if subagent {
            let agent_name = event
                .attribution_agent
                .clone()
                .unwrap_or_else(|| "subagent".to_owned());
            self.agent_map
                .entry(agent_name)
                .or_default()
                .add_usage(&event.usage);
        }
    }

    pub(super) fn add_tool_event(
        &mut self,
        event: &ToolEvent,
        period_start: Date,
        period_end: Date,
        local_offset: UtcOffset,
    ) {
        let Some(date) = event
            .timestamp
            .and_then(|timestamp| local_date(timestamp, local_offset))
        else {
            return;
        };
        if date < period_start || date > period_end {
            return;
        }
        let count = self.tool_map.entry(event.tool_name.clone()).or_default();
        *count = count.saturating_add(1);
        if let Some(session_id) = &event.session_id {
            self.record_session(session_id, date, period_end);
        }
        if event.tool_name == "Agent"
            && let Some(subagent_type) = &event.subagent_type
        {
            self.agent_map
                .entry(subagent_type.clone())
                .or_default()
                .add_call();
        }
    }

    pub(super) fn add_session_touch(
        &mut self,
        touch: &SessionTouch,
        period_start: Date,
        period_end: Date,
        previous_start: Date,
        local_offset: UtcOffset,
    ) {
        let Some(date) = local_date(touch.timestamp, local_offset) else {
            return;
        };
        if date >= previous_start && date < period_start {
            return;
        }
        if date < period_start || date > period_end {
            return;
        }
        self.active_dates.insert(date);
        self.record_session(&touch.session_id, date, period_end);
        self.daily_session_ids
            .entry(date)
            .or_default()
            .insert(touch.session_id.clone());
    }
}

#[derive(Default)]
pub(super) struct ProjectAccumulator {
    usage: TokenUsage,
}

impl ProjectAccumulator {
    fn add(&mut self, usage: &TokenUsage) {
        self.usage.add_assign(usage);
    }

    pub(super) fn into_stat(self, name: String) -> ProjectStat {
        ProjectStat {
            path: name.clone(),
            name,
            usage: self.usage,
        }
    }
}

#[derive(Default)]
pub(super) struct ModelAccumulator {
    usage: TokenUsage,
    estimated: CostTally,
    events: usize,
}

impl ModelAccumulator {
    fn add(&mut self, usage: &TokenUsage, estimated: &CostTally, is_call: bool) {
        self.usage.add_assign(usage);
        self.events = self.events.saturating_add(usize::from(is_call));
        self.estimated.add(estimated);
    }

    pub(super) fn into_stat(self, name: String) -> ModelStat {
        ModelStat {
            name,
            usage: self.usage,
            estimated: self.estimated,
            events: self.events,
        }
    }
}

#[derive(Default)]
pub(super) struct AgentAccumulator {
    usage: TokenUsage,
    calls: usize,
}

impl AgentAccumulator {
    fn add_usage(&mut self, usage: &TokenUsage) {
        self.usage.add_assign(usage);
    }

    const fn add_call(&mut self) {
        self.calls = self.calls.saturating_add(1);
    }

    pub(super) fn into_stat(self, name: String) -> AgentStat {
        AgentStat {
            name,
            usage: self.usage,
            calls: self.calls,
        }
    }
}

pub(super) const fn week_index(date: Date, today: Date) -> Option<usize> {
    match today.to_julian_day().saturating_sub(date.to_julian_day()) {
        1..=7 => Some(0),
        8..=14 => Some(1),
        _ => None,
    }
}
