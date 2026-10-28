//! Personal ranks use the saved whole-request total and original wallet debit.
//! Neither output-only tokens nor operator USD shares enter these values.
use super::{PersistenceError, ranking, scan::StatementPage, selection::SourceSelection};
use crate::statistics::StatisticsSelfModelsQuery;
use cyder_domain::statistics::{operations::*, self_statistics::SelfStatisticsModelOrder};

pub(super) fn query(
    query: &StatisticsSelfModelsQuery,
    selection: OperationsSelection,
) -> Result<StatementPage, PersistenceError> {
    let source = SourceSelection::new(selection)?;
    let (kind, id) = match selection.grouping {
        OperationsGrouping::Physical => (
            "CASE WHEN r.model_id IS NULL THEN 'UNKNOWN' ELSE 'PHYSICAL' END",
            "COALESCE(r.model_id,0)",
        ),
        OperationsGrouping::Logical => (
            "CASE WHEN r.logical_model_id IS NOT NULL THEN 'LOGICAL' WHEN r.model_id IS NOT NULL THEN 'PHYSICAL_DIRECT' ELSE 'UNKNOWN' END",
            "COALESCE(r.logical_model_id,0)",
        ),
    };
    let value = match query.order {
        SelfStatisticsModelOrder::Requests => "CAST(0 AS BIGINT)",
        SelfStatisticsModelOrder::TotalTokens => {
            "CASE WHEN d.usage_status IS NOT NULL THEN d.known_token_lower_bound END"
        }
        SelfStatisticsModelOrder::WalletDebit => "d.wallet_amount_picos",
    };
    let range = query.scope.range;
    let raw = format!(
        "raw AS (SELECT r.record_id,0 AS period,{kind} AS kind,{id} AS id,1 AS is_primary,{value} AS value FROM request_record r {} WHERE ({}) AND r.received_at>={} AND r.received_at<{})",
        super::selection::JOINS,
        source.scope.predicate,
        range.start_ms,
        range.end_ms,
    );
    Ok(ranking::exact_page(
        vec![raw],
        source.scope,
        query.order == SelfStatisticsModelOrder::Requests,
        query.page.limit,
        query.page.offset,
    ))
}
