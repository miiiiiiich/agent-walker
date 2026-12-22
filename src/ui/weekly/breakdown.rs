use std::cmp::Reverse;
use std::collections::BTreeMap;

use ratatui::prelude::*;

use super::{Metric, TEXT, Week, change, chart, section_title};
use crate::format::{format_tokens, format_usd, short_model_name};
use crate::model::{CostTally, Summary};

type Ranking = BTreeMap<String, [u64; 2]>;

pub(super) struct Breakdown {
    costs: [CostTally; 2],
    models: Ranking,
    skills: Ranking,
}

impl Breakdown {
    pub(super) fn new(total: &Summary, last: &Week, previous: &Week) -> Self {
        let mut costs = [CostTally::default(); 2];
        let mut models = Ranking::new();
        let mut skills = Ranking::new();
        for (index, ((week, stats), cost)) in [last, previous]
            .into_iter()
            .zip(&total.weeks)
            .zip(&mut costs)
            .enumerate()
        {
            for day in total
                .model_daily
                .iter()
                .filter(|day| (week.start..=week.end).contains(&day.date))
            {
                cost.add(&day.estimated);
                if let Some(value) = models
                    .entry(model_label(&day.model))
                    .or_default()
                    .get_mut(index)
                {
                    *value = value.saturating_add(day.usage.token_volume());
                }
            }
            for (name, tokens) in &stats.skills {
                if let Some(value) = skills.entry(name.clone()).or_default().get_mut(index) {
                    *value = *tokens;
                }
            }
        }
        Self {
            costs,
            models,
            skills,
        }
    }

    pub(super) fn cost_metric(&self) -> Metric {
        let [left, right] = self.costs.map(|cost| match cost.usd() {
            Some(value) if cost.is_complete() && value > 0.0 && value < 0.01 => "<$0.01".into(),
            Some(value) if cost.is_complete() => format_usd(value),
            Some(value) => format!("{}+", format_usd(value)),
            None => "—".into(),
        });
        let delta = if left != right && self.costs.iter().all(CostTally::is_complete) {
            let [recent, earlier] = self.costs.map(|cost| cost.priced_usd);
            change(recent, earlier)
        } else {
            "—".into()
        };
        Metric {
            label: "Est. API cost",
            left,
            right,
            delta,
        }
    }

    pub(super) fn append_rankings(self, out: &mut Vec<Line<'static>>, width: u16) {
        ranking(out, width, "MODELS", "tokens", self.models);
        ranking(out, width, "SKILLS", "Claude · tokens", self.skills);
    }
}

pub(super) fn work_style(summary: &Summary, width: u16, tokens: [u64; 2]) -> Vec<Line<'static>> {
    let mut out = Vec::new();
    let [last, previous] = &summary.weeks;
    let sessions = [last.sessions, previous.sessions];
    let parallel = [last.parallel, previous.parallel];
    let subagents = [last.subagent_tokens, previous.subagent_tokens];
    let mut work = |label: &str, pair: [u64; 2], values| {
        if out.is_empty() {
            out.push(section_title("WORK STYLE", "scaled by row"));
        }
        out.push(chart(
            width,
            label,
            TEXT,
            pair,
            pair[0].max(pair[1]),
            values,
            10,
        ));
    };
    if parallel.iter().any(|n| *n > 0.0) {
        work(
            "Parallel",
            parallel.map(tenths),
            parallel.map(|n| {
                if n > 0.0 {
                    format!("{n:.1}x")
                } else {
                    "—".into()
                }
            }),
        );
    }
    if subagents != [0, 0] {
        let (recent, left) = share(subagents[0], tokens[0]);
        let (earlier, right) = share(subagents[1], tokens[1]);
        work("Subagents", [recent, earlier], [left, right]);
    }
    if sessions != [0, 0] {
        work("Sessions", sessions, sessions.map(|n| n.to_string()));
    }
    if !out.is_empty() {
        out.push(Line::default());
    }
    out
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "Chart units match displayed tenths."
)]
fn tenths(n: f64) -> u64 {
    (n * 10.0).round() as u64
}

#[expect(
    clippy::cast_precision_loss,
    reason = "Token shares are only used for display."
)]
fn share(value: u64, total: u64) -> (u64, String) {
    if total == 0 {
        return (0, "—".into());
    }
    let percent = value as f64 / total as f64 * 100.0;
    if value > 0 && percent < 0.1 {
        return (1, "<0.1%".into());
    }
    (tenths(percent), format!("{percent:.1}%"))
}

fn model_label(name: &str) -> String {
    if name.starts_with("claude-") {
        short_model_name(&name.replace('.', "-"))
    } else {
        short_model_name(name)
    }
}

fn ranking(
    out: &mut Vec<Line<'static>>,
    width: u16,
    title: &'static str,
    unit: &str,
    ranking: Ranking,
) {
    let mut rows: Vec<_> = ranking
        .into_iter()
        .filter(|(_, pair)| *pair != [0, 0])
        .collect();
    rows.sort_by_key(|(_, [recent, earlier])| Reverse(recent.saturating_add(*earlier)));
    rows.truncate(5);
    let Some(scale) = rows.iter().flat_map(|(_, pair)| pair).copied().max() else {
        return;
    };
    let center = usize::from(width).saturating_sub(26).clamp(10, 20);
    out.push(Line::default());
    out.push(section_title(title, unit));
    for (name, pair) in rows {
        out.push(chart(
            width,
            &name,
            TEXT,
            pair,
            scale,
            pair.map(format_tokens),
            center,
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn claude_versions_stay_distinct_across_spellings() {
        assert_eq!(
            model_label("claude-sonnet-4.6"),
            model_label("claude-sonnet-4-6")
        );
        assert_ne!(
            model_label("claude-sonnet-4.6"),
            model_label("claude-sonnet-4.5")
        );
    }

    #[test]
    fn cost_change_uses_unrounded_estimates() {
        let breakdown = Breakdown {
            costs: [0.012, 0.006].map(|priced_usd| CostTally {
                priced_usd,
                unpriced_volume: 0,
            }),
            models: Ranking::new(),
            skills: Ranking::new(),
        };
        let row = breakdown.cost_metric();
        assert_eq!(row.delta, "+100%");
        assert_eq!(row.right, "<$0.01");
    }

    #[test]
    fn incomplete_costs_are_not_presented_as_a_change() {
        let breakdown = Breakdown {
            costs: [
                CostTally {
                    priced_usd: 42.0,
                    unpriced_volume: 1,
                },
                CostTally {
                    priced_usd: 0.0,
                    unpriced_volume: 1,
                },
            ],
            models: Ranking::new(),
            skills: Ranking::new(),
        };
        let row = breakdown.cost_metric();
        assert_eq!(row.left, "$42.00+");
        assert_eq!(row.right, "—");
        assert!(!row.delta.contains('%'));
    }

    #[test]
    fn previous_only_skill_can_lead_the_joint_top_five() {
        let mut rows = Vec::new();
        let mut skills: Ranking = (1..=5).map(|i| (format!("sk:{i}"), [i, 0])).collect();
        skills.insert("previous".into(), [0, 10]);
        ranking(&mut rows, 76, "SKILLS", "tokens", skills);
        assert_eq!(rows.len(), 7);
        assert!(rows[2].to_string().contains("previous"));
        assert!(rows[2].to_string().trim().ends_with("10"));
        assert!(!rows.iter().any(|row| row.to_string().contains("sk:1")));
        assert_eq!(share(1, 4), (250, "25.0%".into()));
        assert_eq!(share(0, 0).1, "—");
    }
}
