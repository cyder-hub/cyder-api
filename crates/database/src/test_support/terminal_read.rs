//! Test-only inspection of actual native committed rows; no historical DTOs.
use crate::{
    runtime::{DatabaseRuntime, DatabaseWorkload, RuntimeConnection},
    terminal::TerminalStoreError as Error,
};
use cyder_domain::{
    canonical::{CanonicalJsonCodec, MAX_CANONICAL_JSON_DEPTH},
    request_evidence::facts::*,
};
use diesel::{QueryableByName, sql_types::Text};
use diesel_async::RunQueryDsl;
use serde_json::Value;
#[derive(QueryableByName)]
struct Row {
    #[diesel(sql_type=Text)]
    payload: String,
}
/// One compound SQL statement observes root/data/tool/Artifact in one snapshot.
/// Money and identity are restored as decimal strings before the closed native
/// validator runs. No prices, names, currencies or quantities are fabricated.
pub async fn load_terminal(
    database: &DatabaseRuntime,
    request_id: &str,
) -> Result<TerminalRecord, Error> {
    let request_id = request_id.to_owned();
    let row = database
        .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
            Box::pin(async move {
                Ok::<_, Error>(match connection {
                    RuntimeConnection::Postgres(conn) => {
                        diesel::sql_query(PG)
                            .bind::<Text, _>(&request_id)
                            .get_result::<Row>(&mut **conn)
                            .await?
                    }
                    RuntimeConnection::Sqlite(conn) => {
                        diesel::sql_query(SQLITE)
                            .bind::<Text, _>(&request_id)
                            .get_result::<Row>(&mut **conn)
                            .await?
                    }
                })
            })
        })
        .await?;
    let codec = CanonicalJsonCodec::try_new(MAX_TERMINAL_BYTES * 2, MAX_CANONICAL_JSON_DEPTH)
        .map_err(|_| Error::InconsistentRecord)?;
    let mut value: Value = codec
        .decode(row.payload.as_bytes())
        .map_err(|_| Error::InconsistentRecord)?;
    fn ordinary(row: &mut Value) -> Result<BillingReferences, Error> {
        let object = row.as_object_mut().ok_or(Error::InconsistentRecord)?;
        let mut id = |name| -> Result<Option<FactId>, Error> {
            let value = object.remove(name).ok_or(Error::InconsistentRecord)?;
            if value.is_null() {
                return Ok(None);
            }
            Ok(Some(FactId::try_new(
                value.as_i64().ok_or(Error::InconsistentRecord)?,
            )?))
        };
        Ok(BillingReferences {
            rate_card_version_id: id("rate_card_version_id")?,
            pricing_adjustment_id: id("pricing_adjustment_id")?,
        })
    }
    let references = ordinary(&mut value["data"])?;
    let raw = value["data"]["billing_json"]
        .as_str()
        .ok_or(Error::InconsistentRecord)?;
    let billing = StoredBillingBody::decode(raw.as_bytes())?.assemble(references)?;
    value["data"]["billing_json"] =
        serde_json::to_value(billing).map_err(|_| Error::InconsistentRecord)?;
    for body in ["detail_json", "diagnostic_json"] {
        if body == "diagnostic_json" && value["data"][body].is_null() {
            continue;
        }
        let raw = value["data"][body]
            .as_str()
            .ok_or(Error::InconsistentRecord)?;
        value["data"][body] = codec
            .decode(raw.as_bytes())
            .map_err(|_| Error::InconsistentRecord)?;
    }
    fn integers(value: &mut Value, names: &[&str]) -> Result<(), Error> {
        for name in names {
            let v = value.get_mut(*name).ok_or(Error::InconsistentRecord)?;
            if v.is_null() {
                continue;
            }
            let n = v.as_i64().ok_or(Error::InconsistentRecord)?;
            *v = Value::String(n.to_string());
        }
        Ok(())
    }
    integers(
        &mut value["record"],
        &[
            "record_id",
            "user_id",
            "api_key_id",
            "api_key_credential_id",
            "logical_model_id",
            "logical_model_version_id",
            "model_id",
            "model_version_id",
            "provider_id",
            "provider_version_id",
            "provider_credential_id",
        ],
    )?;
    integers(
        &mut value["data"],
        &[
            "request_record_id",
            "primary_token_lower_bound",
            "primary_input_tokens",
            "primary_output_tokens",
            "primary_uncached_input_tokens",
            "primary_cache_read_input_tokens",
            "primary_cache_write_input_tokens",
            "primary_input_images",
            "primary_output_images",
            "primary_amount_picos",
            "primary_wallet_amount_picos",
            "primary_usd_amount_picos",
        ],
    )?;
    for tool in value["tools"]
        .as_array_mut()
        .ok_or(Error::InconsistentRecord)?
    {
        integers(
            tool,
            &[
                "request_record_id",
                "model_version_id",
                "call_count",
                "token_lower_bound",
                "input_tokens",
                "output_tokens",
                "uncached_input_tokens",
                "cache_read_input_tokens",
                "cache_write_input_tokens",
                "input_images",
                "output_images",
                "amount_picos",
                "wallet_amount_picos",
                "usd_amount_picos",
            ],
        )?;
        let references = ordinary(tool)?;
        let raw = tool["billing_json"]
            .as_str()
            .ok_or(Error::InconsistentRecord)?;
        let billing = StoredToolBillingBody::decode(raw.as_bytes())?.assemble(references)?;
        tool["billing_json"] =
            serde_json::to_value(billing).map_err(|_| Error::InconsistentRecord)?;
        let raw = tool["detail_json"]
            .as_str()
            .ok_or(Error::InconsistentRecord)?;
        tool["detail_json"] = codec
            .decode(raw.as_bytes())
            .map_err(|_| Error::InconsistentRecord)?;
    }
    for artifact in value["artifacts"]
        .as_array_mut()
        .ok_or(Error::InconsistentRecord)?
    {
        integers(
            artifact,
            &[
                "request_record_id",
                "original_size_bytes",
                "stored_size_bytes",
            ],
        )?;
    }
    Ok(TerminalRecord::decode(
        &serde_json::to_vec(&value).map_err(|_| Error::InconsistentRecord)?,
    )?)
}
const SQLITE: &str = r#"SELECT json_object('record',json_object('record_id',r.record_id,'request_id',r.request_id,'client_request_id',r.client_request_id,'user_id',r.user_id,'api_key_id',r.api_key_id,'api_key_credential_id',r.api_key_credential_id,'logical_model_id',r.logical_model_id,'logical_model_version_id',r.logical_model_version_id,'model_id',r.model_id,'model_version_id',r.model_version_id,'provider_id',r.provider_id,'provider_version_id',r.provider_version_id,'provider_credential_id',r.provider_credential_id,'api_id',r.api_id,'requested_model_name',r.requested_model_name,'resolved_patch_suffix',r.resolved_patch_suffix,'upstream_reported_model',r.upstream_reported_model,'operation',r.operation,'downstream_protocol',r.downstream_protocol,'status',r.status,'visibility',r.visibility,'error_code',r.error_code,'upstream_outcome',r.upstream_outcome,'actual_response_mode',r.actual_response_mode,'upstream_http_status',r.upstream_http_status,'received_at',r.received_at,'persisted_at',r.persisted_at,'total_duration_ms',r.total_duration_ms,'request_source',r.request_source,'upstream_request_sent_after_ms',r.upstream_request_sent_after_ms),'data',json_object('request_record_id',d.request_record_id,'first_response_body_after_ms',d.first_response_body_after_ms,'first_token_after_ms',d.first_token_after_ms,'primary_usage_flags',d.primary_usage_flags,'primary_token_lower_bound',d.primary_token_lower_bound,'primary_input_tokens',d.primary_input_tokens,'primary_output_tokens',d.primary_output_tokens,'primary_uncached_input_tokens',d.primary_uncached_input_tokens,'primary_cache_read_input_tokens',d.primary_cache_read_input_tokens,'primary_cache_write_input_tokens',d.primary_cache_write_input_tokens,'primary_input_images',d.primary_input_images,'primary_output_images',d.primary_output_images,'primary_pricing_currency_code',d.primary_pricing_currency_code,'wallet_currency_code',d.wallet_currency_code,'primary_amount_picos',d.primary_amount_picos,'primary_wallet_amount_picos',d.primary_wallet_amount_picos,'primary_usd_amount_picos',d.primary_usd_amount_picos,'primary_pricing_status',d.primary_pricing_status,'primary_cost_status',d.primary_cost_status,'primary_wallet_settlement_status',d.primary_wallet_settlement_status,'accounting_flags',d.accounting_flags,'pricing_flags',d.pricing_flags,'rate_card_version_id',d.rate_card_version_id,'pricing_adjustment_id',d.pricing_adjustment_id,'request_transform_status',d.request_transform_status,'response_transform_status',d.response_transform_status,'detail_json',d.detail_json,'billing_json',d.billing_json,'diagnostic_json',d.diagnostic_json),'tools',COALESCE((SELECT json_group_array(json(payload)) FROM (SELECT json_object('request_record_id',t.request_record_id,'tool_ordinal',t.tool_ordinal,'tool_kind',t.tool_kind,'model_version_id',t.model_version_id,'upstream_reported_model',t.upstream_reported_model,'call_count',t.call_count,'usage_flags',t.usage_flags,'token_lower_bound',t.token_lower_bound,'input_tokens',t.input_tokens,'output_tokens',t.output_tokens,'uncached_input_tokens',t.uncached_input_tokens,'cache_read_input_tokens',t.cache_read_input_tokens,'cache_write_input_tokens',t.cache_write_input_tokens,'input_images',t.input_images,'output_images',t.output_images,'pricing_currency_code',t.pricing_currency_code,'amount_picos',t.amount_picos,'wallet_amount_picos',t.wallet_amount_picos,'usd_amount_picos',t.usd_amount_picos,'pricing_status',t.pricing_status,'cost_status',t.cost_status,'wallet_settlement_status',t.wallet_settlement_status,'accounting_flags',t.accounting_flags,'pricing_flags',t.pricing_flags,'rate_card_version_id',t.rate_card_version_id,'pricing_adjustment_id',t.pricing_adjustment_id,'detail_json',t.detail_json,'billing_json',t.billing_json) AS payload FROM request_record_tool t WHERE t.request_record_id=r.record_id ORDER BY t.tool_ordinal)),'[]'),'artifacts',(SELECT json_group_array(json_object('request_record_id',a.request_record_id,'artifact_kind',a.artifact_kind,'storage_backend',a.storage_backend,'object_state',a.object_state,'object_state_updated_at',a.object_state_updated_at,'captured_at',a.captured_at,'partial_reason',a.partial_reason,'failure_code',a.failure_code,'content_type',a.content_type,'content_encoding',a.content_encoding,'original_size_bytes',a.original_size_bytes,'stored_size_bytes',a.stored_size_bytes,'content_sha256',a.content_sha256,'object_sha256',a.object_sha256)) FROM request_artifact a WHERE a.request_record_id=r.record_id)) AS payload FROM request_record r JOIN request_record_data d ON d.request_record_id=r.record_id WHERE r.request_id=$1"#;
const PG: &str = r#"SELECT json_build_object('record',row_to_json(r),'data',row_to_json(d),'tools',COALESCE((SELECT json_agg(row_to_json(t) ORDER BY tool_ordinal) FROM request_record_tool t WHERE t.request_record_id=r.record_id),'[]'::json),'artifacts',COALESCE((SELECT json_agg(row_to_json(a)) FROM request_artifact a WHERE a.request_record_id=r.record_id),'[]'::json))::text AS payload FROM request_record r JOIN request_record_data d ON d.request_record_id=r.record_id WHERE r.request_id=$1"#;
