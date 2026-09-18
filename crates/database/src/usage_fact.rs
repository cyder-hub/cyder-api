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
        pub(crate) known_token_lower_bound: i64,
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
    /// channel/API rules and protocol/operation context in one query.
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
                            .left_join(
                                request_channel_api_snapshot::table.on(
                                    request_channel_api_snapshot::dsl::request_record_id
                                        .nullable()
                                        .eq(request_record::dsl::channel_snapshot_record_id),
                                ),
                            )
                            .filter(usage_fact::dsl::request_record_id.eq_any(&request_record_ids))
                            .select((
                                UsageFactRowDb::as_select(),
                                request_record::dsl::operation,
                                request_record::dsl::upstream_protocol,
                                request_channel_api_snapshot::dsl::channel_type.nullable(),
                                request_channel_api_snapshot::dsl::api_id.nullable(),
                                request_channel_api_snapshot::dsl::rules_version.nullable(),
                            ));
                        diesel_async::RunQueryDsl::load::<(
                            UsageFactRowDb,
                            DbRequestOperation,
                            DbNullableUpstreamProtocol,
                            Option<String>,
                            Option<String>,
                            Option<i32>,
                        )>(query, &mut **conn)
                        .await
                        .map(|rows| {
                            rows.into_iter()
                                .map(|(row, operation, protocol, channel, api, rules)| {
                                    let operation: RequestOperation = operation.into();
                                    let protocol: Option<UpstreamProtocol> = protocol.into();
                                    (row.from_db(), operation, protocol, channel, api, rules)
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
            .map(|(row, operation, protocol, channel, api, rules)| {
                let request_record_id = row.request_record_id;
                let profile = profile_for_snapshot(
                    operation,
                    protocol,
                    channel.as_deref(),
                    api.as_deref(),
                    rules,
                )
                .map_err(|message| PersistenceError::DatabaseFatal(Some(message)))?;
                decode_fact_for_profile(row, profile)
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
    required_request_count(fact.meters().get(UsageMeter::RequestCount))?;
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
    let known_token_lower_bound = fact
        .derived_totals()
        .map_err(|error| {
            PersistenceError::InternalServerError(Some(format!(
                "UsageFact totals cannot be derived: {error}"
            )))
        })?
        .known_token_lower_bound;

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
        known_token_lower_bound,
    })
}

#[cfg(test)]
pub(crate) fn decode_fact(
    row: UsageFactRow,
    operation: RequestOperation,
    protocol: Option<UpstreamProtocol>,
) -> Result<UsageFact, String> {
    decode_fact_for_profile(row, legacy_profile(operation, protocol)?)
}

fn legacy_profile(
    operation: RequestOperation,
    protocol: Option<UpstreamProtocol>,
) -> Result<UsageProducerProfile, String> {
    let protocol =
        protocol.ok_or_else(|| "UsageFact has no upstream protocol context".to_string())?;
    UsageProducerProfile::for_request(protocol, operation).map_err(|error| error.to_string())
}

pub(crate) fn profile_for_snapshot(
    operation: RequestOperation,
    protocol: Option<UpstreamProtocol>,
    channel: Option<&str>,
    api: Option<&str>,
    rules: Option<i32>,
) -> Result<UsageProducerProfile, String> {
    let (channel, api) = channel
        .zip(api)
        .ok_or_else(|| "UsageFact requires its immutable channel/API snapshot".to_string())?;
    let identity = cyder_domain::channel::ChannelApiIdentity {
        channel_type: serde_json::from_value(serde_json::Value::String(channel.into()))
            .map_err(|_| "invalid frozen UsageFact channel".to_string())?,
        api_id: serde_json::from_value(serde_json::Value::String(api.into()))
            .map_err(|_| "invalid frozen UsageFact API".to_string())?,
    };
    let rules = rules
        .and_then(|value| u32::try_from(value).ok())
        .ok_or_else(|| "UsageFact requires supported immutable channel rules".to_string())?;
    let frozen_api = cyder_domain::channel::channel_rules_definition(
        identity.channel_type,
        cyder_domain::channel::ChannelRulesVersion(rules),
    )
    .and_then(|definition| definition.api(identity.api_id))
    .map_err(|error| error.to_string())?;
    if frozen_api.request_contract.operation() != operation
        || Some(frozen_api.request_contract.wire_protocol()) != protocol
    {
        return Err("UsageFact snapshot disagrees with immutable operation/protocol".into());
    }
    match rules {
        1 => legacy_profile(operation, protocol),
        2 => UsageProducerProfile::for_channel_api(&identity).map_err(|error| error.to_string()),
        _ => Err("UsageFact requires supported immutable channel rules".into()),
    }
}

pub(crate) fn decode_fact_for_profile(
    row: UsageFactRow,
    profile: UsageProducerProfile,
) -> Result<UsageFact, String> {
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
    let fact = UsageFact::restore(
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
            (
                UsageMeter::RequestCount,
                UsageValue::known(1, UsageEvidenceSource::DerivedExact)
                    .expect("one request is a valid exact Usage value"),
            ),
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
    })?;
    let derived_lower_bound = fact
        .derived_totals()
        .map_err(|error| format!("UsageFact {} totals: {error}", row.request_record_id))?
        .known_token_lower_bound;
    if row.known_token_lower_bound != derived_lower_bound {
        return Err(format!(
            "UsageFact {} known token lower bound mismatch",
            row.request_record_id
        ));
    }
    Ok(fact)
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

fn required_request_count(value: UsageValue) -> DbResult<()> {
    match value {
        UsageValue::Known {
            quantity,
            source: UsageEvidenceSource::DerivedExact,
        } if quantity.get() == 1 => Ok(()),
        _ => Err(PersistenceError::InternalServerError(Some(
            "request.count must be derived as exactly one and is not stored".into(),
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
        let envelope = crate::request_record::terminal_envelope_fixture(
            crate::request_record::success_record_fixture(request_id, 1000),
        )
        .unwrap();
        let aggregate =
            crate::request_record::NewTerminalRequestRecordAggregate::try_from_envelope(
                record_id, 1100, &envelope,
            )
            .unwrap();
        let snapshot = aggregate.channel_api.unwrap();
        let patch = snapshot.patch_snapshot_payload.unwrap().replace('\'', "''");
        let patch_hash = snapshot
            .patch_snapshot_sha256
            .unwrap()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>();
        let target_url = snapshot.actual_upstream_url.unwrap().replace('\'', "''");
        let target_url_bytes = snapshot.actual_upstream_url_original_bytes.unwrap();
        database
            .execute_sqlite_batch(format!(
                "BEGIN;INSERT INTO request_record (
                    record_id, request_id, client_request_id,
                    api_key_id, api_key_version_id, api_key_credential_id,
                    logical_model_id, logical_model_version_id,
                    provider_id, provider_version_id, model_id, model_version_id,
                    provider_credential_id,
                    operation, downstream_protocol, upstream_protocol, stream_mode,
                    requested_model_name, requested_model_namespace,
                    requested_model_variant, status, terminal_stage, visibility,
                    error_code, received_at, persisted_at, total_duration_ms,
                    upstream_request_sent_after_ms, first_response_body_after_ms,
                    first_token_after_ms, channel_snapshot_record_id
                ) VALUES (
                    {record_id}, '{request_id}', NULL,
                    101, 102, 103, NULL, NULL,
                    201, 202, 301, 302, 501,
                    'GENERATION', 'OPENAI', 'OPENAI', 'NON_STREAMING',
                    'gateway-model', 'PHYSICAL', 'BASE', 'SUCCESS',
                    'downstream_send', 'headers_committed', NULL,
                    1000, 1001, 1, 0, 1, NULL, {record_id}
                );
                INSERT INTO request_channel_api_snapshot (
                    request_record_id,provider_id,provider_version_id,model_id,model_version_id,
                    channel_type,api_id,request_contract,rules_version,selection_reason,
                    provider_credential_id,credential_form,credential_key_prefix,credential_key_last4,
                    patch_snapshot_schema_version,patch_snapshot_payload,patch_snapshot_sha256,
                    actual_upstream_method,actual_upstream_url,actual_upstream_url_truncated,actual_upstream_url_original_bytes
                ) VALUES (
                    {record_id},201,202,301,302,'OPENAI','chat_completions','CHAT_COMPLETIONS',1,'PROTOCOL_MATCH',
                    501,'API_KEY','sk-test','test',1,'{patch}',X'{patch_hash}',
                    'POST','{target_url}',FALSE,{target_url_bytes}
                );COMMIT;"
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

    #[test]
    fn frozen_rules_select_current_producers_and_preserve_legacy_wire_meaning() {
        let op = RequestOperation::Generation;
        let wire = Some(UpstreamProtocol::Openai);
        assert_eq!(
            profile_for_snapshot(
                op,
                wire,
                Some("CLINEPASS"),
                Some("chat_completions"),
                Some(2)
            )
            .unwrap(),
            UsageProducerProfile::ClinepassChatGeneration
        );
        assert_eq!(
            profile_for_snapshot(
                op,
                wire,
                Some("DEEPSEEK"),
                Some("chat_completions"),
                Some(2)
            )
            .unwrap(),
            UsageProducerProfile::DeepseekChatGeneration
        );
        assert_eq!(
            profile_for_snapshot(op, wire, Some("OPENAI"), Some("chat_completions"), Some(1))
                .unwrap(),
            UsageProducerProfile::OpenAiGeneration
        );
        assert!(profile_for_snapshot(op, wire, None, None, Some(2)).is_err());
        assert!(
            profile_for_snapshot(
                op,
                wire,
                Some("CLINEPASS"),
                Some("chat_completions"),
                Some(1)
            )
            .is_err()
        );
        assert!(
            profile_for_snapshot(
                op,
                wire,
                Some("DEEPSEEK"),
                Some("chat_completions"),
                Some(1)
            )
            .is_err()
        );
        assert!(
            profile_for_snapshot(
                op,
                Some(UpstreamProtocol::Anthropic),
                Some("CLINEPASS"),
                Some("chat_completions"),
                Some(2)
            )
            .is_err()
        );
        assert!(
            profile_for_snapshot(
                op,
                wire,
                Some("CLINEPASS"),
                Some("chat_completions"),
                Some(3)
            )
            .is_err()
        );
    }

    #[test]
    fn dedicated_profiles_round_trip_without_reinterpreting_applicability() {
        for profile in [
            UsageProducerProfile::DeepseekChatGeneration,
            UsageProducerProfile::DeepseekResponsesGeneration,
            UsageProducerProfile::DeepseekMessagesGeneration,
            UsageProducerProfile::ClinepassChatGeneration,
        ] {
            let mut observation = UsageObservation::dispatched(profile);
            observation
                .observe_meter(
                    UsageMeter::TokenOutput,
                    42,
                    UsageEvidenceSource::ProviderReported,
                )
                .unwrap();
            let fact = UsageFact::freeze(observation, UsageFinality::Final)
                .unwrap()
                .fact;
            let row = encode_row(41, &fact).unwrap();
            assert_eq!(decode_fact_for_profile(row.clone(), profile).unwrap(), fact);
            assert_eq!(
                fact.meters().get(UsageMeter::ImageOutputCount),
                UsageValue::NotApplicable
            );
            assert!(
                decode_fact(row, RequestOperation::Generation, Some(profile.protocol())).is_err()
            );
        }
    }

    #[test]
    fn terminal_row_omits_request_count_and_verifies_the_lower_bound() {
        let fact = complete_openai_fact();
        let row = encode_row(41, &fact).unwrap();
        assert_eq!(row.known_token_lower_bound, 15);
        assert_eq!(
            decode_fact(
                row.clone(),
                RequestOperation::Generation,
                Some(UpstreamProtocol::Openai),
            )
            .unwrap(),
            fact
        );
        let mut inconsistent = row;
        inconsistent.known_token_lower_bound = 14;
        assert!(
            decode_fact(
                inconsistent,
                RequestOperation::Generation,
                Some(UpstreamProtocol::Openai),
            )
            .is_err()
        );
    }

    #[tokio::test]
    async fn repository_round_trips_and_eager_loads_without_synthetic_identity() {
        let context = TestDatabase::new_sqlite_default("usage-fact-repository.sqlite").await;
        context.seed_terminal_evidence_identity_fixture().await;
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
        context.seed_terminal_evidence_identity_fixture().await;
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
        context.seed_terminal_evidence_identity_fixture().await;
        insert_parent(&context, 61, "00000000-0000-4000-8000-000000000061").await;
        UsageFactRepository::insert(&context.runtime(), 61, &complete_openai_fact())
            .await
            .unwrap();

        let plan = context.sqlite_query_plan(
            "SELECT request_record_id FROM usage_fact
             WHERE known_token_lower_bound >= 10",
        );
        assert!(
            plan.iter()
                .any(|step| step.contains("idx_usage_fact_known_token_lower_bound")),
            "known lower-bound filter did not use its expression index: {plan:?}"
        );
    }
}
