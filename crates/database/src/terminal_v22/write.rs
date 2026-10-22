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
    input: &TerminalRequestInputV22,
    control: &TerminalWriteControlV22,
) -> Result<(), TerminalStoreV22Error>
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
    Statement::new("INSERT INTO request_record(record_id,request_id,client_request_id,user_id,api_key_id,api_key_credential_id,logical_model_id,logical_model_version_id,model_id,model_version_id,provider_id,provider_version_id,provider_credential_id,api_id,requested_model_name,resolved_patch_suffix,upstream_reported_model,operation,downstream_protocol,status,visibility,error_code,upstream_outcome,actual_response_mode,upstream_http_status,received_at,persisted_at,total_duration_ms) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15,$16,$17,$18,$19,$20,$21,$22,$23,$24,$25,$26,$27,$28)")
 .bind::<BigInt,_>(r.record_id.get())
 .bind::<Text,_>(r.request_id.as_str())
 .bind::<Nullable<Text>,_>(r.client_request_id.as_deref())
 .bind::<BigInt,_>(r.user_id.get())
 .bind::<BigInt,_>(r.api_key_id.get())
 .bind::<BigInt,_>(r.api_key_credential_id.get())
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
.execute(&mut *conn).await?;
    control.check(super::store::WriteStage::Root)?;
    Statement::new("INSERT INTO request_record_data(request_record_id,record_format_version,upstream_request_sent_after_ms,first_response_body_after_ms,first_token_after_ms,usage_status,known_token_lower_bound,known_input_tokens,known_cache_read_input_tokens,known_output_tokens,known_input_images,known_output_images,primary_output_tokens,pricing_currency_code,wallet_currency_code,pricing_amount_picos,cost_amount_picos,wallet_amount_picos,pricing_usd_amount_picos,cost_usd_amount_picos,wallet_usd_amount_picos,pricing_status,cost_status,wallet_settlement_status,has_pricing_adjustment,primary_pricing_issue_flags,detail_json,billing_json) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15,$16,$17,$18,$19,$20,$21,$22,$23,$24,$25,$26,$27,$28)")
 .bind::<BigInt,_>(d.request_record_id.get())
 .bind::<BigInt,_>(i64::from(d.record_format_version))
 .bind::<Nullable<BigInt>,_>(d.upstream_request_sent_after_ms)
 .bind::<Nullable<BigInt>,_>(d.first_response_body_after_ms)
 .bind::<Nullable<BigInt>,_>(d.first_token_after_ms)
 .bind::<Nullable<Text>,_>(d.usage_status.as_ref().map(enum_text).transpose()?)
 .bind::<Nullable<BigInt>,_>(d.known_token_lower_bound.map(|v|v.get()))
 .bind::<Nullable<BigInt>,_>(d.known_input_tokens.map(|v|v.get()))
 .bind::<Nullable<BigInt>,_>(d.known_cache_read_input_tokens.map(|v|v.get()))
 .bind::<Nullable<BigInt>,_>(d.known_output_tokens.map(|v|v.get()))
 .bind::<Nullable<BigInt>,_>(d.known_input_images.map(|v|v.get()))
 .bind::<Nullable<BigInt>,_>(d.known_output_images.map(|v|v.get()))
 .bind::<Nullable<BigInt>,_>(d.primary_output_tokens.map(|v|v.get()))
 .bind::<Nullable<Text>,_>(d.pricing_currency_code.as_ref().map(enum_text).transpose()?)
 .bind::<Nullable<Text>,_>(d.wallet_currency_code.as_ref().map(enum_text).transpose()?)
 .bind::<Nullable<BigInt>,_>(d.pricing_amount_picos.map(|v|v.get()))
 .bind::<Nullable<BigInt>,_>(d.cost_amount_picos.map(|v|v.get()))
 .bind::<BigInt,_>(d.wallet_amount_picos.get())
 .bind::<Nullable<BigInt>,_>(d.pricing_usd_amount_picos.map(|v|v.get()))
 .bind::<Nullable<BigInt>,_>(d.cost_usd_amount_picos.map(|v|v.get()))
 .bind::<Nullable<BigInt>,_>(d.wallet_usd_amount_picos.map(|v|v.get()))
 .bind::<Text,_>(enum_text(&d.pricing_status)?)
 .bind::<Text,_>(enum_text(&d.cost_status)?)
 .bind::<Text,_>(enum_text(&d.wallet_settlement_status)?)
 .bind::<Bool,_>(d.has_pricing_adjustment)
 .bind::<BigInt,_>(i64::from(d.primary_pricing_issue_flags))
 .bind::<Text,_>(input.terminal.detail_json())
 .bind::<Text,_>(input.terminal.billing_json())
.execute(&mut *conn).await?;
    control.check(super::store::WriteStage::Data)?;
    if let Some(t) = &i.tool {
        Statement::new("INSERT INTO request_record_tool(request_record_id,tool_model_version_id,tool_pricing_usd_amount_picos,tool_cost_usd_amount_picos,tool_wallet_usd_amount_picos,primary_pricing_status,tool_pricing_status,primary_cost_status,tool_cost_status,primary_wallet_settlement_status,tool_wallet_settlement_status,tool_pricing_issue_flags) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12)")
 .bind::<BigInt,_>(t.request_record_id.get())
 .bind::<BigInt,_>(t.tool_model_version_id.get())
 .bind::<Nullable<BigInt>,_>(t.tool_pricing_usd_amount_picos.map(|v|v.get()))
 .bind::<Nullable<BigInt>,_>(t.tool_cost_usd_amount_picos.map(|v|v.get()))
 .bind::<Nullable<BigInt>,_>(t.tool_wallet_usd_amount_picos.map(|v|v.get()))
 .bind::<Text,_>(enum_text(&t.primary_pricing_status)?)
 .bind::<Text,_>(enum_text(&t.tool_pricing_status)?)
 .bind::<Text,_>(enum_text(&t.primary_cost_status)?)
 .bind::<Text,_>(enum_text(&t.tool_cost_status)?)
 .bind::<Text,_>(enum_text(&t.primary_wallet_settlement_status)?)
 .bind::<Text,_>(enum_text(&t.tool_wallet_settlement_status)?)
 .bind::<BigInt,_>(i64::from(t.tool_pricing_issue_flags))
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
    if let Some(d) = &input.diagnostic {
        Statement::new("INSERT INTO request_diagnostic_context(request_record_id,schema_version,source,entry_kind,case_id,template_version,step_ordinal,provider_id,provider_version_id,model_id,model_version_id,channel_type,api_id,request_contract,operation,is_stream,provider_credential_id,credential_form,context_payload,context_sha256,created_at) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15,$16,$17,$18,$19,$20,$21)")
 .bind::<BigInt,_>(r.record_id.get())
 .bind::<BigInt,_>(d.schema_version)
 .bind::<Text,_>("ADMIN_DIAGNOSTIC")
 .bind::<Text,_>(&d.entry_kind)
 .bind::<Text,_>(&d.case_id)
 .bind::<BigInt,_>(d.template_version)
 .bind::<BigInt,_>(d.step_ordinal)
 .bind::<BigInt,_>(d.provider_id)
 .bind::<BigInt,_>(d.provider_version_id)
 .bind::<BigInt,_>(d.model_id)
 .bind::<BigInt,_>(d.model_version_id)
 .bind::<Text,_>(&d.channel_type)
 .bind::<Text,_>(&d.api_id)
 .bind::<Text,_>(&d.request_contract)
 .bind::<Text,_>(&d.operation)
 .bind::<Bool,_>(d.is_stream)
 .bind::<BigInt,_>(d.provider_credential_id)
 .bind::<Text,_>(&d.credential_form)
 .bind::<Text,_>(&d.payload)
 .bind::<Binary,_>(d.digest.clone())
 .bind::<BigInt,_>(d.created_at)
.execute(&mut *conn).await?;
    }
    if let Some(s) = &input.sensitive {
        Statement::new("INSERT INTO request_sensitive_content_summary(request_record_id,schema_version,summary_payload,summary_sha256) VALUES($1,$2,$3,$4)")
 .bind::<BigInt,_>(r.record_id.get())
 .bind::<Integer,_>(s.schema_version)
 .bind::<Text,_>(&s.payload)
 .bind::<Binary,_>(s.digest.clone())
.execute(&mut *conn).await?;
    }
    control.check(super::store::WriteStage::Auxiliary)?;
    Ok(())
}

pub(super) fn enum_text<T: serde::Serialize>(v: &T) -> Result<String, TerminalStoreV22Error> {
    match serde_json::to_value(v).map_err(|_| TerminalStoreV22Error::InvalidInput)? {
        serde_json::Value::String(s) => Ok(s),
        _ => Err(TerminalStoreV22Error::InvalidInput),
    }
}
