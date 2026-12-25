use serde::Serialize;

use crate::codename::for_summary;
use crate::model::AppSummary;

use super::panels::{TurnStats, cached_share};
use super::summary::{CodenameDto, CostDto as ExportCost};
use super::{SCHEMA_VERSION, WindowDto};

/// Only what the summary shows, under the same names as in the full export. A
/// caller drawing a codename and some numbers has no use for the project paths
/// and tool names the export also carries, and should not have to hold them.
#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
pub(in crate::format::json) struct BriefDto<'svg> {
    schema_version: u32,
    window: WindowDto,
    total: TotalDto,
    card_svg: &'svg str,
}

#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
struct TotalDto {
    codename: CodenameDto,
    tokens: TokensDto,
    cost: CostDto,
    sessions: usize,
    active_days: usize,
    working_time: Option<WorkingTimeDto>,
    context: Option<ContextDto>,
    parallel: ParallelDto,
    turn_length: TurnStats,
}

#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) struct TokensDto {
    pub(super) total: u64,
}

#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
struct CostDto {
    estimated_usd: Option<f64>,
}

#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
struct WorkingTimeDto {
    active_ms: u64,
    tokens_per_minute: Option<u64>,
}

#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
struct ContextDto {
    cached_share: f64,
}

#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
struct ParallelDto {
    avg_concurrency: f64,
    peak_concurrency: usize,
    four_plus_share: Option<f64>,
}

impl<'svg> BriefDto<'svg> {
    pub(in crate::format::json) fn new(report: &AppSummary, card_svg: &'svg str) -> Self {
        let total = &report.combined;
        Self {
            schema_version: SCHEMA_VERSION,
            window: WindowDto::new(report),
            total: TotalDto {
                codename: CodenameDto::new(&for_summary(total)),
                tokens: TokensDto {
                    total: total.total_usage.token_volume(),
                },
                cost: CostDto {
                    estimated_usd: ExportCost::new(total).estimated_usd,
                },
                sessions: total.sessions,
                active_days: total.active_days,
                working_time: total.active_time.as_ref().map(|working| WorkingTimeDto {
                    active_ms: working.active_ms,
                    tokens_per_minute: working.tokens_per_minute(),
                }),
                context: total.context.as_ref().map(|context| ContextDto {
                    cached_share: cached_share(context),
                }),
                parallel: ParallelDto {
                    avg_concurrency: total.orchestration.avg_concurrency,
                    peak_concurrency: total.orchestration.peak_concurrency,
                    four_plus_share: total.orchestration.four_plus_share(),
                },
                turn_length: TurnStats::new(total.completion_duration.as_ref()),
            },
            card_svg,
        }
    }
}
