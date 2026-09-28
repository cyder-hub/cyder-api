//! Bounded selector options. Retained projection IDs keep deleted entities
//! selectable; live names take precedence over frozen execution labels.

use diesel::{
    QueryableByName,
    sql_types::{BigInt, Nullable, Text},
};
use serde::{Deserialize, Serialize};

use super::{
    DatabaseRuntime, DatabaseWorkload, PersistenceError, StatisticsRepository, async_db_execute,
};

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum StatisticsEntityKind {
    Provider,
    Model,
    ApiKey,
    User,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct StatisticsEntityOption {
    pub id: i64,
    pub name: String,
    pub deleted: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider_id: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct StatisticsOptionsPage {
    pub items: Vec<StatisticsEntityOption>,
    pub next_offset: Option<usize>,
}

#[derive(QueryableByName)]
struct OptionRow {
    #[diesel(sql_type = BigInt)]
    id: i64,
    #[diesel(sql_type = Text)]
    name: String,
    #[diesel(sql_type = BigInt)]
    deleted: i64,
    #[diesel(sql_type = Nullable<BigInt>)]
    provider_id: Option<i64>,
}

fn option_sql(kind: StatisticsEntityKind) -> &'static str {
    match kind {
        StatisticsEntityKind::Provider => {
            "WITH ids AS (SELECT id FROM provider UNION SELECT scope_id AS id FROM statistics_request_day WHERE scope_type='PROVIDER'), named AS (SELECT ids.id, COALESCE(p.current_name,(SELECT s.scope_label FROM statistics_request_day s WHERE s.scope_type='PROVIDER' AND s.scope_id=ids.id ORDER BY s.bucket_start_ms DESC,s.scope_label LIMIT 1)) AS name, CAST(CASE WHEN p.id IS NULL OR p.deleted_at IS NOT NULL THEN 1 ELSE 0 END AS BIGINT) AS deleted,CAST(NULL AS BIGINT) AS provider_id FROM ids LEFT JOIN provider p ON p.id=ids.id) SELECT id,name,deleted,provider_id FROM named WHERE name IS NOT NULL AND LOWER(name) LIKE $1 ESCAPE '!' ORDER BY LOWER(name),id LIMIT $2 OFFSET $3"
        }
        StatisticsEntityKind::Model => {
            "WITH ids AS (SELECT id FROM model UNION SELECT scope_id AS id FROM statistics_request_day WHERE scope_type='MODEL'), named AS (SELECT ids.id, COALESCE(m.current_public_name,(SELECT s.scope_label FROM statistics_request_day s WHERE s.scope_type='MODEL' AND s.scope_id=ids.id ORDER BY s.bucket_start_ms DESC,s.scope_label LIMIT 1)) AS name, CAST(CASE WHEN m.id IS NULL OR m.deleted_at IS NOT NULL OR p.deleted_at IS NOT NULL THEN 1 ELSE 0 END AS BIGINT) AS deleted,COALESCE(m.provider_id,(SELECT e.provider_id FROM request_execution_component e WHERE e.model_id=ids.id ORDER BY e.request_record_id DESC LIMIT 1)) AS provider_id FROM ids LEFT JOIN model m ON m.id=ids.id LEFT JOIN provider p ON p.id=m.provider_id) SELECT id,name,deleted,provider_id FROM named WHERE name IS NOT NULL AND LOWER(name) LIKE $1 ESCAPE '!' ORDER BY LOWER(name),id LIMIT $2 OFFSET $3"
        }
        StatisticsEntityKind::ApiKey => {
            "WITH ids AS (SELECT id FROM api_key UNION SELECT api_key_id AS id FROM statistics_request_day WHERE scope_type='GLOBAL'), named AS (SELECT ids.id, COALESCE(a.current_name,(SELECT v.name FROM request_record r JOIN api_key_version v ON v.id=r.api_key_version_id WHERE r.api_key_id=ids.id ORDER BY r.received_at DESC,r.record_id DESC LIMIT 1),'API KEY #' || CAST(ids.id AS TEXT)) AS name, CAST(CASE WHEN a.id IS NULL OR a.deleted_at IS NOT NULL THEN 1 ELSE 0 END AS BIGINT) AS deleted,CAST(NULL AS BIGINT) AS provider_id FROM ids LEFT JOIN api_key a ON a.id=ids.id) SELECT id,name,deleted,provider_id FROM named WHERE LOWER(name) LIKE $1 ESCAPE '!' ORDER BY LOWER(name),id LIMIT $2 OFFSET $3"
        }
        StatisticsEntityKind::User => {
            "SELECT id,nickname AS name,CAST(CASE WHEN is_enabled THEN 0 ELSE 1 END AS BIGINT) AS deleted,CAST(NULL AS BIGINT) AS provider_id FROM users WHERE LOWER(nickname) LIKE $1 ESCAPE '!' OR LOWER(username) LIKE $1 ESCAPE '!' ORDER BY LOWER(nickname),id LIMIT $2 OFFSET $3"
        }
    }
}

fn search_pattern(search: &str) -> String {
    let mut pattern = String::with_capacity(search.len() + 2);
    pattern.push('%');
    for character in search.to_lowercase().chars() {
        if matches!(character, '!' | '%' | '_') {
            pattern.push('!');
        }
        pattern.push(character);
    }
    pattern.push('%');
    pattern
}

impl StatisticsRepository {
    pub async fn entity_options(
        database: &DatabaseRuntime,
        kind: StatisticsEntityKind,
        search: String,
        offset: usize,
        limit: usize,
    ) -> Result<StatisticsOptionsPage, PersistenceError> {
        if search.chars().count() > 120
            || search.trim() != search
            || offset > 10_000
            || !(1..=100).contains(&limit)
        {
            return Err(PersistenceError::ParamInvalid(Some(
                "invalid statistics selector page".into(),
            )));
        }
        let pattern = search_pattern(&search);
        let offset = i64::try_from(offset).map_err(|_| {
            PersistenceError::ParamInvalid(Some("statistics selector offset overflow".into()))
        })?;
        let fetch = i64::try_from(limit + 1).map_err(|_| {
            PersistenceError::ParamInvalid(Some("statistics selector limit overflow".into()))
        })?;
        let sql = option_sql(kind);
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, no_models, {
                        let rows = diesel_async::RunQueryDsl::load::<OptionRow>(
                            diesel::sql_query(sql)
                                .bind::<Text, _>(pattern)
                                .bind::<BigInt, _>(fetch)
                                .bind::<BigInt, _>(offset),
                            &mut **conn,
                        )
                        .await
                        .map_err(PersistenceError::from)?;
                        let has_more = rows.len() > limit;
                        let items = rows
                            .into_iter()
                            .take(limit)
                            .map(|row| StatisticsEntityOption {
                                id: row.id,
                                name: row.name,
                                deleted: row.deleted != 0,
                                provider_id: row.provider_id,
                            })
                            .collect();
                        Ok(StatisticsOptionsPage {
                            items,
                            next_offset: has_more
                                .then_some(usize::try_from(offset).unwrap_or(0) + limit),
                        })
                    })
                })
            })
            .await
    }
}
