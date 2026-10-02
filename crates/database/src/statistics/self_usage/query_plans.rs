//! Exact query builders exposed only to isolated capacity acceptance.

use super::*;

fn literal(value: &str) -> String {
    format!("'{}'", value.replace('\'', "''"))
}

fn render(mut sql: String, parameters: &[String]) -> String {
    for (index, value) in parameters.iter().enumerate().rev() {
        sql = sql.replace(&format!("${}", index + 1), value);
    }
    sql
}

impl StatisticsRepository {
    pub fn self_usage_sql_for_test(
        query: &StatisticsSelfUsageQuery,
        currency: AccountCurrency,
    ) -> Result<Vec<(String, String)>, PersistenceError> {
        query.validate()?;
        let (physical, logical) = match query.filters.model {
            Some(SelfStatisticsModelFilter::Physical { id }) => (Some(id), None),
            Some(SelfStatisticsModelFilter::Logical { id }) => (None, Some(id)),
            None => (None, None),
        };
        let optional = |value: Option<i64>| value.map_or_else(|| "NULL".into(), |v| v.to_string());
        let parameters = vec![
            query.user_id.to_string(),
            query.from_ms.to_string(),
            query.to_ms.to_string(),
            optional(query.filters.api_key_id),
            optional(physical),
            optional(logical),
            query
                .filters
                .operation
                .map_or_else(|| "NULL".into(), |v| literal(v.as_str())),
            literal(currency.as_str()),
        ];
        let whole = relation(&[StatisticsBucketRange {
            start_ms: query.from_ms,
            end_ms: query.to_ms,
        }])?;
        let trend = relation(&query.buckets)?;
        let mut statements = vec![
            ("projection".into(), projection_sql()),
            (
                "summary".into(),
                format!("{whole} SELECT {} FROM data d", sum_select()),
            ),
            (
                "trend".into(),
                format!(
                    "{trend} SELECT d.bucket_index,{} FROM data d GROUP BY d.bucket_index ORDER BY d.bucket_index",
                    sum_select()
                ),
            ),
        ];
        for (logical, page, name) in [
            (false, query.physical_page, "physical"),
            (true, query.logical_page, "logical"),
        ] {
            let cte = group_cte(&whole, logical);
            statements.push((
                format!("{name}-count"),
                format!("{cte} SELECT CAST(COUNT(*) AS BIGINT) AS total FROM grouped"),
            ));
            let page_sql = format!(
                "{cte} SELECT g.*,n.group_name FROM grouped g LEFT JOIN names n ON n.group_kind=g.group_kind AND n.group_id=g.group_id AND n.label_order=1 ORDER BY {},g.group_kind,g.group_id LIMIT {} OFFSET {}",
                request_count_order("g"),
                page.limit,
                page.offset
            );
            statements.push((format!("{name}-page"), page_sql));
        }
        Ok(statements
            .into_iter()
            .map(|(name, sql)| (name, render(sql, &parameters)))
            .collect())
    }

    pub fn self_history_sql_for_test(
        query: &StatisticsSelfHistoryOptionsQuery,
    ) -> Result<Vec<(String, String)>, PersistenceError> {
        query.validate()?;
        let cte = history::options_cte(query.kind);
        let parameters = [
            query.user_id.to_string(),
            query.from_ms.to_string(),
            query.to_ms.to_string(),
            literal(&history::search_pattern(&query.search)),
        ];
        Ok(vec![
            (
                "history-count".into(),
                render(
                    format!("{cte} SELECT CAST(COUNT(*) AS BIGINT) AS total FROM named"),
                    &parameters,
                ),
            ),
            (
                "history-page".into(),
                render(
                    format!(
                        "{cte} SELECT id,name FROM named ORDER BY id,name LIMIT {} OFFSET {}",
                        query.page.limit, query.page.offset
                    ),
                    &parameters,
                ),
            ),
        ])
    }
}
