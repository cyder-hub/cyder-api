//! Hash-checked V4→V5 conversion. No repricing, normalization of unit bases,
//! discard-by-format or phase-one reset policy is permitted at this boundary.
use super::source::{db, on_source};
use super::*;
use cyder_domain::{
    canonical::ContentDigest,
    cost::rate_card::{
        CurrencyCode,
        v2::{PriceBandV2, UnitPriceV2},
        v4::*,
        v5::*,
    },
    model::BillingScene,
};
use diesel::{
    QueryableByName, RunQueryDsl,
    sql_types::{BigInt, Binary, Nullable, Text},
};

pub(crate) fn convert_v4(
    card_id: i64,
    version_id: i64,
    scene: BillingScene,
    schema: i64,
    schedule_id: Option<i64>,
    canonical: &str,
    hash: &[u8],
) -> Result<ValidatedPricingPayloadV5> {
    let error = |code, field: &str| {
        PreparationError::new(code, "rate_card_version", Some(version_id), field).related(card_id)
    };
    let digest = ContentDigest::try_from_slice(hash)
        .map_err(|_| error(PreparationCode::InvalidDigest, "canonical_sha256"))?;
    let schema = u32::try_from(schema)
        .map_err(|_| error(PreparationCode::InvalidValue, "pricing_schema_version"))?;
    let old = ValidatedPricingPayloadV4::decode(scene, schema, schedule_id, canonical, digest)
        .map_err(|_| error(PreparationCode::InvalidDigest, "V4 payload/schema/digest"))?;
    let band = |b: &PriceBandV2, path: &str| -> Result<PriceBandV5> {
        let items = b
            .items
            .iter()
            .enumerate()
            .map(|(i, item)| {
                let expected = fixed_pricing_quantity(item.selector);
                let actual = match &item.unit_price {
                    UnitPriceV2::Flat {
                        pricing_quantity, ..
                    }
                    | UnitPriceV2::SpecTable {
                        pricing_quantity, ..
                    } => *pricing_quantity,
                };
                if actual != expected {
                    return Err(error(
                        PreparationCode::NonstandardBasis,
                        &format!("{path}.items[{i}].unit_price.pricing_quantity"),
                    ));
                }
                Ok(PriceItemV5 {
                    selector: item.selector,
                    charge_trigger: item.charge_trigger,
                    unit_price: match &item.unit_price {
                        UnitPriceV2::Flat { amount_picos, .. } => UnitPriceV5::Flat {
                            amount_picos: *amount_picos,
                        },
                        UnitPriceV2::SpecTable {
                            dimensions,
                            rows,
                            unmatched_spec_default_price,
                            ..
                        } => UnitPriceV5::SpecTable {
                            dimensions: *dimensions,
                            rows: rows.clone(),
                            unmatched_spec_default_price: *unmatched_spec_default_price,
                        },
                    },
                })
            })
            .collect::<Result<Vec<_>>>()?;
        Ok(PriceBandV5 {
            min_basis_quantity: b.min_basis_quantity,
            items,
        })
    };
    let profile = |p: &PriceProfileV4, path: &str| -> Result<PriceProfileV5> {
        Ok(PriceProfileV5 {
            tier_mode: match p.tier_mode {
                TierModeV4::None => TierModeV5::None,
                TierModeV4::InputTotalTokens => TierModeV5::InputTotalTokens,
            },
            base: band(&p.base, &format!("{path}.base"))?,
            tiers: p
                .tiers
                .iter()
                .enumerate()
                .map(|(i, b)| band(b, &format!("{path}.tiers[{i}]")))
                .collect::<Result<_>>()?,
        })
    };
    let payload = match (&old.payload().standard, &old.payload().scheduled) {
        (Some(p), None) => PricingPayloadV5 {
            standard: Some(profile(p, "standard")?),
            scheduled: None,
        },
        (None, Some(s)) => PricingPayloadV5 {
            standard: None,
            scheduled: Some(ScheduledPricingV5 {
                default_profile: profile(&s.default_profile, "scheduled.default_profile")?,
                alternate_profile: profile(&s.alternate_profile, "scheduled.alternate_profile")?,
            }),
        },
        _ => return Err(error(PreparationCode::InvalidValue, "V4 branch")),
    };
    ValidatedPricingPayloadV5::try_new(scene, schedule_id, payload)
        .map_err(|_| error(PreparationCode::InvalidValue, "V5 conversion"))
}

#[derive(QueryableByName)]
struct Card {
    #[diesel(sql_type=BigInt)]
    id: i64,
    #[diesel(sql_type=Text)]
    billing_scene: String,
    #[diesel(sql_type=Text)]
    currency_code: String,
    #[diesel(sql_type=Text)]
    name_key: String,
    #[diesel(sql_type=Text)]
    name: String,
    #[diesel(sql_type=Nullable<Text>)]
    description: Option<String>,
    #[diesel(sql_type=BigInt)]
    revision: i64,
    #[diesel(sql_type=Nullable<BigInt>)]
    archived_at: Option<i64>,
    #[diesel(sql_type=BigInt)]
    created_at: i64,
    #[diesel(sql_type=BigInt)]
    updated_at: i64,
}
#[derive(QueryableByName)]
struct Version {
    #[diesel(sql_type=BigInt)]
    id: i64,
    #[diesel(sql_type=BigInt)]
    rate_card_id: i64,
    #[diesel(sql_type=BigInt)]
    effective_from: i64,
    #[diesel(sql_type=BigInt)]
    pricing_schema_version: i64,
    #[diesel(sql_type=Text)]
    pricing_payload: String,
    #[diesel(sql_type=Nullable<BigInt>)]
    schedule_id: Option<i64>,
    #[diesel(sql_type=Binary)]
    canonical_sha256: Vec<u8>,
    #[diesel(sql_type=Nullable<BigInt>)]
    cancelled_at: Option<i64>,
    #[diesel(sql_type=Nullable<Text>)]
    cancellation_reason: Option<String>,
    #[diesel(sql_type=BigInt)]
    created_at: i64,
}
#[derive(QueryableByName)]
struct Id {
    #[diesel(sql_type=BigInt)]
    id: i64,
}

pub(crate) fn stage(
    source: &mut SourceConnection<'_>,
    now: i64,
    report: &mut PreparationSummary,
) -> Result {
    let max = cyder_domain::cost::rate_card::v4::MAX_PRICING_V4_PAYLOAD_BYTES;
    reject_oversize(source, "rate_card_version", "pricing_payload", max)?;
    reject_digest_length(source, "rate_card_version", "canonical_sha256")?;
    for (table, column, max) in [
        ("rate_card", "name", 480),
        ("rate_card", "name_key", 480),
        ("rate_card", "description", 1000),
        ("rate_card", "billing_scene", 64),
        ("rate_card", "currency_code", 3),
        ("rate_card_version", "cancellation_reason", 500),
    ] {
        reject_oversize(source, table, column, max)?;
    }
    source.execute("rate_card","CREATE TEMP TABLE phase2_keep_rate_card AS SELECT * FROM rate_card WHERE currency_code IN ('USD','CNY')")?;
    source.execute("rate_card_version","CREATE TEMP TABLE phase2_keep_rate_card_version AS SELECT * FROM rate_card_version WHERE 1=0")?;
    let mut cursor = 0;
    loop {
        let Some(card)=source.load::<Card>("rate_card","SELECT id,billing_scene,currency_code,name_key,name,description,revision,archived_at,created_at,updated_at FROM rate_card WHERE id>$1 ORDER BY id LIMIT 1",cursor)?.into_iter().next() else{break};
        cursor = card.id;
        let invalid = |field| {
            PreparationError::new(
                PreparationCode::InvalidValue,
                "rate_card",
                Some(card.id),
                field,
            )
        };
        let currency =
            CurrencyCode::parse(&card.currency_code).map_err(|_| invalid("currency_code"))?;
        if currency.as_str() != card.currency_code {
            return Err(invalid("noncanonical currency_code"));
        }
        let scene: BillingScene =
            serde_json::from_value(serde_json::Value::String(card.billing_scene))
                .map_err(|_| invalid("billing_scene"))?;
        let retained = matches!(currency.as_str(), "USD" | "CNY");
        if !retained {
            if let Some(binding)=source.load::<Id>("model_billing_profile_version","SELECT id FROM model_billing_profile_version WHERE rate_card_id=$1 ORDER BY id LIMIT 1",card.id)?.first() {
                return Err(PreparationError::new(PreparationCode::UnsupportedCurrencyReference,"model_billing_profile_version",Some(binding.id),"rate_card_id").related(card.id));
            }
            report.removed_unsupported_cards += 1;
        } else {
            RateCardRootV5 {
                id: card.id,
                name_key: card.name_key,
                name: card.name,
                description: card.description,
                scene,
                currency_code: currency,
                revision: card.revision,
                archived_at: card.archived_at,
                created_at: card.created_at,
                updated_at: card.updated_at,
            }
            .validate()
            .map_err(|_| invalid("root metadata"))?;
            report.retained_cards += 1;
        }
        if source.load::<Id>("rate_card_version",&format!("SELECT rate_card_id AS id FROM rate_card_version WHERE rate_card_id=$1 AND cancelled_at IS NULL AND effective_from>{now} GROUP BY rate_card_id HAVING COUNT(*)>1"),card.id)?.len()>0 {
            return Err(invalid("multiple future versions"));
        }
        let mut version_cursor = 0;
        loop {
            // Card/version IDs are validated SQL integers; only identifiers enter SQL.
            let sql = format!(
                "SELECT id,rate_card_id,effective_from,CAST(pricing_schema_version AS BIGINT) AS pricing_schema_version,pricing_payload,schedule_id,canonical_sha256,cancelled_at,cancellation_reason,created_at FROM rate_card_version WHERE rate_card_id={} AND id>$1 ORDER BY id LIMIT 1",
                card.id
            );
            let Some(v) = source
                .load::<Version>("rate_card_version", &sql, version_cursor)?
                .into_iter()
                .next()
            else {
                break;
            };
            version_cursor = v.id;
            let bad = |field| {
                PreparationError::new(
                    PreparationCode::InvalidValue,
                    "rate_card_version",
                    Some(v.id),
                    field,
                )
                .related(card.id)
            };
            safe_time(v.created_at, "rate_card_version", Some(v.id))?;
            safe_time(v.effective_from, "rate_card_version", Some(v.id))?;
            if v.rate_card_id != card.id
                || v.effective_from < v.created_at
                || v.cancelled_at.is_some() != v.cancellation_reason.is_some()
                || v.cancelled_at
                    .is_some_and(|at| at < v.created_at || at >= v.effective_from)
                || v.cancellation_reason.as_ref().is_some_and(|r| {
                    r.trim().is_empty() || r.len() > 500 || r.chars().any(char::is_control)
                })
            {
                return Err(bad("timeline/cancellation"));
            }
            let next = convert_v4(
                card.id,
                v.id,
                scene,
                v.pricing_schema_version,
                v.schedule_id,
                &v.pricing_payload,
                &v.canonical_sha256,
            )?;
            if !retained {
                continue;
            }
            on_source!(source,conn,{
                diesel::sql_query("INSERT INTO phase2_keep_rate_card_version(id,rate_card_id,effective_from,pricing_schema_version,pricing_payload,schedule_id,canonical_sha256,cancelled_at,cancellation_reason,created_at) VALUES($1,$2,$3,5,$4,$5,$6,$7,$8,$9)")
                .bind::<BigInt,_>(v.id).bind::<BigInt,_>(card.id).bind::<BigInt,_>(v.effective_from)
                .bind::<Text,_>(next.canonical()).bind::<Nullable<BigInt>,_>(v.schedule_id).bind::<Binary,_>(next.digest().as_bytes().as_slice())
                .bind::<Nullable<BigInt>,_>(v.cancelled_at).bind::<Nullable<Text>,_>(v.cancellation_reason).bind::<BigInt,_>(v.created_at).execute(*conn)
            }).map_err(|_|db("rate_card_version"))?;
            report.retained_price_versions += 1;
        }
    }
    Ok(())
}
pub(crate) fn reject_oversize(
    source: &mut SourceConnection<'_>,
    table: &'static str,
    column: &'static str,
    max: usize,
) -> Result {
    let sql = format!(
        "SELECT id FROM \"{table}\" WHERE {}>{max} ORDER BY id LIMIT 1",
        source.bytes(column)
    );
    if let Some(row) = source.query::<Id>(table, &sql)?.first() {
        return Err(PreparationError::new(
            PreparationCode::InvalidValue,
            table,
            Some(row.id),
            format!("{column} byte bound"),
        ));
    }
    Ok(())
}

pub(crate) fn reject_digest_length(
    source: &mut SourceConnection<'_>,
    table: &'static str,
    column: &'static str,
) -> Result {
    let sql = format!(
        "SELECT id FROM \"{table}\" WHERE {}<>32 ORDER BY id LIMIT 1",
        source.bytes(column)
    );
    if let Some(row) = source.query::<Id>(table, &sql)?.first() {
        return Err(PreparationError::new(
            PreparationCode::InvalidDigest,
            table,
            Some(row.id),
            column,
        ));
    }
    Ok(())
}
