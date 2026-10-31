//! Fixed, typed Source30 ordinary columns. No legacy Terminal/Billing decoder is called.
use super::*;
use diesel::{
    QueryableByName,
    sql_types::{BigInt, Bool, Nullable, Text},
};

#[derive(QueryableByName)]
pub(super) struct SourceRow {
    #[diesel(sql_type=BigInt)]
    pub source_record_id: i64,
    #[diesel(sql_type=Text)]
    pub root_json: String,
    #[diesel(sql_type=BigInt)]
    pub request_record_id: i64,
    #[diesel(sql_type=BigInt)]
    pub record_format_version: i64,
    #[diesel(sql_type=Nullable<BigInt>)]
    pub first_response_body_after_ms: Option<i64>,
    #[diesel(sql_type=Nullable<BigInt>)]
    pub first_token_after_ms: Option<i64>,
    #[diesel(sql_type=Nullable<Text>)]
    pub usage_status: Option<String>,
    #[diesel(sql_type=Nullable<BigInt>)]
    pub known_token_lower_bound: Option<i64>,
    #[diesel(sql_type=Nullable<BigInt>)]
    pub known_input_tokens: Option<i64>,
    #[diesel(sql_type=Nullable<BigInt>)]
    pub known_cache_read_input_tokens: Option<i64>,
    #[diesel(sql_type=Nullable<BigInt>)]
    pub known_output_tokens: Option<i64>,
    #[diesel(sql_type=Nullable<BigInt>)]
    pub known_input_images: Option<i64>,
    #[diesel(sql_type=Nullable<BigInt>)]
    pub known_output_images: Option<i64>,
    #[diesel(sql_type=Nullable<BigInt>)]
    pub primary_output_tokens: Option<i64>,
    #[diesel(sql_type=Nullable<Text>)]
    pub pricing_currency_code: Option<String>,
    #[diesel(sql_type=Nullable<Text>)]
    pub wallet_currency_code: Option<String>,
    #[diesel(sql_type=Nullable<BigInt>)]
    pub pricing_amount_picos: Option<i64>,
    #[diesel(sql_type=Nullable<BigInt>)]
    pub cost_amount_picos: Option<i64>,
    #[diesel(sql_type=BigInt)]
    pub wallet_amount_picos: i64,
    #[diesel(sql_type=Nullable<BigInt>)]
    pub pricing_usd_amount_picos: Option<i64>,
    #[diesel(sql_type=Nullable<BigInt>)]
    pub cost_usd_amount_picos: Option<i64>,
    #[diesel(sql_type=Nullable<BigInt>)]
    pub wallet_usd_amount_picos: Option<i64>,
    #[diesel(sql_type=Text)]
    pub pricing_status: String,
    #[diesel(sql_type=Text)]
    pub cost_status: String,
    #[diesel(sql_type=Text)]
    pub wallet_settlement_status: String,
    #[diesel(sql_type=Bool)]
    pub has_pricing_adjustment: bool,
    #[diesel(sql_type=BigInt)]
    pub primary_pricing_issue_flags: i64,
    #[diesel(sql_type=Text)]
    pub detail_json: String,
    #[diesel(sql_type=Text)]
    pub billing_json: String,
    #[diesel(sql_type=Text)]
    pub request_transform_status: String,
    #[diesel(sql_type=Text)]
    pub response_transform_status: String,
    #[diesel(sql_type=Nullable<Text>)]
    pub diagnostic_json: Option<String>,
}

pub(super) fn select_sql(postgres: bool) -> Result<String> {
    let manifest = manifest()?;
    let mut pairs = Vec::new();
    for column in &manifest["request_record"] {
        let value = if column == "record_id"
            || column.ends_with("_id")
                && column != "request_id"
                && column != "client_request_id"
                && column != "api_id"
        {
            format!("CAST(r.\"{column}\" AS TEXT)")
        } else {
            format!("r.\"{column}\"")
        };
        pairs.push(format!("'{column}',{value}"));
    }
    let object = if postgres {
        "json_build_object"
    } else {
        "json_object"
    };
    let lengths = [
        "client_request_id",
        "requested_model_name",
        "resolved_patch_suffix",
        "upstream_reported_model",
        "error_code",
    ]
    .iter()
    .map(|c| {
        if postgres {
            format!("COALESCE(octet_length(r.{c}),0)")
        } else {
            format!("COALESCE(length(CAST(r.{c} AS BLOB)),0)")
        }
    })
    .collect::<Vec<_>>()
    .join("+");
    Ok(format!(
        "SELECT r.record_id AS source_record_id,CASE WHEN {lengths}<=33554432 THEN CAST({object}({}) AS TEXT) ELSE '{{}}' END AS root_json,d.* FROM request_record r JOIN request_record_data d ON d.request_record_id=r.record_id WHERE r.record_id>$1 ORDER BY r.record_id LIMIT 1",
        pairs.join(",")
    ))
}
