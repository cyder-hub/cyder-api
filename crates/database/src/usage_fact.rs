use std::collections::BTreeMap;

use diesel::prelude::*;

use super::{
    DbResult,
    runtime::{DatabaseRuntime, DatabaseWorkload, db_execute as async_db_execute},
};
use {
    crate::db_object_no_default,
    crate::error::PersistenceError,
    crate::schema::db_enum::{DbNullableUpstreamProtocol, DbRequestOperation},
    cyder_domain::enums::{RequestOperation, UpstreamProtocol},
    cyder_domain::usage::{
        UsageBillability, UsageCompleteness, UsageDetail, UsageEvidenceSource, UsageFact,
        UsageFinality, UsageMeter, UsageProducerProfile, UsageValue,
    },
};

db_object_no_default! {
    #[derive(Queryable, Selectable, Insertable, Identifiable, Debug, Clone)]
    #[diesel(table_name = usage_fact)]
    #[diesel(primary_key(request_record_id))]
    pub struct UsageFactRow {
        pub(crate) request_record_id: i64,
        pub(crate) schema_version: i16,
        pub(crate) billability: i16,
        pub(crate) completeness: i16,
        pub(crate) finality: i16,
        pub(crate) token_uncached_input_quantity: Option<i64>,
        pub(crate) token_uncached_input_source: Option<i16>,
        pub(crate) token_cache_write_quantity: Option<i64>,
        pub(crate) token_cache_write_source: Option<i16>,
        pub(crate) token_cache_read_quantity: Option<i64>,
        pub(crate) token_cache_read_source: Option<i16>,
        pub(crate) token_output_quantity: Option<i64>,
        pub(crate) token_output_source: Option<i16>,
        pub(crate) request_count_quantity: i64,
        pub(crate) request_count_source: i16,
        pub(crate) image_input_count_quantity: Option<i64>,
        pub(crate) image_input_count_source: Option<i16>,
        pub(crate) image_output_count_quantity: Option<i64>,
        pub(crate) image_output_count_source: Option<i16>,
        pub(crate) reasoning_output_tokens_quantity: Option<i64>,
        pub(crate) reasoning_output_tokens_source: Option<i16>,
        pub(crate) image_input_tokens_quantity: Option<i64>,
        pub(crate) image_input_tokens_source: Option<i16>,
        pub(crate) image_output_tokens_quantity: Option<i64>,
        pub(crate) image_output_tokens_source: Option<i16>,
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg(any(test, feature = "test-support"))]
pub struct PersistedUsageFact {
    pub request_record_id: i64,
    pub fact: UsageFact,
}

pub struct UsageFactRepository;

impl UsageFactRepository {
    pub async fn load_for_request_record(
        database: &DatabaseRuntime,
        request_record_id: i64,
    ) -> DbResult<Option<UsageFact>> {
        Ok(
            Self::load_for_request_records(database, &[request_record_id])
                .await?
                .remove(&request_record_id),
        )
    }

    /// Eager-loads all requested facts with their immutable RequestRecord
    /// protocol/operation context in one query.
    pub async fn load_for_request_records(
        database: &DatabaseRuntime,
        request_record_ids: &[i64],
    ) -> DbResult<BTreeMap<i64, UsageFact>> {
        if request_record_ids.is_empty() {
            return Ok(BTreeMap::new());
        }
        let request_record_ids = request_record_ids.to_vec();
        let rows = database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        let query = usage_fact::table
                            .inner_join(request_record::table)
                            .filter(usage_fact::dsl::request_record_id.eq_any(&request_record_ids))
                            .select((
                                UsageFactRowDb::as_select(),
                                request_record::dsl::operation,
                                request_record::dsl::upstream_protocol,
                            ));
                        diesel_async::RunQueryDsl::load::<(
                            UsageFactRowDb,
                            DbRequestOperation,
                            DbNullableUpstreamProtocol,
                        )>(query, &mut **conn)
                        .await
                        .map(|rows| {
                            rows.into_iter()
                                .map(|(row, operation, protocol)| {
                                    (row.from_db(), operation.into(), protocol.into())
                                })
                                .collect::<Vec<_>>()
                        })
                        .map_err(|error| {
                            PersistenceError::DatabaseFatal(Some(format!(
                                "Failed to eager-load UsageFacts: {error}"
                            )))
                        })
                    })
                })
            })
            .await?;

        rows.into_iter()
            .map(|(row, operation, protocol)| {
                let request_record_id = row.request_record_id;
                decode_fact(row, operation, protocol)
                    .map(|fact| (request_record_id, fact))
                    .map_err(|message| PersistenceError::DatabaseFatal(Some(message)))
            })
            .collect()
    }

    #[cfg(any(test, feature = "test-support"))]
    pub async fn insert(
        database: &DatabaseRuntime,
        request_record_id: i64,
        fact: &UsageFact,
    ) -> DbResult<PersistedUsageFact> {
        let row = encode_row(request_record_id, fact)?;
        database
            .run_db(DatabaseWorkload::Background, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        let query = diesel::insert_into(usage_fact::table)
                            .values(UsageFactRowDb::to_db(&row))
                            .returning(UsageFactRowDb::as_returning());
                        diesel_async::RunQueryDsl::get_result::<UsageFactRowDb>(query, &mut **conn)
                            .await
                            .map(|row| row.from_db())
                            .map_err(|error| {
                                PersistenceError::DatabaseFatal(Some(format!(
                                    "Failed to insert UsageFact for RequestRecord {}: {error}",
                                    row.request_record_id
                                )))
                            })
                    })
                })
            })
            .await
            .map(|row| PersistedUsageFact {
                request_record_id: row.request_record_id,
                fact: fact.clone(),
            })
    }
}

pub(crate) fn encode_row(request_record_id: i64, fact: &UsageFact) -> DbResult<UsageFactRow> {
    let pair = |value| encode_value(value);
    let (token_uncached_input_quantity, token_uncached_input_source) =
        pair(fact.meters().get(UsageMeter::TokenUncachedInput));
    let (token_cache_write_quantity, token_cache_write_source) =
        pair(fact.meters().get(UsageMeter::TokenCacheWrite));
    let (token_cache_read_quantity, token_cache_read_source) =
        pair(fact.meters().get(UsageMeter::TokenCacheRead));
    let (token_output_quantity, token_output_source) =
        pair(fact.meters().get(UsageMeter::TokenOutput));
    let (request_count_quantity, request_count_source) =
        required_pair(fact.meters().get(UsageMeter::RequestCount))?;
    let (image_input_count_quantity, image_input_count_source) =
        pair(fact.meters().get(UsageMeter::ImageInputCount));
    let (image_output_count_quantity, image_output_count_source) =
        pair(fact.meters().get(UsageMeter::ImageOutputCount));
    let (reasoning_output_tokens_quantity, reasoning_output_tokens_source) =
        pair(fact.details().get(UsageDetail::ReasoningOutputTokens));
    let (image_input_tokens_quantity, image_input_tokens_source) =
        pair(fact.details().get(UsageDetail::ImageInputTokens));
    let (image_output_tokens_quantity, image_output_tokens_source) =
        pair(fact.details().get(UsageDetail::ImageOutputTokens));

    Ok(UsageFactRow {
        request_record_id,
        schema_version: i16::try_from(fact.schema_version()).map_err(|_| {
            PersistenceError::InternalServerError(Some(
                "UsageFact schema version exceeds i16".into(),
            ))
        })?,
        billability: match fact.billability() {
            UsageBillability::NotBillable => 0,
            UsageBillability::Billable => 1,
        },
        completeness: match fact.completeness() {
            UsageCompleteness::Partial => 0,
            UsageCompleteness::Complete => 1,
        },
        finality: match fact.finality() {
            UsageFinality::NonFinal => 0,
            UsageFinality::Final => 1,
        },
        token_uncached_input_quantity,
        token_uncached_input_source,
        token_cache_write_quantity,
        token_cache_write_source,
        token_cache_read_quantity,
        token_cache_read_source,
        token_output_quantity,
        token_output_source,
        request_count_quantity,
        request_count_source,
        image_input_count_quantity,
        image_input_count_source,
        image_output_count_quantity,
        image_output_count_source,
        reasoning_output_tokens_quantity,
        reasoning_output_tokens_source,
        image_input_tokens_quantity,
        image_input_tokens_source,
        image_output_tokens_quantity,
        image_output_tokens_source,
    })
}

pub(crate) fn decode_fact(
    row: UsageFactRow,
    operation: RequestOperation,
    protocol: Option<UpstreamProtocol>,
) -> Result<UsageFact, String> {
    let protocol = protocol.ok_or_else(|| {
        format!(
            "UsageFact {} has no upstream protocol context",
            row.request_record_id
        )
    })?;
    let profile = UsageProducerProfile::for_request(protocol, operation)
        .map_err(|error| format!("UsageFact {}: {error}", row.request_record_id))?;
    let schema_version = u16::try_from(row.schema_version).map_err(|_| {
        format!(
            "UsageFact {} has a negative schema version",
            row.request_record_id
        )
    })?;
    let billability = decode_flag(
        row.billability,
        UsageBillability::NotBillable,
        UsageBillability::Billable,
        "billability",
    )?;
    let completeness = decode_flag(
        row.completeness,
        UsageCompleteness::Partial,
        UsageCompleteness::Complete,
        "completeness",
    )?;
    let finality = decode_flag(
        row.finality,
        UsageFinality::NonFinal,
        UsageFinality::Final,
        "finality",
    )?;
    let request_count = decode_value(
        Some(row.request_count_quantity),
        Some(row.request_count_source),
    )?;

    UsageFact::restore(
        schema_version,
        profile,
        billability,
        completeness,
        finality,
        [
            (
                UsageMeter::TokenUncachedInput,
                decode_value(
                    row.token_uncached_input_quantity,
                    row.token_uncached_input_source,
                )?,
            ),
            (
                UsageMeter::TokenCacheWrite,
                decode_value(row.token_cache_write_quantity, row.token_cache_write_source)?,
            ),
            (
                UsageMeter::TokenCacheRead,
                decode_value(row.token_cache_read_quantity, row.token_cache_read_source)?,
            ),
            (
                UsageMeter::TokenOutput,
                decode_value(row.token_output_quantity, row.token_output_source)?,
            ),
            (UsageMeter::RequestCount, request_count),
            (
                UsageMeter::ImageInputCount,
                decode_value(row.image_input_count_quantity, row.image_input_count_source)?,
            ),
            (
                UsageMeter::ImageOutputCount,
                decode_value(
                    row.image_output_count_quantity,
                    row.image_output_count_source,
                )?,
            ),
        ],
        [
            (
                UsageDetail::ReasoningOutputTokens,
                decode_value(
                    row.reasoning_output_tokens_quantity,
                    row.reasoning_output_tokens_source,
                )?,
            ),
            (
                UsageDetail::ImageInputTokens,
                decode_value(
                    row.image_input_tokens_quantity,
                    row.image_input_tokens_source,
                )?,
            ),
            (
                UsageDetail::ImageOutputTokens,
                decode_value(
                    row.image_output_tokens_quantity,
                    row.image_output_tokens_source,
                )?,
            ),
        ],
    )
    .map_err(|error| {
        format!(
            "UsageFact {} failed validation: {error}",
            row.request_record_id
        )
    })
}

fn encode_value(value: UsageValue) -> (Option<i64>, Option<i16>) {
    match value {
        UsageValue::NotApplicable => (None, None),
        UsageValue::Unavailable => (None, Some(0)),
        UsageValue::Known { quantity, source } => (
            Some(quantity.get()),
            Some(match source {
                UsageEvidenceSource::Unavailable => unreachable!("known UsageValue source"),
                UsageEvidenceSource::ProviderReported => 1,
                UsageEvidenceSource::DerivedExact => 2,
            }),
        ),
    }
}

fn required_pair(value: UsageValue) -> DbResult<(i64, i16)> {
    let (quantity, source) = encode_value(value);
    match (quantity, source) {
        (Some(quantity), Some(source)) => Ok((quantity, source)),
        _ => Err(PersistenceError::InternalServerError(Some(
            "request.count must be a known UsageFact value".into(),
        ))),
    }
}

fn decode_value(quantity: Option<i64>, source: Option<i16>) -> Result<UsageValue, String> {
    match (quantity, source) {
        (None, None) => Ok(UsageValue::NotApplicable),
        (None, Some(0)) => Ok(UsageValue::Unavailable),
        (Some(quantity), Some(1)) => {
            UsageValue::known(quantity, UsageEvidenceSource::ProviderReported)
                .map_err(|error| error.to_string())
        }
        (Some(quantity), Some(2)) => UsageValue::known(quantity, UsageEvidenceSource::DerivedExact)
            .map_err(|error| error.to_string()),
        _ => Err("invalid UsageFact quantity/source encoding".into()),
    }
}

fn decode_flag<T: Copy>(value: i16, zero: T, one: T, name: &str) -> Result<T, String> {
    match value {
        0 => Ok(zero),
        1 => Ok(one),
        _ => Err(format!("invalid UsageFact {name} encoding {value}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use {
        crate::TestDatabase,
        cyder_domain::usage::{UsageObservation, UsageQuantity},
    };

    async fn insert_parent(database: &TestDatabase, record_id: i64, request_id: &str) {
        database
            .execute_sqlite_batch(format!(
                "INSERT INTO request_record (
                    record_id, request_id,
                    api_key_id, api_key_name, api_key_prefix, api_key_last4,
                    operation, downstream_protocol, stream_mode, downstream_method,
                    provider_id, provider_key, provider_name,
                    model_id, model_name, real_model_name, model_kind,
                    source_id, source_profile_type, upstream_protocol,
                    source_selection_reason, upstream_method, upstream_http_status,
                    upstream_outcome, actual_response_mode, downstream_http_status,
                    status, terminal_stage, visibility,
                    received_at, completed_at, total_duration_ms,
                    upstream_request_sent_after_ms,
                    upstream_response_headers_after_ms, first_response_body_after_ms
                ) VALUES (
                    {record_id}, '{request_id}',
                    1, 'usage key', 'cyde', 'last',
                    'GENERATION', 'OPENAI', 'NON_STREAMING', 'POST',
                    1, 'provider', 'Provider',
                    1, 'model', 'real-model', 'CHAT',
                    1, 'OPENAI', 'OPENAI',
                    'protocol_match', 'POST', 200,
                    'SUCCEEDED', 'NON_STREAMING', 200,
                    'SUCCESS', 'downstream_send', 'headers_committed',
                    1000, 1001, 1,
                    0, 0, 1
                );"
            ))
            .await
            .expect("UsageFact parent RequestRecord should insert");
    }

    fn complete_openai_fact() -> UsageFact {
        let mut observation = UsageObservation::dispatched(UsageProducerProfile::OpenAiGeneration);
        for (meter, quantity, source) in [
            (
                UsageMeter::TokenUncachedInput,
                7,
                UsageEvidenceSource::DerivedExact,
            ),
            (
                UsageMeter::TokenCacheRead,
                3,
                UsageEvidenceSource::ProviderReported,
            ),
            (
                UsageMeter::TokenOutput,
                5,
                UsageEvidenceSource::ProviderReported,
            ),
            (
                UsageMeter::ImageInputCount,
                0,
                UsageEvidenceSource::DerivedExact,
            ),
            (
                UsageMeter::ImageOutputCount,
                0,
                UsageEvidenceSource::DerivedExact,
            ),
        ] {
            observation.observe_meter(meter, quantity, source).unwrap();
        }
        observation
            .observe_detail(
                UsageDetail::ReasoningOutputTokens,
                2,
                UsageEvidenceSource::ProviderReported,
            )
            .unwrap();
        UsageFact::freeze(observation, UsageFinality::Final)
            .unwrap()
            .fact
    }

    #[tokio::test]
    async fn repository_round_trips_and_eager_loads_without_synthetic_identity() {
        let context = TestDatabase::new_sqlite_default("usage-fact-repository.sqlite").await;
        let runtime = context.runtime();
        insert_parent(&context, 41, "00000000-0000-4000-8000-000000000041").await;
        insert_parent(&context, 42, "00000000-0000-4000-8000-000000000042").await;
        let fact = complete_openai_fact();

        let persisted = UsageFactRepository::insert(&runtime, 41, &fact)
            .await
            .unwrap();
        assert_eq!(persisted.request_record_id, 41);
        assert_eq!(persisted.fact, fact);
        assert_eq!(
            UsageFactRepository::load_for_request_record(&runtime, 41)
                .await
                .unwrap(),
            Some(fact.clone())
        );

        let loaded = UsageFactRepository::load_for_request_records(&runtime, &[41, 42])
            .await
            .unwrap();
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded.get(&41), Some(&fact));
        assert!(!loaded.contains_key(&42));

        let totals = fact.derived_totals().unwrap();
        assert_eq!(totals.total_input_tokens, Some(10));
        assert_eq!(totals.total_tokens, Some(15));
        assert_eq!(totals.known_token_lower_bound, 15);
        assert_eq!(
            UsageQuantity::new(totals.known_token_lower_bound)
                .unwrap()
                .get(),
            15
        );
    }

    #[tokio::test]
    async fn database_rejects_duplicate_shared_primary_key() {
        let context = TestDatabase::new_sqlite_default("usage-fact-duplicate.sqlite").await;
        let runtime = context.runtime();
        insert_parent(&context, 51, "00000000-0000-4000-8000-000000000051").await;
        let fact = complete_openai_fact();
        UsageFactRepository::insert(&runtime, 51, &fact)
            .await
            .unwrap();
        assert!(
            UsageFactRepository::insert(&runtime, 51, &fact)
                .await
                .is_err()
        );
    }

    #[tokio::test]
    async fn known_token_lower_bound_expression_index_is_used_by_the_filter_plan() {
        let context = TestDatabase::new_sqlite_default("usage-fact-filter-plan.sqlite").await;
        insert_parent(&context, 61, "00000000-0000-4000-8000-000000000061").await;
        UsageFactRepository::insert(&context.runtime(), 61, &complete_openai_fact())
            .await
            .unwrap();

        let plan = context.sqlite_query_plan(
            "SELECT request_record_id FROM usage_fact
             WHERE COALESCE(token_uncached_input_quantity, 0)
                 + COALESCE(token_cache_write_quantity, 0)
                 + COALESCE(token_cache_read_quantity, 0)
                 + COALESCE(token_output_quantity, 0) >= 10",
        );
        assert!(
            plan.iter()
                .any(|step| step.contains("idx_usage_fact_known_token_lower_bound")),
            "known lower-bound filter did not use its expression index: {plan:?}"
        );
    }
}
