use diesel::{
    QueryableByName,
    sql_types::{BigInt, Binary, Integer, Nullable, SmallInt, Text},
};
#[derive(QueryableByName)]
pub(super) struct ExistingRow {
    #[diesel(sql_type=BigInt)]
    pub record_id: i64,
    #[diesel(sql_type=Text)]
    pub request_id: String,
    #[diesel(sql_type=BigInt)]
    pub user_id: i64,
    #[diesel(sql_type=BigInt)]
    pub api_key_id: i64,
    #[diesel(sql_type=BigInt)]
    pub api_key_credential_id: i64,
    #[diesel(sql_type=BigInt)]
    pub persisted_at: i64,
    #[diesel(sql_type=Nullable<BigInt>)]
    pub record_format_version: Option<i64>,
    #[diesel(sql_type=Nullable<BigInt>)]
    pub wallet_amount_picos: Option<i64>,
    #[diesel(sql_type=Nullable<Text>)]
    pub wallet_currency_code: Option<String>,
    #[diesel(sql_type = Nullable<Text>)]
    pub wallet_settlement_status: Option<String>,
    #[diesel(sql_type=BigInt)]
    pub tool_expected: i64,
    #[diesel(sql_type=BigInt)]
    pub tool_count: i64,
    #[diesel(sql_type=BigInt)]
    pub debit_count: i64,
    #[diesel(sql_type=Nullable<BigInt>)]
    pub debit_amount: Option<i64>,
    #[diesel(sql_type=Nullable<BigInt>)]
    pub debit_user_id: Option<i64>,
}
#[derive(QueryableByName)]
pub(super) struct IdRow {
    #[diesel(sql_type=BigInt)]
    pub id: i64,
}
#[derive(QueryableByName)]
pub(super) struct ModelRow {
    #[diesel(sql_type=BigInt)]
    pub id: i64,
    #[diesel(sql_type=BigInt)]
    pub model_id: i64,
    #[diesel(sql_type=BigInt)]
    pub provider_id: i64,
}
#[derive(QueryableByName)]
pub(super) struct ProfileRow {
    #[diesel(sql_type=BigInt)]
    pub id: i64,
    #[diesel(sql_type=BigInt)]
    pub model_id: i64,
    #[diesel(sql_type=Text)]
    pub billing_scene: String,
    #[diesel(sql_type=Text)]
    pub accounting_mode: String,
    #[diesel(sql_type=Nullable<BigInt>)]
    pub rate_card_id: Option<i64>,
    #[diesel(sql_type=BigInt)]
    pub created_at: i64,
}
#[derive(QueryableByName)]
pub(super) struct CardRow {
    #[diesel(sql_type=BigInt)]
    pub id: i64,
    #[diesel(sql_type=BigInt)]
    pub rate_card_id: i64,
    #[diesel(sql_type=Text)]
    pub billing_scene: String,
    #[diesel(sql_type=Text)]
    pub currency_code: String,
    #[diesel(sql_type=BigInt)]
    pub effective_from: i64,
    #[diesel(sql_type=BigInt)]
    pub pricing_schema_version: i64,
    #[diesel(sql_type=Text)]
    pub pricing_payload: String,
    #[diesel(sql_type=Nullable<BigInt>)]
    pub schedule_id: Option<i64>,
    #[diesel(sql_type=Binary)]
    pub canonical_sha256: Vec<u8>,
    #[diesel(sql_type=Nullable<BigInt>)]
    pub cancelled_at: Option<i64>,
}
#[derive(QueryableByName)]
pub(super) struct ScheduleRow {
    #[diesel(sql_type=BigInt)]
    pub id: i64,
    #[diesel(sql_type=BigInt)]
    pub schedule_id: i64,
    #[diesel(sql_type=BigInt)]
    pub effective_from: i64,
    #[diesel(sql_type=Integer)]
    pub schema_version: i32,
    #[diesel(sql_type=Text)]
    pub schedule_payload: String,
    #[diesel(sql_type=Binary)]
    pub canonical_sha256: Vec<u8>,
    #[diesel(sql_type=BigInt)]
    pub created_at: i64,
    #[diesel(sql_type=Nullable<BigInt>)]
    pub cancelled_at: Option<i64>,
    #[diesel(sql_type=Nullable<Text>)]
    pub cancellation_reason: Option<String>,
}
#[derive(QueryableByName)]
pub(super) struct AdjustmentRow {
    #[diesel(sql_type=BigInt)]
    pub id: i64,
    #[diesel(sql_type=BigInt)]
    pub model_id: i64,
    #[diesel(sql_type=BigInt)]
    pub factor_ppm: i64,
    #[diesel(sql_type=BigInt)]
    pub starts_at: i64,
    #[diesel(sql_type=BigInt)]
    pub ends_at: i64,
    #[diesel(sql_type=Nullable<BigInt>)]
    pub stopped_at: Option<i64>,
}
#[derive(QueryableByName)]
pub(super) struct FxRow {
    #[diesel(sql_type=BigInt)]
    pub id: i64,
    #[diesel(sql_type=Text)]
    pub base_currency: String,
    #[diesel(sql_type=Text)]
    pub quote_currency: String,
    #[diesel(sql_type=BigInt)]
    pub rate_numerator: i64,
    #[diesel(sql_type=BigInt)]
    pub rate_denominator: i64,
    #[diesel(sql_type=BigInt)]
    pub effective_at: i64,
}
#[derive(QueryableByName)]
pub(super) struct PatchRow {
    #[diesel(sql_type=BigInt)]
    pub id: i64,
    #[diesel(sql_type=BigInt)]
    pub provider_id: i64,
    #[diesel(sql_type=Nullable<BigInt>)]
    pub model_id: Option<i64>,
    #[diesel(sql_type=Text)]
    pub request_contract: String,
    #[diesel(sql_type=Nullable<Text>)]
    pub suffix: Option<String>,
    #[diesel(sql_type=SmallInt)]
    pub rules_schema_version: i16,
    #[diesel(sql_type=Text)]
    pub rules_payload: String,
    #[diesel(sql_type=Binary)]
    pub payload_hash: Vec<u8>,
}
