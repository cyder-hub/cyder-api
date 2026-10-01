//! Frozen wallet pricing evidence for one persisted User-owned request.
//! Current Catalog, prices, FX and cost attribution are never consulted.
use super::*;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UserWalletPricingComponentV1 {
    pub component_ordinal: i64,
    pub scene: String,
    pub rating_status: String,
    pub currency: Option<String>,
    pub subtotal_before_picos: Option<i64>,
    pub subtotal_after_picos: Option<i64>,
    pub adjustment_factor_ppm: Option<i64>,
    pub settlement_status: Option<String>,
    pub settlement_source_currency: Option<String>,
    pub settlement_source_picos: Option<i64>,
    pub wallet_currency: Option<String>,
    pub converted_picos: Option<i64>,
    pub fx_numerator: Option<i64>,
    pub fx_denominator: Option<i64>,
    pub settlement_issue: Option<String>,
    pub lines: Vec<UserWalletPricingLineV1>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UserWalletPricingLineV1 {
    pub line_ordinal: i64,
    pub selector_kind: String,
    pub measure: Option<String>,
    pub direction: Option<String>,
    pub modality: Option<String>,
    pub cache_kind: Option<String>,
    pub purpose: Option<String>,
    pub quantity: i64,
    pub pricing_quantity: i64,
    pub unit_amount_picos: i64,
    pub amount_picos: i64,
}

#[derive(QueryableByName)]
struct Row {
    #[diesel(sql_type = BigInt)]
    component_ordinal: i64,
    #[diesel(sql_type = Text)]
    billing_mode: String,
    #[diesel(sql_type = Text)]
    scene: String,
    #[diesel(sql_type = Text)]
    rating_status: String,
    #[diesel(sql_type = Nullable<Text>)]
    currency: Option<String>,
    #[diesel(sql_type = Nullable<BigInt>)]
    subtotal_before_picos: Option<i64>,
    #[diesel(sql_type = Nullable<BigInt>)]
    subtotal_after_picos: Option<i64>,
    #[diesel(sql_type = Nullable<BigInt>)]
    adjustment_factor_ppm: Option<i64>,
    #[diesel(sql_type = Nullable<Text>)]
    settlement_status: Option<String>,
    #[diesel(sql_type = Nullable<Text>)]
    settlement_source_currency: Option<String>,
    #[diesel(sql_type = Nullable<BigInt>)]
    settlement_source_picos: Option<i64>,
    #[diesel(sql_type = Nullable<Text>)]
    wallet_currency: Option<String>,
    #[diesel(sql_type = Nullable<BigInt>)]
    converted_picos: Option<i64>,
    #[diesel(sql_type = Nullable<BigInt>)]
    fx_numerator: Option<i64>,
    #[diesel(sql_type = Nullable<BigInt>)]
    fx_denominator: Option<i64>,
    #[diesel(sql_type = Nullable<Text>)]
    settlement_issue: Option<String>,
    #[diesel(sql_type = Nullable<BigInt>)]
    line_ordinal: Option<i64>,
    #[diesel(sql_type = Nullable<Text>)]
    selector_kind: Option<String>,
    #[diesel(sql_type = Nullable<Text>)]
    measure: Option<String>,
    #[diesel(sql_type = Nullable<Text>)]
    direction: Option<String>,
    #[diesel(sql_type = Nullable<Text>)]
    modality: Option<String>,
    #[diesel(sql_type = Nullable<Text>)]
    cache_kind: Option<String>,
    #[diesel(sql_type = Nullable<Text>)]
    purpose: Option<String>,
    #[diesel(sql_type = Nullable<BigInt>)]
    quantity: Option<i64>,
    #[diesel(sql_type = Nullable<BigInt>)]
    pricing_quantity: Option<i64>,
    #[diesel(sql_type = Nullable<BigInt>)]
    unit_amount_picos: Option<i64>,
    #[diesel(sql_type = Nullable<BigInt>)]
    amount_picos: Option<i64>,
}

impl QueryV2Repository {
    pub async fn load_user_wallet_pricing_components(
        database: &DatabaseRuntime,
        user_id: i64,
        request_record_id: i64,
    ) -> Result<Vec<UserWalletPricingComponentV1>, PersistenceError> {
        if user_id <= 0 || request_record_id <= 0 {
            return Err(PersistenceError::ParamInvalid(Some(
                "invalid own wallet evidence query".into(),
            )));
        }
        database.run_db(DatabaseWorkload::Foreground, move |connection| Box::pin(async move {
            async_db_execute!(connection as conn, no_models, {
                let rows = diesel_async::RunQueryDsl::load::<Row>(diesel::sql_query(r#"
                    SELECT c.component_ordinal,c.billing_mode,c.billing_scene AS scene,c.status AS rating_status,
                        c.currency_code AS currency,c.known_subtotal_picos AS subtotal_before_picos,
                        c.adjusted_subtotal_picos AS subtotal_after_picos,c.adjustment_factor_ppm,
                        s.status AS settlement_status,sc.source_currency_code AS settlement_source_currency,
                        sc.source_amount_picos AS settlement_source_picos,sc.account_currency_code AS wallet_currency,
                        sc.converted_amount_picos AS converted_picos,sc.fx_numerator,sc.fx_denominator,
                        sc.issue_code AS settlement_issue,
                        l.line_ordinal,l.selector_kind,l.measure,l.direction,l.modality,l.cache_kind,l.purpose,
                        l.quantity,l.pricing_quantity,l.unit_amount_picos,l.amount_picos
                    FROM request_record r
                    JOIN cost_component c ON c.request_record_id=r.record_id
                    LEFT JOIN cost_line l ON l.request_record_id=c.request_record_id AND l.component_ordinal=c.component_ordinal
                    LEFT JOIN credit_settlement s ON s.request_record_id=c.request_record_id
                    LEFT JOIN credit_settlement_component sc ON sc.request_record_id=c.request_record_id AND sc.component_ordinal=c.component_ordinal
                    WHERE r.user_id=$1 AND r.record_id=$2
                    ORDER BY c.component_ordinal,l.line_ordinal
                "#).bind::<BigInt,_>(user_id).bind::<BigInt,_>(request_record_id), &mut **conn)
                    .await.map_err(PersistenceError::from)?;
                let mut components = BTreeMap::<i64,UserWalletPricingComponentV1>::new();
                for row in rows {
                    let policy = RetainedAccountingPolicy::from_storage(&row.billing_mode)
                        .map_err(|_| invalid_wallet_evidence())?;
                    if !policy.requires_wallet() { continue; }
                    let component = components.entry(row.component_ordinal).or_insert_with(|| UserWalletPricingComponentV1 {
                        component_ordinal: row.component_ordinal.clone(),
                        scene: row.scene.clone(),
                        rating_status: row.rating_status.clone(),
                        currency: row.currency.clone(),
                        subtotal_before_picos: row.subtotal_before_picos.clone(),
                        subtotal_after_picos: row.subtotal_after_picos.clone(),
                        adjustment_factor_ppm: row.adjustment_factor_ppm.clone(),
                        settlement_status: row.settlement_status.clone(),
                        settlement_source_currency: row.settlement_source_currency.clone(),
                        settlement_source_picos: row.settlement_source_picos.clone(),
                        wallet_currency: row.wallet_currency.clone(),
                        converted_picos: row.converted_picos.clone(),
                        fx_numerator: row.fx_numerator.clone(),
                        fx_denominator: row.fx_denominator.clone(),
                        settlement_issue: row.settlement_issue.clone(),
                        lines: Vec::new(),
                    });
                    if let Some(line_ordinal) = row.line_ordinal {
                        component.lines.push(UserWalletPricingLineV1 {
                            line_ordinal,
                            selector_kind: row.selector_kind.ok_or_else(invalid_wallet_evidence)?,
                            measure: row.measure,
                            direction: row.direction,
                            modality: row.modality,
                            cache_kind: row.cache_kind,
                            purpose: row.purpose,
                            quantity: row.quantity.ok_or_else(invalid_wallet_evidence)?,
                            pricing_quantity: row.pricing_quantity.ok_or_else(invalid_wallet_evidence)?,
                            unit_amount_picos: row.unit_amount_picos.ok_or_else(invalid_wallet_evidence)?,
                            amount_picos: row.amount_picos.ok_or_else(invalid_wallet_evidence)?,
                        });
                    }
                }
                Ok(components.into_values().collect())
            })
        })).await
    }
}

fn invalid_wallet_evidence() -> PersistenceError {
    PersistenceError::InternalServerError(Some("invalid retained wallet pricing evidence".into()))
}
