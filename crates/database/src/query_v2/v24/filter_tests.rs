use super::super::{filter::Bind, rows::COLUMNS as SUMMARY_COLUMNS};
use super::*;

#[tokio::test]
async fn sqlite_actual_side_filter_queries_use_status_indexes() {
    let db = crate::TestDatabase::new_sqlite_default("phase3-side-query-plans.sqlite").await;
    for (request, response) in [
        (Some("LOSSY"), None),
        (None, Some("CONVERTED")),
        (Some("LOSSY"), Some("CONVERTED")),
    ] {
        let filters = RequestFiltersV24 {
            request_transform_status: request.map(str::to_owned),
            response_transform_status: response.map(str::to_owned),
            ..Default::default()
        };
        let predicate = filters.predicate(1000).unwrap();
        let mut sql = format!(
            "SELECT {SUMMARY_COLUMNS} {JOINS} WHERE {} {ORDER} LIMIT 2",
            predicate.sql()
        );
        for (index, value) in predicate.values.iter().enumerate().rev() {
            let literal = match value {
                Bind::Number(value) => value.to_string(),
                Bind::Text(value) => format!("'{}'", value.replace('\'', "''")),
                Bind::OptionalNumber(_) => panic!("side filters have no optional number binds"),
            };
            sql = sql.replace(&format!("${}", index + 1), &literal);
        }
        let plan = db.sqlite_query_plan(&sql);
        assert!(
            plan.iter().any(
                |line| line.contains("request_record_data_request_transform")
                    || line.contains("request_record_data_response_transform")
            ),
            "{plan:?}"
        );
    }
    db.runtime().close_and_drain().await;
}
