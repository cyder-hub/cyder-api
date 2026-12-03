use super::*;
use crate::runtime::statement::Statement;
use diesel::{
    backend::DieselReserveSpecialization,
    deserialize::FromSql,
    serialize::ToSql,
    sql_types::{BigInt, Binary, Bool, HasSqlType, Integer, Nullable, SmallInt, Text},
};
use diesel_async::{AsyncConnection, RunQueryDsl};

pub(super) async fn insert_rows<C>(
    conn: &mut C,
    input: &TerminalRequestInput,
    control: &TerminalWriteControl,
) -> Result<(), TerminalStoreError>
where
    C: AsyncConnection + Send,
    for<'a> &'a mut C: RunQueryDsl<C>,
    C::Backend: 'static
        + DieselReserveSpecialization
        + HasSqlType<BigInt>
        + HasSqlType<Binary>
        + HasSqlType<Bool>
        + HasSqlType<Integer>
        + HasSqlType<SmallInt>
        + HasSqlType<Text>,
    i64: ToSql<BigInt, C::Backend> + FromSql<BigInt, C::Backend>,
    i32: ToSql<Integer, C::Backend> + FromSql<Integer, C::Backend>,
    i16: ToSql<SmallInt, C::Backend> + FromSql<SmallInt, C::Backend>,
    bool: ToSql<Bool, C::Backend> + FromSql<Bool, C::Backend>,
    str: ToSql<Text, C::Backend>,
    String: FromSql<Text, C::Backend>,
    Vec<u8>: ToSql<Binary, C::Backend> + FromSql<Binary, C::Backend>,
{
    let i = input.terminal.input();
    let r = &i.record;
    let d = &i.data;
    Statement::new("INSERT INTO request_record(record_id,request_id,client_request_id,user_id,api_key_id,api_key_credential_id,logical_model_id,logical_model_version_id,model_id,model_version_id,provider_id,provider_version_id,provider_credential_id,api_id,requested_model_name,resolved_patch_suffix,upstream_reported_model,operation,downstream_protocol,status,visibility,error_code,upstream_outcome,actual_response_mode,upstream_http_status,received_at,persisted_at,total_duration_ms,request_source,upstream_request_sent_after_ms) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15,$16,$17,$18,$19,$20,$21,$22,$23,$24,$25,$26,$27,$28,$29,$30)")
 .bind::<BigInt,_>(r.record_id.get())
 .bind::<Text,_>(r.request_id.as_str())
 .bind::<Nullable<Text>,_>(r.client_request_id.as_deref())
 .bind::<BigInt,_>(r.user_id.get())
 .bind::<Nullable<BigInt>,_>(r.api_key_id.map(|id|id.get()))
 .bind::<Nullable<BigInt>,_>(r.api_key_credential_id.map(|id|id.get()))
 .bind::<Nullable<BigInt>,_>(r.logical_model_id.map(|v|v.get()))
 .bind::<Nullable<BigInt>,_>(r.logical_model_version_id.map(|v|v.get()))
 .bind::<Nullable<BigInt>,_>(r.model_id.map(|v|v.get()))
 .bind::<Nullable<BigInt>,_>(r.model_version_id.map(|v|v.get()))
 .bind::<Nullable<BigInt>,_>(r.provider_id.map(|v|v.get()))
 .bind::<Nullable<BigInt>,_>(r.provider_version_id.map(|v|v.get()))
 .bind::<Nullable<BigInt>,_>(r.provider_credential_id.map(|v|v.get()))
 .bind::<Nullable<Text>,_>(r.api_id.map(|v|v.as_str()))
 .bind::<Nullable<Text>,_>(r.requested_model_name.as_deref())
 .bind::<Nullable<Text>,_>(r.resolved_patch_suffix.as_deref())
 .bind::<Nullable<Text>,_>(r.upstream_reported_model.as_deref())
 .bind::<Text,_>(enum_text(&r.operation)?)
 .bind::<Text,_>(enum_text(&r.downstream_protocol)?)
 .bind::<Text,_>(enum_text(&r.status)?)
 .bind::<Text,_>(enum_text(&r.visibility)?)
 .bind::<Nullable<Text>,_>(r.error_code.as_ref().map(enum_text).transpose()?)
 .bind::<Text,_>(enum_text(&r.upstream_outcome)?)
 .bind::<Text,_>(enum_text(&r.actual_response_mode)?)
 .bind::<Nullable<BigInt>,_>(r.upstream_http_status.map(i64::from))
 .bind::<BigInt,_>(r.received_at)
 .bind::<BigInt,_>(r.persisted_at)
 .bind::<BigInt,_>(r.total_duration_ms)
 .bind::<Text,_>(r.request_source.as_str())
 .bind::<Nullable<BigInt>,_>(r.upstream_request_sent_after_ms)
.execute(&mut *conn).await?;
    control.check(super::store::WriteStage::Root)?;
    Statement::new("INSERT INTO request_record_data(request_record_id,first_response_body_after_ms,first_token_after_ms,primary_usage_flags,primary_token_lower_bound,primary_input_tokens,primary_output_tokens,primary_uncached_input_tokens,primary_cache_read_input_tokens,primary_cache_write_input_tokens,primary_input_images,primary_output_images,primary_pricing_currency_code,wallet_currency_code,primary_amount_picos,primary_wallet_amount_picos,primary_usd_amount_picos,primary_pricing_status,primary_cost_status,primary_wallet_settlement_status,accounting_flags,pricing_flags,rate_card_version_id,pricing_adjustment_id,request_transform_status,response_transform_status,detail_json,billing_json,diagnostic_json) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15,$16,$17,$18,$19,$20,$21,$22,$23,$24,$25,$26,$27,$28,$29)")
 .bind::<BigInt,_>(d.request_record_id.get())
 .bind::<Nullable<BigInt>,_>(d.first_response_body_after_ms)
 .bind::<Nullable<BigInt>,_>(d.first_token_after_ms)
 .bind::<Integer,_>(d.primary_usage_flags.bits() as i32)
 .bind::<BigInt,_>(d.primary_token_lower_bound.get())
 .bind::<BigInt,_>(d.primary_input_tokens.get())
 .bind::<BigInt,_>(d.primary_output_tokens.get())
 .bind::<BigInt,_>(d.primary_uncached_input_tokens.get())
 .bind::<BigInt,_>(d.primary_cache_read_input_tokens.get())
 .bind::<BigInt,_>(d.primary_cache_write_input_tokens.get())
 .bind::<BigInt,_>(d.primary_input_images.get())
 .bind::<BigInt,_>(d.primary_output_images.get())
 .bind::<Nullable<Text>,_>(d.primary_pricing_currency_code.as_ref().map(enum_text).transpose()?)
 .bind::<Nullable<Text>,_>(d.wallet_currency_code.as_ref().map(enum_text).transpose()?)
 .bind::<BigInt,_>(d.primary_amount_picos.get())
 .bind::<BigInt,_>(d.primary_wallet_amount_picos.get())
 .bind::<BigInt,_>(d.primary_usd_amount_picos.get())
 .bind::<Text,_>(enum_text(&d.primary_pricing_status)?)
 .bind::<Text,_>(enum_text(&d.primary_cost_status)?)
 .bind::<Text,_>(enum_text(&d.primary_wallet_settlement_status)?)
 .bind::<Integer,_>(d.accounting_flags.bits() as i32)
 .bind::<Integer,_>(d.pricing_flags.bits() as i32)
 .bind::<Nullable<BigInt>,_>(d.billing_json.rate_card_version_id.map(|id|id.get()))
 .bind::<Nullable<BigInt>,_>(d.billing_json.pricing_adjustment_id.map(|id|id.get()))
 .bind::<Text,_>(d.request_transform_status.as_str())
 .bind::<Text,_>(d.response_transform_status.as_str())
 .bind::<Text,_>(input.terminal.detail_json())
 .bind::<Text,_>(input.terminal.billing_json())
 .bind::<Nullable<Text>,_>(input.terminal.diagnostic_json())
.execute(&mut *conn).await?;
    control.check(super::store::WriteStage::Data)?;
    for t in &i.tools {
        Statement::new("INSERT INTO request_record_tool(request_record_id,tool_ordinal,tool_kind,model_version_id,upstream_reported_model,call_count,usage_flags,token_lower_bound,input_tokens,output_tokens,uncached_input_tokens,cache_read_input_tokens,cache_write_input_tokens,input_images,output_images,pricing_currency_code,amount_picos,wallet_amount_picos,usd_amount_picos,pricing_status,cost_status,wallet_settlement_status,accounting_flags,pricing_flags,rate_card_version_id,pricing_adjustment_id,detail_json,billing_json) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15,$16,$17,$18,$19,$20,$21,$22,$23,$24,$25,$26,$27,$28)")
 .bind::<BigInt,_>(t.request_record_id.get())
 .bind::<Integer,_>(t.tool_ordinal as i32)
 .bind::<Text,_>(t.tool_kind.as_str())
 .bind::<Nullable<BigInt>,_>(t.model_version_id.map(|id| id.get()))
 .bind::<Nullable<Text>,_>(t.upstream_reported_model.as_deref())
 .bind::<BigInt,_>(t.call_count.get())
 .bind::<Integer,_>(t.usage_flags.bits() as i32)
 .bind::<BigInt,_>(t.token_lower_bound.get())
 .bind::<BigInt,_>(t.input_tokens.get())
 .bind::<BigInt,_>(t.output_tokens.get())
 .bind::<BigInt,_>(t.uncached_input_tokens.get())
 .bind::<BigInt,_>(t.cache_read_input_tokens.get())
 .bind::<BigInt,_>(t.cache_write_input_tokens.get())
 .bind::<BigInt,_>(t.input_images.get())
 .bind::<BigInt,_>(t.output_images.get())
 .bind::<Nullable<Text>,_>(t.pricing_currency_code.as_ref().map(enum_text).transpose()?)
 .bind::<BigInt,_>(t.amount_picos.get())
 .bind::<BigInt,_>(t.wallet_amount_picos.get())
 .bind::<BigInt,_>(t.usd_amount_picos.get())
 .bind::<Text,_>(enum_text(&t.pricing_status)?)
 .bind::<Text,_>(enum_text(&t.cost_status)?)
 .bind::<Text,_>(enum_text(&t.wallet_settlement_status)?)
 .bind::<Integer,_>(t.accounting_flags.bits() as i32)
 .bind::<Integer,_>(t.pricing_flags.bits() as i32)
 .bind::<Nullable<BigInt>,_>(t.billing_json.rate_card_version_id.map(|id|id.get()))
 .bind::<Nullable<BigInt>,_>(t.billing_json.pricing_adjustment_id.map(|id|id.get()))
 .bind::<Text,_>(serde_json::to_string(&t.detail_json).map_err(|_| TerminalStoreError::InvalidInput)?)
 .bind::<Text,_>(serde_json::to_string(&t.billing_json.stored_body()).map_err(|_| TerminalStoreError::InvalidInput)?)
.execute(&mut *conn).await?;
    }
    control.check(super::store::WriteStage::Tool)?;
    for a in &i.artifacts {
        Statement::new("INSERT INTO request_artifact(request_record_id,artifact_kind,storage_backend,object_state,object_state_updated_at,captured_at,partial_reason,failure_code,content_type,content_encoding,original_size_bytes,stored_size_bytes,content_sha256,object_sha256) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14)")
 .bind::<BigInt,_>(a.request_record_id.get())
 .bind::<Text,_>(enum_text(&a.artifact_kind)?)
 .bind::<Nullable<Text>,_>(a.storage_backend.as_ref().map(enum_text).transpose()?)
 .bind::<Text,_>(enum_text(&a.object_state)?)
 .bind::<BigInt,_>(a.object_state_updated_at)
 .bind::<BigInt,_>(a.captured_at)
 .bind::<Nullable<Text>,_>(a.partial_reason.as_ref().map(enum_text).transpose()?)
 .bind::<Nullable<Text>,_>(a.failure_code.as_ref().map(enum_text).transpose()?)
 .bind::<Text,_>(enum_text(&a.content_type)?)
 .bind::<Text,_>(enum_text(&a.content_encoding)?)
 .bind::<Nullable<BigInt>,_>(a.original_size_bytes.map(|v|v.get()))
 .bind::<Nullable<BigInt>,_>(a.stored_size_bytes.map(|v|v.get()))
 .bind::<Nullable<Text>,_>(a.content_sha256.as_deref())
 .bind::<Nullable<Text>,_>(a.object_sha256.as_deref())
.execute(&mut *conn).await?;
    }
    control.check(super::store::WriteStage::Artifacts)?;
    if let Some(s) = &input.sensitive {
        Statement::new("INSERT INTO request_sensitive_content_summary(request_record_id,summary_payload) VALUES($1,$2)")
 .bind::<BigInt,_>(r.record_id.get())
 .bind::<Text,_>(&s.payload)
.execute(&mut *conn).await?;
    }
    control.check(super::store::WriteStage::Auxiliary)?;
    Ok(())
}

pub(super) fn enum_text<T: serde::Serialize>(v: &T) -> Result<String, TerminalStoreError> {
    match serde_json::to_value(v).map_err(|_| TerminalStoreError::InvalidInput)? {
        serde_json::Value::String(s) => Ok(s),
        _ => Err(TerminalStoreError::InvalidInput),
    }
}
