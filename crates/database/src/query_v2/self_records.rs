//! Narrow, User-owned retained request reads. The User predicate is mandatory
//! in every list, count, option and detail query; mutable Key/Catalog ACLs are
//! not part of historical visibility.

use super::*;
#[path = "self_records/quantities.rs"]
mod quantities;

#[derive(Clone, Debug, Default)]
pub struct UserRequestFiltersV1 {
    pub api_key_id: Option<i64>,
    pub request_id: Option<String>,
    pub model_id: Option<i64>,
    pub logical_model_id: Option<i64>,
    pub status: Option<String>,
    pub request_source: Option<String>,
    pub operation: Option<String>,
    pub downstream_protocol: Option<String>,
    pub received_at_from: Option<i64>,
    pub received_at_to: Option<i64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UserRequestReadCursorV1 {
    pub received_at: i64,
    pub record_id: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UserRequestRawV1 {
    pub record_id: i64,
    pub request_id: String,
    pub received_at: i64,
    pub api_key_name: String,
    pub api_key_mask: String,
    pub requested_model_name: String,
    pub physical_model_name: Option<String>,
    pub logical_model_name: Option<String>,
    pub logical_model_id: Option<i64>,
    pub model_id: Option<i64>,
    pub operation: String,
    pub downstream_protocol: String,
    pub request_source: String,
    pub status: String,
    pub error_code: Option<String>,
    pub total_duration_ms: i64,
    pub first_token_after_ms: Option<i64>,
    pub usage_completeness: Option<String>,
    pub known_input_tokens: Option<String>,
    pub known_cache_read_input_tokens: Option<String>,
    pub known_output_tokens: Option<String>,
    pub known_input_images: Option<String>,
    pub known_output_images: Option<String>,
    pub unknown_usage_count: Option<i64>,
    pub settlement_status: Option<String>,
    pub settled_amount_picos: Option<i64>,
    pub settlement_currency: Option<String>,
    pub wallet_debit_delta_picos: Option<i64>,
    pub wallet_debit_currency: Option<String>,
    pub wallet_required: Option<bool>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UserRequestPageV1 {
    pub items: Vec<UserRequestRawV1>,
    pub total: i64,
    pub next: Option<UserRequestReadCursorV1>,
    pub snapshot_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UserRequestFilterOptionV1 {
    pub kind: String,
    pub id: i64,
    pub name: String,
    pub provider_name: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UserRequestFilterOptionsV1 {
    pub items: Vec<UserRequestFilterOptionV1>,
    pub total: i64,
    pub limit: i64,
    pub offset: i64,
}

#[derive(QueryableByName)]
struct CountRow {
    #[diesel(sql_type = BigInt)]
    total: i64,
}

#[derive(QueryableByName)]
struct OwnedRecordRow {
    #[diesel(sql_type = BigInt)]
    record_id: i64,
}

#[derive(QueryableByName)]
struct OptionRow {
    #[diesel(sql_type = Text)]
    kind: String,
    #[diesel(sql_type = BigInt)]
    id: i64,
    #[diesel(sql_type = Text)]
    name: String,
    #[diesel(sql_type = Nullable<Text>)]
    provider_name: Option<String>,
}

#[derive(QueryableByName)]
struct UserRequestRow {
    #[diesel(sql_type = BigInt)]
    record_id: i64,
    #[diesel(sql_type = Text)]
    request_id: String,
    #[diesel(sql_type = BigInt)]
    received_at: i64,
    #[diesel(sql_type = Text)]
    api_key_name: String,
    #[diesel(sql_type = Text)]
    api_key_mask: String,
    #[diesel(sql_type = Text)]
    requested_model_name: String,
    #[diesel(sql_type = Nullable<Text>)]
    physical_model_name: Option<String>,
    #[diesel(sql_type = Nullable<Text>)]
    logical_model_name: Option<String>,
    #[diesel(sql_type = Nullable<BigInt>)]
    logical_model_id: Option<i64>,
    #[diesel(sql_type = Nullable<BigInt>)]
    model_id: Option<i64>,
    #[diesel(sql_type = Text)]
    operation: String,
    #[diesel(sql_type = Text)]
    downstream_protocol: String,
    #[diesel(sql_type = Text)]
    request_source: String,
    #[diesel(sql_type = Text)]
    status: String,
    #[diesel(sql_type = Nullable<Text>)]
    error_code: Option<String>,
    #[diesel(sql_type = BigInt)]
    total_duration_ms: i64,
    #[diesel(sql_type = Nullable<BigInt>)]
    first_token_after_ms: Option<i64>,
    #[diesel(sql_type = Nullable<Text>)]
    usage_completeness: Option<String>,
    #[diesel(sql_type = Nullable<Text>)]
    known_input_tokens: Option<String>,
    #[diesel(sql_type = Nullable<Text>)]
    known_cache_read_input_tokens: Option<String>,
    #[diesel(sql_type = Nullable<Text>)]
    known_output_tokens: Option<String>,
    #[diesel(sql_type = Nullable<Text>)]
    known_input_images: Option<String>,
    #[diesel(sql_type = Nullable<Text>)]
    known_output_images: Option<String>,
    #[diesel(sql_type = Nullable<BigInt>)]
    unknown_usage_count: Option<i64>,
    #[diesel(sql_type = Nullable<Text>)]
    settlement_status: Option<String>,
    #[diesel(sql_type = Nullable<BigInt>)]
    settled_amount_picos: Option<i64>,
    #[diesel(sql_type = Nullable<Text>)]
    settlement_currency: Option<String>,
    #[diesel(sql_type = Nullable<BigInt>)]
    wallet_debit_delta_picos: Option<i64>,
    #[diesel(sql_type = Nullable<Text>)]
    wallet_debit_currency: Option<String>,
    #[diesel(sql_type = Nullable<BigInt>)]
    wallet_required: Option<i64>,
}

impl From<UserRequestRow> for UserRequestRawV1 {
    fn from(row: UserRequestRow) -> Self {
        Self {
            record_id: row.record_id,
            request_id: row.request_id,
            received_at: row.received_at,
            api_key_name: row.api_key_name,
            api_key_mask: row.api_key_mask,
            requested_model_name: row.requested_model_name,
            physical_model_name: row.physical_model_name,
            logical_model_name: row.logical_model_name,
            logical_model_id: row.logical_model_id,
            model_id: row.model_id,
            operation: row.operation,
            downstream_protocol: row.downstream_protocol,
            request_source: row.request_source,
            status: row.status,
            error_code: row.error_code,
            total_duration_ms: row.total_duration_ms,
            first_token_after_ms: row.first_token_after_ms,
            usage_completeness: row.usage_completeness,
            known_input_tokens: row.known_input_tokens,
            known_cache_read_input_tokens: row.known_cache_read_input_tokens,
            known_output_tokens: row.known_output_tokens,
            known_input_images: row.known_input_images,
            known_output_images: row.known_output_images,
            unknown_usage_count: row.unknown_usage_count,
            settlement_status: row.settlement_status,
            settled_amount_picos: row.settled_amount_picos,
            settlement_currency: row.settlement_currency,
            wallet_debit_delta_picos: row.wallet_debit_delta_picos,
            wallet_debit_currency: row.wallet_debit_currency,
            wallet_required: row.wallet_required.map(|value| value != 0),
        }
    }
}

const FILTER: &str = r#"
    r.user_id=$1 AND r.received_at<=$2 AND r.persisted_at<=$2
    AND ($3 IS NULL OR r.request_id=$3)
    AND ($4 IS NULL OR EXISTS (
        SELECT 1 FROM request_execution_component x
        WHERE x.request_record_id=r.record_id AND x.component_role='PRIMARY' AND x.model_id=$4))
    AND ($5 IS NULL OR r.logical_model_id=$5)
    AND ($6 IS NULL OR r.status=$6)
    AND ($7 IS NULL OR COALESCE(dc.source,'STANDARD')=$7)
    AND ($8 IS NULL OR r.operation=$8)
    AND ($9 IS NULL OR r.downstream_protocol=$9)
    AND ($10 IS NULL OR r.received_at>=$10)
    AND ($11 IS NULL OR r.received_at<$11)
    AND ($12 IS NULL OR r.api_key_id=$12)
"#;

macro_rules! bind_user_filters {
    ($query:expr, $user_id:expr, $snapshot_at:expr, $filters:expr) => {{
        $query
            .bind::<BigInt, _>($user_id)
            .bind::<BigInt, _>($snapshot_at)
            .bind::<Nullable<Text>, _>($filters.request_id)
            .bind::<Nullable<BigInt>, _>($filters.model_id)
            .bind::<Nullable<BigInt>, _>($filters.logical_model_id)
            .bind::<Nullable<Text>, _>($filters.status)
            .bind::<Nullable<Text>, _>($filters.request_source)
            .bind::<Nullable<Text>, _>($filters.operation)
            .bind::<Nullable<Text>, _>($filters.downstream_protocol)
            .bind::<Nullable<BigInt>, _>($filters.received_at_from)
            .bind::<Nullable<BigInt>, _>($filters.received_at_to)
            .bind::<Nullable<BigInt>, _>($filters.api_key_id)
    }};
}

impl QueryV2Repository {
    pub async fn user_request_filter_options(
        database: &DatabaseRuntime,
        user_id: i64,
        search: String,
        limit: i64,
        offset: i64,
    ) -> Result<UserRequestFilterOptionsV1, PersistenceError> {
        if user_id <= 0 || !(1..=MAX_PAGE_SIZE).contains(&limit) || offset < 0 || search.len() > 100
        {
            return Err(PersistenceError::ParamInvalid(Some(
                "invalid User record option query".into(),
            )));
        }
        let budget = database.clone();
        database.run_db(DatabaseWorkload::Foreground, move |connection| Box::pin(async move {
            let postgres=matches!(&*connection,crate::runtime::RuntimeConnection::Postgres(_));
            async_db_execute!(connection as conn, no_models, {
                use diesel_async::AsyncConnection;
                conn.transaction::<_,PersistenceError,_>(async move|conn| {
                    if postgres {diesel_async::RunQueryDsl::execute(diesel::sql_query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY"),&mut *conn).await.map_err(PersistenceError::from)?;}
                const OPTIONS: &str = r#"
                    WITH options AS (
                        SELECT 'PHYSICAL' AS kind,e.model_id AS id,e.public_name AS name,pv.name AS provider_name
                          FROM request_record r
                          JOIN request_execution_component e ON e.request_record_id=r.record_id AND e.component_role='PRIMARY'
                          JOIN provider pv ON pv.id=e.provider_id
                         WHERE r.user_id=$1 AND LOWER(e.public_name) LIKE '%' || LOWER($2) || '%'
                         GROUP BY e.model_id,e.public_name,pv.name
                        UNION ALL
                        SELECT 'LOGICAL' AS kind,r.logical_model_id AS id,lv.public_name AS name,NULL AS provider_name
                          FROM request_record r
                          JOIN logical_model_version lv ON lv.id=r.logical_model_version_id AND lv.logical_model_id=r.logical_model_id
                         WHERE r.user_id=$1 AND r.logical_model_id IS NOT NULL
                           AND LOWER(lv.public_name) LIKE '%' || LOWER($2) || '%'
                         GROUP BY r.logical_model_id,lv.public_name
                    )
                "#;
                let count_query = format!("{OPTIONS} SELECT CAST(COUNT(*) AS BIGINT) AS total FROM options");
                let total = diesel_async::RunQueryDsl::get_result::<CountRow>(
                    diesel::sql_query(count_query).bind::<BigInt,_>(user_id).bind::<Text,_>(&search),
                    &mut *conn,
                ).await.map_err(PersistenceError::from)?.total;
                crate::runtime::query_read::QueryReadScope::check_current(&budget)?;
                crate::runtime::query_read::before_statement(conn).await?;
                let page_query = format!("{OPTIONS} SELECT kind,id,name,provider_name FROM options ORDER BY LOWER(name),kind,id LIMIT $3 OFFSET $4");
                let items = diesel_async::RunQueryDsl::load::<OptionRow>(
                    diesel::sql_query(page_query).bind::<BigInt,_>(user_id).bind::<Text,_>(search)
                        .bind::<BigInt,_>(limit).bind::<BigInt,_>(offset),
                    &mut *conn,
                ).await.map_err(PersistenceError::from)?.into_iter().map(|row| UserRequestFilterOptionV1 {
                    kind: row.kind, id: row.id, name: row.name,
                    provider_name: row.provider_name,
                }).collect();
                Ok(UserRequestFilterOptionsV1 { items, total, limit, offset })
                }).await
            })
        })).await
    }

    pub async fn list_user_requests(
        database: &DatabaseRuntime,
        user_id: i64,
        filters: UserRequestFiltersV1,
        snapshot_at: i64,
        after: Option<UserRequestReadCursorV1>,
        limit: i64,
    ) -> Result<UserRequestPageV1, PersistenceError> {
        if user_id <= 0
            || snapshot_at < 0
            || !(1..=MAX_PAGE_SIZE).contains(&limit)
            || filters.api_key_id.is_some_and(|value| value <= 0)
            || filters.model_id.is_some_and(|value| value <= 0)
            || filters.logical_model_id.is_some_and(|value| value <= 0)
            || filters.received_at_from.is_some_and(|value| value < 0)
            || filters.received_at_to.is_some_and(|value| value < 0)
            || filters
                .received_at_from
                .zip(filters.received_at_to)
                .is_some_and(|(from, to)| from >= to)
            || after.is_some_and(|value| {
                value.record_id <= 0 || value.received_at < 0 || value.received_at > snapshot_at
            })
            || filters
                .status
                .as_deref()
                .is_some_and(|value| !matches!(value, "SUCCESS" | "ERROR" | "CANCELLED"))
            || filters
                .request_source
                .as_deref()
                .is_some_and(|value| !matches!(value, "STANDARD" | "ADMIN_DIAGNOSTIC"))
        {
            return Err(PersistenceError::ParamInvalid(Some(
                "invalid User request filter".into(),
            )));
        }
        let budget = database.clone();
        database.run_db(DatabaseWorkload::Foreground, move |connection| Box::pin(async move {
            let postgres=matches!(&*connection,crate::runtime::RuntimeConnection::Postgres(_));
            async_db_execute!(connection as conn, no_models, {
                use diesel_async::AsyncConnection;
                conn.transaction::<_,PersistenceError,_>(async move|conn| {
                    if postgres {diesel_async::RunQueryDsl::execute(diesel::sql_query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY"),&mut *conn).await.map_err(PersistenceError::from)?;}
                let count_query = format!("SELECT CAST(COUNT(*) AS BIGINT) AS total FROM request_record r LEFT JOIN request_diagnostic_context dc ON dc.request_record_id=r.record_id WHERE {FILTER}");
                let total = diesel_async::RunQueryDsl::get_result::<CountRow>(
                    bind_user_filters!(diesel::sql_query(count_query), user_id, snapshot_at, filters.clone()),
                    &mut *conn,
                ).await.map_err(PersistenceError::from)?.total;
                let query = format!(r#"
                    WITH page AS (
                        SELECT r.record_id FROM request_record r
                        LEFT JOIN request_diagnostic_context dc ON dc.request_record_id=r.record_id
                        WHERE {FILTER}
                          AND ($13 IS NULL OR r.received_at<$13 OR (r.received_at=$13 AND r.record_id<$14))
                        ORDER BY r.received_at DESC,r.record_id DESC LIMIT $15
                    ), usage AS (
                        SELECT q.request_record_id,COUNT(CASE WHEN q.availability='UNKNOWN' THEN 1 END) AS unknown_usage_count
                        FROM request_usage_quantity q JOIN page p ON p.record_id=q.request_record_id GROUP BY q.request_record_id
                    ), wallet AS (
                        SELECT t.request_record_id,t.amount_picos,a.currency_code
                        FROM credit_transaction t JOIN page p ON p.record_id=t.request_record_id
                        JOIN credit_account a ON a.id=t.credit_account_id WHERE t.kind='COST_DEBIT'
                    ), cost AS (
                        SELECT c.request_record_id,
                               CAST(MAX(CASE WHEN c.billing_mode IN ('METERED','WALLET_ONLY','WALLET_AND_COST') THEN 1 ELSE 0 END) AS BIGINT) AS wallet_required
                        FROM cost_component c JOIN page p ON p.record_id=c.request_record_id GROUP BY c.request_record_id
                    )
                    SELECT r.record_id,r.request_id,r.received_at,kv.name AS api_key_name,kc.key_mask AS api_key_mask,
                           r.requested_model_name,e.public_name AS physical_model_name,lv.public_name AS logical_model_name,
                           r.logical_model_id,e.model_id,r.operation,r.downstream_protocol,
                           COALESCE(dc.source,'STANDARD') AS request_source,r.status,r.error_code,
                           r.total_duration_ms,r.first_token_after_ms,u.completeness AS usage_completeness,
                           CAST(NULL AS TEXT) AS known_input_tokens,CAST(NULL AS TEXT) AS known_cache_read_input_tokens,CAST(NULL AS TEXT) AS known_output_tokens,
                           CAST(NULL AS TEXT) AS known_input_images,CAST(NULL AS TEXT) AS known_output_images,
                           CASE WHEN u.request_record_id IS NULL THEN NULL ELSE COALESCE(us.unknown_usage_count,0) END AS unknown_usage_count,
                           s.status AS settlement_status,s.converted_amount_picos AS settled_amount_picos,
                           s.account_currency_code AS settlement_currency,
                           w.amount_picos AS wallet_debit_delta_picos,w.currency_code AS wallet_debit_currency,
                           c.wallet_required
                    FROM page p JOIN request_record r ON r.record_id=p.record_id
                    JOIN api_key kv ON kv.id=r.api_key_id
                    JOIN api_key_credential kc ON kc.id=r.api_key_credential_id AND kc.api_key_id=r.api_key_id
                    LEFT JOIN logical_model_version lv ON lv.id=r.logical_model_version_id AND lv.logical_model_id=r.logical_model_id
                    LEFT JOIN request_execution_component e ON e.request_record_id=r.record_id AND e.component_role='PRIMARY'
                    LEFT JOIN request_diagnostic_context dc ON dc.request_record_id=r.record_id
                    LEFT JOIN request_usage_fact u ON u.request_record_id=r.record_id
                    LEFT JOIN usage us ON us.request_record_id=r.record_id
                    LEFT JOIN credit_settlement s ON s.request_record_id=r.record_id
                    LEFT JOIN wallet w ON w.request_record_id=r.record_id
                    LEFT JOIN cost c ON c.request_record_id=r.record_id
                    ORDER BY r.received_at DESC,r.record_id DESC
                "#);
                crate::runtime::query_read::before_statement(conn).await?;
                let mut rows = diesel_async::RunQueryDsl::load::<UserRequestRow>(
                    bind_user_filters!(diesel::sql_query(query), user_id, snapshot_at, filters)
                        .bind::<Nullable<BigInt>, _>(after.map(|value| value.received_at))
                        .bind::<Nullable<BigInt>, _>(after.map(|value| value.record_id))
                        .bind::<BigInt, _>(limit + 1),
                    &mut *conn,
                ).await.map_err(PersistenceError::from)?;
                quantities::fill(conn,&budget,user_id,&mut rows).await?;
                let mut items = rows.into_iter().map(UserRequestRawV1::from).collect::<Vec<_>>();
                let has_next = items.len() > limit as usize;
                items.truncate(limit as usize);
                let next = has_next.then(|| items.last()).flatten().map(|item| UserRequestReadCursorV1 {
                    received_at: item.received_at, record_id: item.record_id,
                });
                Ok(UserRequestPageV1 { items, total, next, snapshot_at })
                }).await
            })
        })).await
    }

    pub async fn get_user_request(
        database: &DatabaseRuntime,
        user_id: i64,
        request_id: String,
    ) -> Result<Option<UserRequestRawV1>, PersistenceError> {
        if user_id <= 0 {
            return Err(PersistenceError::ParamInvalid(Some(
                "invalid User owner".into(),
            )));
        }
        let owned = database.run_db(DatabaseWorkload::Foreground, {
            let request_id = request_id.clone();
            move |connection| Box::pin(async move {
                async_db_execute!(connection as conn, no_models, {
                    diesel_async::RunQueryDsl::get_result::<OwnedRecordRow>(
                        diesel::sql_query("SELECT record_id FROM request_record WHERE user_id=$1 AND request_id=$2")
                            .bind::<BigInt,_>(user_id).bind::<Text,_>(request_id),
                        &mut **conn,
                    ).await.optional().map_err(PersistenceError::from)
                })
            })
        }).await?;
        let Some(owned) = owned else { return Ok(None) };
        let page = Self::list_user_requests(
            database,
            user_id,
            UserRequestFiltersV1 {
                request_id: Some(request_id),
                ..Default::default()
            },
            i64::MAX,
            None,
            1,
        )
        .await?;
        Ok(page
            .items
            .into_iter()
            .find(|item| item.record_id == owned.record_id))
    }
}
