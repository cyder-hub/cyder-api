//! Exact personal rank over all selected owners, grouped by the calling model.
use super::{PersistenceError, ranking, scan::StatementPage, selection::SourceSelection};
use crate::statistics::StatisticsSelfModelsQuery;
use cyder_domain::statistics::{operations::*, self_statistics::SelfStatisticsModelOrder};
pub(super) fn query(
    query: &StatisticsSelfModelsQuery,
    selection: OperationsSelection,
) -> Result<StatementPage, PersistenceError> {
    let source = SourceSelection::new(selection)?;
    let range = query.scope.range;
    let selected = format!(
        "SELECT r.record_id,0 AS period FROM request_record r {} WHERE ({}) AND r.request_source='STANDARD' AND r.received_at>={} AND r.received_at<{}",
        super::selection::JOINS,
        source.scope.predicate,
        range.start_ms,
        range.end_ms
    );
    let from = format!(
        "FROM selected_requests s JOIN request_record r ON r.record_id=s.record_id {}",
        super::selection::JOINS
    );
    let owner = |primary| {
        let alias = if primary { "d" } else { "t" };
        let value = match query.order {
            SelfStatisticsModelOrder::Requests => "CAST(0 AS BIGINT)".to_owned(),
            SelfStatisticsModelOrder::TotalTokens => {
                format!("CASE WHEN ({alias}.usage_flags&4)<>0 THEN {alias}.token_lower_bound END")
            }
            SelfStatisticsModelOrder::WalletDebit => format!("{alias}.wallet_amount_picos"),
        };
        let value = if primary {
            value
                .replace("d.usage_flags", "d.primary_usage_flags")
                .replace("d.token_lower_bound", "d.primary_token_lower_bound")
                .replace("d.wallet_amount_picos", "d.primary_wallet_amount_picos")
        } else {
            value
        };
        ranking::membership(
            selection.grouping.into(),
            selection,
            &source,
            &from,
            primary,
            value,
        )
    };
    Ok(ranking::exact_page(
        vec![
            format!("selected_requests AS ({selected})"),
            format!("raw AS ({} UNION ALL {})", owner(true), owner(false)),
        ],
        source.scope,
        query.order == SelfStatisticsModelOrder::Requests,
        query.page.limit,
        query.page.offset,
    ))
}
