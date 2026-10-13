//! The original V3 USD algorithms, owned by an existing transaction.
//! Fingerprint order, FX visibility, rounding and missing states stay frozen.
use super::*;
use crate::terminal_v19::statement::Statement;
use diesel::{
    OptionalExtension, backend::DieselReserveSpecialization, deserialize::FromSql,
    serialize::ToSql, sql_types::HasSqlType,
};
pub(crate) async fn valuation<C>(
    conn: &mut C,
    request_record_id: i64,
    created_at: i64,
) -> Result<UsdWriteOutcome, PersistenceError>
where
    C: diesel_async::AsyncConnection + Send,
    C::Backend: 'static
        + DieselReserveSpecialization
        + HasSqlType<BigInt>
        + HasSqlType<Binary>
        + HasSqlType<Bool>
        + HasSqlType<Text>,
    i64: ToSql<BigInt, C::Backend> + FromSql<BigInt, C::Backend>,
    bool: FromSql<Bool, C::Backend>,
    str: ToSql<Text, C::Backend>,
    String: FromSql<Text, C::Backend>,
    Vec<u8>: ToSql<Binary, C::Backend> + FromSql<Binary, C::Backend>,
{
    let legacy = diesel_async::RunQueryDsl::get_result::<UsdVersionRow>(Statement::new("SELECT schema_version FROM cost_usd_fact WHERE request_record_id=$1 AND amount_kind='VALUATION'").bind::<BigInt,_>(request_record_id), &mut *conn).await.optional().map_err(PersistenceError::from)?;
    if matches!(legacy, Some(UsdVersionRow { schema_version: 2 })) {
        return Ok(UsdWriteOutcome::Existing);
    }
    let rows = diesel_async::RunQueryDsl::load::<UsdSourceRow>(Statement::new("SELECT f.pricing_at,f.input_fingerprint AS cost_input_fingerprint,f.canonical_sha256 AS cost_canonical_sha256,c.billing_mode,c.component_ordinal,c.currency_code AS source_currency_code,c.adjusted_subtotal_picos AS source_amount_picos FROM cost_component c JOIN cost_fact f ON f.request_record_id=c.request_record_id WHERE c.request_record_id=$1 ORDER BY c.component_ordinal").bind::<BigInt,_>(request_record_id), &mut *conn).await.map_err(PersistenceError::from)?;
    if rows.is_empty() {
        return Err(PersistenceError::NotFound(Some(
            "cost components for USD projection".into(),
        )));
    }
    let mut components = Vec::with_capacity(rows.len());
    let mut known_total = 0_i64;
    let mut known_count = 0_usize;
    let mut fingerprint = Sha256::new();
    fingerprint.update(b"CYDER_USD_V3\0VALUATION\0");
    fingerprint.update(request_record_id.to_be_bytes());
    for mut row in rows {
        fingerprint.update(row.billing_mode.as_bytes());
        if row.billing_mode == "FREE" {
            row.source_amount_picos = None;
        }
        fingerprint.update(&row.cost_input_fingerprint);
        fingerprint.update(&row.cost_canonical_sha256);
        fingerprint.update(row.component_ordinal.to_be_bytes());
        if let Some(value) = row.source_currency_code.as_deref() {
            fingerprint.update(value.as_bytes());
        }
        if let Some(value) = row.source_amount_picos {
            fingerprint.update(value.to_be_bytes());
        }
        let direct_usd = row.source_currency_code.as_deref() == Some("USD");
        let mut fx_rate_fact_id = None;
        let mut fx_numerator = None;
        let mut fx_denominator = None;
        let usd_amount_picos = if direct_usd {
            fx_numerator = Some(1);
            fx_denominator = Some(1);
            row.source_amount_picos
        } else if row.source_amount_picos == Some(0) && row.source_currency_code.is_some() {
            Some(0)
        } else if let (Some(currency), Some(amount)) =
            (row.source_currency_code.as_deref(), row.source_amount_picos)
        {
            let source =
                cyder_domain::cost::rate_card::CurrencyCode::parse(currency).map_err(|_| {
                    PersistenceError::DatabaseFatal(Some("invalid CostFact currency".into()))
                })?;
            match FxRateRepository::resolve_usd_ratio_in_transaction(conn, source, row.pricing_at)
                .await
            {
                Ok(Some((fact_id, ratio))) => {
                    fx_rate_fact_id = Some(fact_id);
                    fx_numerator = Some(ratio.numerator());
                    fx_denominator = Some(ratio.denominator());
                    Some(ratio.convert_picos(amount).map_err(|_| {
                        PersistenceError::InternalServerError(Some(
                            "USD projection conversion overflow".into(),
                        ))
                    })?)
                }
                Ok(None) => None,
                Err(error) => {
                    return Err(PersistenceError::InternalServerError(Some(format!(
                        "USD FX resolution failed: {error}"
                    ))));
                }
            }
        } else {
            None
        };
        fingerprint.update(row.pricing_at.to_be_bytes());
        if let Some(value) = fx_rate_fact_id {
            fingerprint.update(value.to_be_bytes());
        }
        if let Some(value) = fx_numerator {
            fingerprint.update(value.to_be_bytes());
        }
        if let Some(value) = fx_denominator {
            fingerprint.update(value.to_be_bytes());
        }
        if let Some(value) = usd_amount_picos {
            known_total = known_total.checked_add(value).ok_or_else(|| {
                PersistenceError::InternalServerError(Some("USD projection overflow".into()))
            })?;
            known_count += 1;
        }
        let missing_reason = if row.source_amount_picos.is_none() {
            Some("SOURCE_AMOUNT_UNKNOWN".to_string())
        } else if row.source_currency_code.is_none() {
            Some("SOURCE_CURRENCY_UNKNOWN".to_string())
        } else {
            usd_amount_picos
                .is_none()
                .then(|| "USD_FX_UNAVAILABLE".to_string())
        };
        components.push(UsdComponentInputV2 {
            component_ordinal: row.component_ordinal,
            source_currency_code: row.source_currency_code,
            source_amount_picos: row.source_amount_picos,
            fx_rate_fact_id,
            fx_numerator,
            fx_denominator,
            usd_amount_picos,
            missing_reason,
        });
    }
    let source_coverage = if known_count == components.len() {
        "COMPLETE"
    } else if known_count == 0 {
        "UNAVAILABLE"
    } else {
        "PARTIAL"
    }
    .to_string();
    let input_fingerprint = fingerprint.finalize().to_vec();
    let canonical_sha256 = Sha256::digest(&input_fingerprint).to_vec();
    persist_kind(
        conn,
        UsdProjectionInputV2 {
            request_record_id,
            source_coverage,
            usd_amount_picos: (known_count == components.len()).then_some(known_total),
            input_fingerprint,
            canonical_sha256,
            capture_source: "HOME_USAGE_SERVICE".into(),
            created_at,
            components,
        },
        "VALUATION",
        3,
    )
    .await
}

pub(crate) async fn wallet<C>(
    conn: &mut C,
    request_record_id: i64,
    created_at: i64,
) -> Result<Option<UsdWriteOutcome>, PersistenceError>
where
    C: diesel_async::AsyncConnection + Send,
    C::Backend: 'static
        + DieselReserveSpecialization
        + HasSqlType<BigInt>
        + HasSqlType<Binary>
        + HasSqlType<Bool>
        + HasSqlType<Text>,
    i64: ToSql<BigInt, C::Backend> + FromSql<BigInt, C::Backend>,
    bool: FromSql<Bool, C::Backend>,
    str: ToSql<Text, C::Backend>,
    String: FromSql<Text, C::Backend>,
    Vec<u8>: ToSql<Binary, C::Backend> + FromSql<Binary, C::Backend>,
{
    let header = diesel_async::RunQueryDsl::get_result::<WalletUsdHeaderRow>(
                    Statement::new("SELECT f.pricing_at,f.input_fingerprint AS cost_input_fingerprint,f.canonical_sha256 AS cost_canonical_sha256,s.schema_version AS settlement_schema_version,s.api_key_id AS settlement_api_key_id,s.credit_account_id AS settlement_credit_account_id,s.status AS settlement_status,s.account_currency_code,s.converted_amount_picos AS settled_amount_picos,s.unknown_exposure_added,s.failure_reason,s.created_at AS settlement_created_at,t.id AS debit_id,t.amount_picos AS debit_amount_picos,t.credit_account_id AS debit_credit_account_id,t.created_at AS debit_created_at,a.currency_code AS ledger_currency_code FROM credit_settlement s JOIN cost_fact f ON f.request_record_id=s.request_record_id LEFT JOIN credit_transaction t ON t.request_record_id=s.request_record_id AND t.kind='COST_DEBIT' LEFT JOIN credit_account a ON a.id=t.credit_account_id WHERE s.request_record_id=$1")
                        .bind::<BigInt,_>(request_record_id), &mut *conn).await.optional().map_err(PersistenceError::from)?;
    let rows = if header.is_some() {
        diesel_async::RunQueryDsl::load::<WalletUsdComponentRow>(Statement::new("SELECT component_ordinal,source_currency_code,source_amount_picos,fx_kind,fx_rate_fact_id,fx_numerator,fx_denominator,account_currency_code,converted_amount_picos,issue_code FROM credit_settlement_component WHERE request_record_id=$1 ORDER BY component_ordinal").bind::<BigInt,_>(request_record_id), &mut *conn).await.map_err(PersistenceError::from)?
    } else {
        Vec::new()
    };
    let Some(header) = header else {
        return Ok(None);
    };
    let actual_debit = match header.debit_amount_picos {
        Some(amount) if amount < 0 => amount
            .checked_neg()
            .ok_or_else(|| PersistenceError::DatabaseFatal(Some("wallet debit overflow".into())))?,
        Some(_) => {
            return Err(PersistenceError::DatabaseFatal(Some(
                "invalid wallet debit ledger delta".into(),
            )));
        }
        None if header.settlement_status == "SETTLED" && header.settled_amount_picos == Some(0) => {
            0
        }
        None => return Ok(None),
    };
    if header.settled_amount_picos != Some(actual_debit) {
        return Err(PersistenceError::DatabaseFatal(Some(
            "wallet debit differs from settlement".into(),
        )));
    }
    if header.debit_id.is_some()
        && header.debit_credit_account_id != header.settlement_credit_account_id
    {
        return Err(PersistenceError::DatabaseFatal(Some(
            "wallet debit account differs from settlement".into(),
        )));
    }
    let account_currency = header.account_currency_code.as_deref().ok_or_else(|| {
        PersistenceError::DatabaseFatal(Some("wallet debit lacks account currency".into()))
    })?;
    if let Some(ledger_currency) = header.ledger_currency_code.as_deref() {
        if ledger_currency != account_currency {
            return Err(PersistenceError::DatabaseFatal(Some(
                "wallet debit account currency mismatch".into(),
            )));
        }
    }
    let mut allocated = 0_i64;
    let mut components = Vec::new();
    let mut known_usd = 0_i64;
    let mut usd_known_count = 0_usize;
    let mut fingerprint = Sha256::new();
    fingerprint.update(b"CYDER_USD_V3\0WALLET_DEBIT\0");
    fingerprint.update(request_record_id.to_be_bytes());
    fingerprint.update(header.pricing_at.to_be_bytes());
    fingerprint.update(&header.cost_input_fingerprint);
    fingerprint.update(&header.cost_canonical_sha256);
    fingerprint.update(header.settlement_schema_version.to_be_bytes());
    fingerprint.update(header.settlement_api_key_id.to_be_bytes());
    hash_usd_optional_i64(&mut fingerprint, header.settlement_credit_account_id);
    hash_usd_optional_text(&mut fingerprint, Some(&header.settlement_status));
    fingerprint.update(header.settlement_created_at.to_be_bytes());
    hash_usd_optional_text(&mut fingerprint, Some(account_currency));
    hash_usd_optional_i64(&mut fingerprint, header.settled_amount_picos);
    fingerprint.update([u8::from(header.unknown_exposure_added)]);
    hash_usd_optional_text(&mut fingerprint, header.failure_reason.as_deref());
    fingerprint.update(actual_debit.to_be_bytes());
    hash_usd_optional_i64(&mut fingerprint, header.debit_id);
    hash_usd_optional_i64(&mut fingerprint, header.debit_amount_picos);
    hash_usd_optional_i64(&mut fingerprint, header.debit_credit_account_id);
    hash_usd_optional_i64(&mut fingerprint, header.debit_created_at);
    for row in rows {
        fingerprint.update(row.component_ordinal.to_be_bytes());
        hash_usd_optional_text(&mut fingerprint, row.source_currency_code.as_deref());
        hash_usd_optional_i64(&mut fingerprint, row.source_amount_picos);
        hash_usd_optional_text(&mut fingerprint, row.fx_kind.as_deref());
        hash_usd_optional_i64(&mut fingerprint, row.fx_rate_fact_id);
        hash_usd_optional_i64(&mut fingerprint, row.fx_numerator);
        hash_usd_optional_i64(&mut fingerprint, row.fx_denominator);
        hash_usd_optional_text(&mut fingerprint, row.account_currency_code.as_deref());
        hash_usd_optional_i64(&mut fingerprint, row.converted_amount_picos);
        hash_usd_optional_text(&mut fingerprint, row.issue_code.as_deref());
        let Some(amount) = row.converted_amount_picos else {
            continue;
        };
        if amount < 0 || row.account_currency_code.as_deref() != Some(account_currency) {
            return Err(PersistenceError::DatabaseFatal(Some(
                "invalid wallet settlement component".into(),
            )));
        }
        allocated = allocated.checked_add(amount).ok_or_else(|| {
            PersistenceError::DatabaseFatal(Some("wallet settlement allocation overflow".into()))
        })?;
        let mut fx_rate_fact_id = None;
        let mut fx_numerator = None;
        let mut fx_denominator = None;
        let usd_amount_picos = if account_currency == "USD" {
            fx_numerator = Some(1);
            fx_denominator = Some(1);
            Some(amount)
        } else if amount == 0 {
            Some(0)
        } else {
            let source = cyder_domain::cost::rate_card::CurrencyCode::parse(account_currency)
                .map_err(|_| {
                    PersistenceError::DatabaseFatal(Some("invalid wallet account currency".into()))
                })?;
            match FxRateRepository::resolve_usd_ratio_in_transaction(
                conn,
                source,
                header.pricing_at,
            )
            .await
            {
                Ok(Some((fact_id, ratio))) => {
                    fx_rate_fact_id = Some(fact_id);
                    fx_numerator = Some(ratio.numerator());
                    fx_denominator = Some(ratio.denominator());
                    Some(ratio.convert_picos(amount).map_err(|_| {
                        PersistenceError::InternalServerError(Some(
                            "wallet USD conversion overflow".into(),
                        ))
                    })?)
                }
                Ok(None) => None,
                Err(error) => {
                    return Err(PersistenceError::InternalServerError(Some(format!(
                        "wallet USD FX resolution failed: {error}"
                    ))));
                }
            }
        };
        fingerprint.update(fx_rate_fact_id.unwrap_or_default().to_be_bytes());
        fingerprint.update(fx_numerator.unwrap_or_default().to_be_bytes());
        fingerprint.update(fx_denominator.unwrap_or_default().to_be_bytes());
        if let Some(usd) = usd_amount_picos {
            known_usd = known_usd.checked_add(usd).ok_or_else(|| {
                PersistenceError::InternalServerError(Some("wallet USD sum overflow".into()))
            })?;
            usd_known_count += 1;
        }
        components.push(UsdComponentInputV2 {
            component_ordinal: row.component_ordinal,
            source_currency_code: Some(account_currency.to_owned()),
            source_amount_picos: Some(amount),
            fx_rate_fact_id,
            fx_numerator,
            fx_denominator,
            usd_amount_picos,
            missing_reason: usd_amount_picos
                .is_none()
                .then(|| "USD_FX_UNAVAILABLE".into()),
        });
    }
    if allocated != actual_debit {
        return Err(PersistenceError::DatabaseFatal(Some(
            "wallet debit component sum mismatch".into(),
        )));
    }
    let source_coverage = if usd_known_count == components.len() {
        "COMPLETE"
    } else if usd_known_count == 0 {
        "UNAVAILABLE"
    } else {
        "PARTIAL"
    };
    let input_fingerprint = fingerprint.finalize().to_vec();
    let canonical_sha256 = Sha256::digest(&input_fingerprint).to_vec();
    let outcome = persist_kind(
        conn,
        UsdProjectionInputV2 {
            request_record_id,
            source_coverage: source_coverage.into(),
            usd_amount_picos: (usd_known_count == components.len()).then_some(known_usd),
            input_fingerprint,
            canonical_sha256,
            capture_source: "HOME_USAGE_SERVICE".into(),
            created_at,
            components,
        },
        "WALLET_DEBIT",
        3,
    )
    .await?;
    Ok(Some(outcome))
}

pub(crate) async fn persist_kind<C>(
    conn: &mut C,
    input: UsdProjectionInputV2,
    amount_kind: &'static str,
    schema_version: i64,
) -> Result<UsdWriteOutcome, PersistenceError>
where
    C: diesel_async::AsyncConnection + Send,
    C::Backend: 'static
        + DieselReserveSpecialization
        + HasSqlType<BigInt>
        + HasSqlType<Binary>
        + HasSqlType<Bool>
        + HasSqlType<Text>,
    i64: ToSql<BigInt, C::Backend> + FromSql<BigInt, C::Backend>,
    bool: FromSql<Bool, C::Backend>,
    str: ToSql<Text, C::Backend>,
    String: FromSql<Text, C::Backend>,
    Vec<u8>: ToSql<Binary, C::Backend> + FromSql<Binary, C::Backend>,
{
    if input.request_record_id <= 0
        || input
            .components
            .iter()
            .any(|item| item.component_ordinal < 0)
    {
        return Err(PersistenceError::ParamInvalid(Some(
            "invalid USD projection".into(),
        )));
    }
    let existing = diesel_async::RunQueryDsl::get_result::<FingerprintRow>(Statement::new("SELECT input_fingerprint FROM cost_usd_fact WHERE request_record_id=$1 AND amount_kind=$2").bind::<BigInt,_>(input.request_record_id).bind::<Text,_>(amount_kind), &mut *conn).await.optional().map_err(PersistenceError::from)?;
    if let Some(existing) = existing {
        return if existing.input_fingerprint == input.input_fingerprint {
            Ok(UsdWriteOutcome::Existing)
        } else {
            Err(PersistenceError::DatabaseDup(Some(
                "USD projection fingerprint conflict".into(),
            )))
        };
    }
    let inserted = diesel_async::RunQueryDsl::execute(Statement::new("INSERT INTO cost_usd_fact(request_record_id,schema_version,source_coverage,usd_amount_picos,input_fingerprint,canonical_sha256,capture_source,created_at,amount_kind) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9) ON CONFLICT(request_record_id,amount_kind) DO NOTHING").bind::<BigInt,_>(input.request_record_id).bind::<BigInt,_>(schema_version).bind::<Text,_>(&input.source_coverage).bind::<Nullable<BigInt>,_>(input.usd_amount_picos).bind::<Binary,_>(input.input_fingerprint.clone()).bind::<Binary,_>(input.canonical_sha256).bind::<Text,_>(&input.capture_source).bind::<BigInt,_>(input.created_at).bind::<Text,_>(amount_kind), &mut *conn).await.map_err(PersistenceError::from)?;
    if inserted == 0 {
        let existing = diesel_async::RunQueryDsl::get_result::<FingerprintRow>(Statement::new("SELECT input_fingerprint FROM cost_usd_fact WHERE request_record_id=$1 AND amount_kind=$2").bind::<BigInt,_>(input.request_record_id).bind::<Text,_>(amount_kind), &mut *conn).await.map_err(PersistenceError::from)?;
        return if existing.input_fingerprint == input.input_fingerprint {
            Ok(UsdWriteOutcome::Existing)
        } else {
            Err(PersistenceError::DatabaseDup(Some(
                "USD projection fingerprint conflict".into(),
            )))
        };
    }
    for item in input.components {
        diesel_async::RunQueryDsl::execute(Statement::new("INSERT INTO cost_usd_component(request_record_id,component_ordinal,source_currency_code,source_amount_picos,fx_rate_fact_id,fx_numerator,fx_denominator,usd_amount_picos,missing_reason,amount_kind) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10)").bind::<BigInt,_>(input.request_record_id).bind::<BigInt,_>(item.component_ordinal).bind::<Nullable<Text>,_>(item.source_currency_code).bind::<Nullable<BigInt>,_>(item.source_amount_picos).bind::<Nullable<BigInt>,_>(item.fx_rate_fact_id).bind::<Nullable<BigInt>,_>(item.fx_numerator).bind::<Nullable<BigInt>,_>(item.fx_denominator).bind::<Nullable<BigInt>,_>(item.usd_amount_picos).bind::<Nullable<Text>,_>(item.missing_reason).bind::<Text,_>(amount_kind), &mut *conn).await.map_err(PersistenceError::from)?;
    }
    Ok(UsdWriteOutcome::Inserted)
}
