//! Legacy price/calendar reconstruction exists only at the migration boundary.
use super::{
    super::MigrationBootstrapResult,
    source::{SourceConnection, on_source},
};
use cyder_domain::{
    canonical::ContentDigest,
    cost::{
        pricing_schedule::*,
        rate_card::{v2::*, v3::*, v4::*},
    },
    model::BillingScene,
    usage::v2::{TOKEN_INPUT_TOTAL, UsageObservationScope, UsageQuantityKey},
};
use diesel::{
    QueryableByName, RunQueryDsl,
    connection::SimpleConnection,
    sql_types::{BigInt, Binary, Nullable, Text},
};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum DiscardReason {
    LegacyV2,
    UnsupportedTierBasis,
}
impl DiscardReason {
    fn as_str(self) -> &'static str {
        match self {
            Self::LegacyV2 => "LEGACY_V2",
            Self::UnsupportedTierBasis => "UNSUPPORTED_TIER_BASIS",
        }
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PriceConversion {
    Retained(ValidatedPricingPayloadV4),
    Discarded(DiscardReason),
}

#[derive(Debug, PartialEq, Eq)]
enum FormatPolicy {
    DiscardV2,
    ReconstructV3,
}
fn format_policy(schema_version: i64) -> MigrationBootstrapResult<FormatPolicy> {
    match schema_version {
        2 => Ok(FormatPolicy::DiscardV2),
        3 => Ok(FormatPolicy::ReconstructV3),
        _ => Err(inconsistent("unknown pricing format")),
    }
}

fn inconsistent(context: &'static str) -> Box<dyn std::error::Error + Send + Sync> {
    std::io::Error::other(format!("phase1 conversion: {context}")).into()
}

/// Hash validation precedes semantic classification, including discarded V3 branches.
pub fn convert_v3(
    scene: BillingScene,
    canonical: &str,
    digest: ContentDigest,
) -> MigrationBootstrapResult<PriceConversion> {
    let old = ValidatedPricingPayloadV3::decode(scene, canonical, digest)
        .map_err(|_| inconsistent("invalid V3 content or digest"))?;
    let profile = |p: &PriceProfileV2| -> Option<PriceProfileV4> {
        let tier_mode = match (p.tier_basis, p.tiers.is_empty()) {
            (None, true) => TierModeV4::None,
            (Some(key), false) if key == TOKEN_INPUT_TOTAL => TierModeV4::InputTotalTokens,
            _ => return None,
        };
        Some(PriceProfileV4 {
            tier_mode,
            base: p.base.clone(),
            tiers: p.tiers.clone(),
        })
    };
    let payload = match (&old.payload().standard, &old.payload().scheduled) {
        (Some(p), None) => match profile(p) {
            Some(p) => PricingPayloadV4 {
                standard: Some(p),
                scheduled: None,
            },
            None => {
                return Ok(PriceConversion::Discarded(
                    DiscardReason::UnsupportedTierBasis,
                ));
            }
        },
        (None, Some(s)) => match (profile(&s.default_profile), profile(&s.alternate_profile)) {
            (Some(default_profile), Some(alternate_profile)) => PricingPayloadV4 {
                standard: None,
                scheduled: Some(ScheduledPricingV4 {
                    default_profile,
                    alternate_profile,
                }),
            },
            _ => {
                return Ok(PriceConversion::Discarded(
                    DiscardReason::UnsupportedTierBasis,
                ));
            }
        },
        _ => return Err(inconsistent("invalid V3 branch shape")),
    };
    Ok(PriceConversion::Retained(
        ValidatedPricingPayloadV4::try_new(scene, old.schedule_id(), payload)
            .map_err(|_| inconsistent("V3 to V4 conversion failed"))?,
    ))
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct ConversionSummary {
    pub retained_schedule_versions: u64,
    pub retained_price_versions: u64,
    pub discarded_v2_versions: u64,
    pub discarded_special_versions: u64,
    pub retained_rate_cards: u64,
    pub discarded_empty_rate_cards: u64,
    pub retained_cards_without_effective_price: u64,
}

#[derive(QueryableByName)]
struct RootRow {
    #[diesel(sql_type=BigInt)]
    id: i64,
    #[diesel(sql_type=Text)]
    billing_scene: String,
}
#[derive(QueryableByName)]
struct IdRow {
    #[diesel(sql_type=BigInt)]
    id: i64,
}

/// Caller owns the surrounding transaction, including all staging and migration registration.
pub(crate) fn prepare(
    source: &mut SourceConnection<'_>,
    now_ms: i64,
) -> MigrationBootstrapResult<ConversionSummary> {
    if now_ms < 0 {
        return Err(inconsistent("invalid migration time"));
    }
    let blob = if matches!(source, SourceConnection::Postgres(_)) {
        "BYTEA"
    } else {
        "BLOB"
    };
    on_source!(source, conn, {
        conn.batch_execute("CREATE TEMP TABLE phase1_schedule_version(id BIGINT PRIMARY KEY,schedule_id BIGINT NOT NULL,effective_from BIGINT NOT NULL,schema_version INTEGER NOT NULL,schedule_payload TEXT NOT NULL,canonical_sha256 BLOB NOT NULL,cancelled_at BIGINT,cancellation_reason TEXT,created_at BIGINT NOT NULL); CREATE TEMP TABLE phase1_rate_version(id BIGINT PRIMARY KEY,rate_card_id BIGINT NOT NULL,effective_from BIGINT NOT NULL,pricing_schema_version INTEGER NOT NULL,pricing_payload TEXT NOT NULL,schedule_id BIGINT,canonical_sha256 BLOB NOT NULL,cancelled_at BIGINT,cancellation_reason TEXT,created_at BIGINT NOT NULL); CREATE TEMP TABLE phase1_rate_version_report(id BIGINT PRIMARY KEY,rate_card_id BIGINT NOT NULL,action TEXT NOT NULL,reason TEXT); CREATE TEMP TABLE phase1_rate_card_report(id BIGINT PRIMARY KEY,action TEXT NOT NULL,has_effective_price BOOLEAN NOT NULL);".replace("BLOB",blob).as_str())
    })?;
    let mut report = ConversionSummary::default();
    if !source.load::<IdRow>("SELECT v.id FROM rate_card_version v WHERE NOT EXISTS (SELECT 1 FROM rate_card r WHERE r.id=v.rate_card_id) AND v.id>$1 LIMIT 1",0)?.is_empty() {return Err(inconsistent("orphan rate card version"));}
    let mut cursor = 0;
    loop {
        let versions=source.load::<ScheduleVersionRow>("SELECT id,schedule_id,version_no,effective_from,timezone,canonical_sha256,cancelled_at,cancellation_reason,created_at FROM pricing_schedule_version WHERE id>$1 ORDER BY id LIMIT 1",cursor)?;
        let Some(row) = versions.into_iter().next() else {
            break;
        };
        cursor = row.id;
        let payload = reconstruct_schedule(source, &row)?;
        on_source!(source, conn, {
            diesel::sql_query(
                "INSERT INTO phase1_schedule_version VALUES($1,$2,$3,1,$4,$5,$6,$7,$8)",
            )
            .bind::<BigInt, _>(row.id)
            .bind::<BigInt, _>(row.schedule_id)
            .bind::<BigInt, _>(row.effective_from)
            .bind::<Text, _>(payload.canonical())
            .bind::<Binary, _>(payload.digest().as_bytes().as_slice())
            .bind::<Nullable<BigInt>, _>(row.cancelled_at)
            .bind::<Nullable<Text>, _>(row.cancellation_reason.as_deref())
            .bind::<BigInt, _>(row.created_at)
            .execute(*conn)
        })?;
        report.retained_schedule_versions += 1;
    }
    cursor = 0;
    loop {
        let roots = source.load::<RootRow>(
            "SELECT id,billing_scene FROM rate_card WHERE id>$1 ORDER BY id LIMIT 1",
            cursor,
        )?;
        let Some(root) = roots.into_iter().next() else {
            break;
        };
        cursor = root.id;
        let scene = parse::<BillingScene>(&root.billing_scene)?;
        let mut version_cursor = 0;
        let mut kept = false;
        let mut effective = false;
        loop {
            let versions = on_source!(source, conn, {
                diesel::sql_query("SELECT id,rate_card_id,version_no,effective_from,pricing_schema_version,canonical_sha256,cancelled_at,cancellation_reason,created_at FROM rate_card_version WHERE rate_card_id=$1 AND id>$2 ORDER BY id LIMIT 1").bind::<BigInt,_>(root.id).bind::<BigInt,_>(version_cursor).load::<RateVersionRow>(*conn)
            })?;
            let Some(row) = versions.into_iter().next() else {
                break;
            };
            version_cursor = row.id;
            if row.id <= 0
                || row.version_no <= 0
                || row.created_at < 0
                || row.effective_from < 0
                || row.cancelled_at.is_some() != row.cancellation_reason.is_some()
                || row
                    .cancelled_at
                    .is_some_and(|t| t < row.created_at || t >= row.effective_from)
                || row.cancellation_reason.as_ref().is_some_and(|r| {
                    r.trim().is_empty() || r.len() > 500 || r.chars().any(char::is_control)
                })
            {
                return Err(inconsistent("invalid price metadata"));
            }
            let converted = match format_policy(row.pricing_schema_version)? {
                FormatPolicy::DiscardV2 => PriceConversion::Discarded(DiscardReason::LegacyV2),
                FormatPolicy::ReconstructV3 => {
                    let old = reconstruct_price(source, &row, scene)?;
                    convert_v3(scene, old.canonical(), old.digest())?
                }
            };
            let reason = match converted {
                PriceConversion::Retained(pricing) => {
                    kept = true;
                    effective |= row.cancelled_at.is_none() && row.effective_from <= now_ms;
                    on_source!(source, conn, {
                        diesel::sql_query(
                            "INSERT INTO phase1_rate_version VALUES($1,$2,$3,4,$4,$5,$6,$7,$8,$9)",
                        )
                        .bind::<BigInt, _>(row.id)
                        .bind::<BigInt, _>(row.rate_card_id)
                        .bind::<BigInt, _>(row.effective_from)
                        .bind::<Text, _>(pricing.canonical())
                        .bind::<Nullable<BigInt>, _>(pricing.schedule_id())
                        .bind::<Binary, _>(pricing.digest().as_bytes().as_slice())
                        .bind::<Nullable<BigInt>, _>(row.cancelled_at)
                        .bind::<Nullable<Text>, _>(row.cancellation_reason.as_deref())
                        .bind::<BigInt, _>(row.created_at)
                        .execute(*conn)
                    })?;
                    report.retained_price_versions += 1;
                    None
                }
                PriceConversion::Discarded(reason) => {
                    match reason {
                        DiscardReason::LegacyV2 => report.discarded_v2_versions += 1,
                        DiscardReason::UnsupportedTierBasis => {
                            report.discarded_special_versions += 1
                        }
                    };
                    Some(reason.as_str())
                }
            };
            on_source!(source, conn, {
                diesel::sql_query("INSERT INTO phase1_rate_version_report VALUES($1,$2,$3,$4)")
                    .bind::<BigInt, _>(row.id)
                    .bind::<BigInt, _>(root.id)
                    .bind::<Text, _>(if reason.is_none() {
                        "RETAINED"
                    } else {
                        "DISCARDED"
                    })
                    .bind::<Nullable<Text>, _>(reason)
                    .execute(*conn)
            })?;
        }
        if kept {
            report.retained_rate_cards += 1;
            if !effective {
                report.retained_cards_without_effective_price += 1;
            }
        } else {
            report.discarded_empty_rate_cards += 1;
        }
        on_source!(source, conn, {
            diesel::sql_query("INSERT INTO phase1_rate_card_report VALUES($1,$2,$3)")
                .bind::<BigInt, _>(root.id)
                .bind::<Text, _>(if kept { "RETAINED" } else { "DISCARDED" })
                .bind::<diesel::sql_types::Bool, _>(effective)
                .execute(*conn)
        })?;
    }
    Ok(report)
}

#[cfg(test)]
#[path = "convert_tests.rs"]
mod phase1_conversion;

fn parse<T: for<'de> Deserialize<'de>>(value: &str) -> MigrationBootstrapResult<T> {
    serde_json::from_value(serde_json::Value::String(value.into()))
        .map_err(|_| inconsistent("unknown closed enum value"))
}

fn reconstruct_schedule(
    source: &mut SourceConnection<'_>,
    row: &ScheduleVersionRow,
) -> MigrationBootstrapResult<ValidatedPricingScheduleV1> {
    if source
        .load::<IdRow>(
            "SELECT id FROM pricing_schedule WHERE id=$1",
            row.schedule_id,
        )?
        .len()
        != 1
    {
        return Err(inconsistent("orphan schedule version"));
    }
    let rules=source.load::<RuleRow>("SELECT rule_key,name,day_kind FROM pricing_schedule_rule WHERE schedule_version_id=$1 ORDER BY rule_key LIMIT 65",row.id)?;
    let intervals=source.load::<IntervalRow>("SELECT rule_key,start_minute,end_minute FROM pricing_schedule_interval WHERE schedule_version_id=$1 ORDER BY rule_key,start_minute,end_minute LIMIT 65",row.id)?;
    let includes=source.load::<IncludeRow>("SELECT date,rule_key FROM pricing_schedule_include_date WHERE schedule_version_id=$1 ORDER BY date LIMIT 4097",row.id)?;
    let excludes=source.load::<DateRow>("SELECT date FROM pricing_schedule_exclude_date WHERE schedule_version_id=$1 ORDER BY date LIMIT 4097",row.id)?;
    let mut count = 0;
    let rules = rules
        .into_iter()
        .map(|rule| {
            let selected = intervals
                .iter()
                .filter(|i| i.rule_key == rule.rule_key)
                .map(|i| {
                    Ok(MinuteIntervalV1 {
                        start_minute: u16::try_from(i.start_minute)
                            .map_err(|_| inconsistent("invalid schedule minute"))?,
                        end_minute: u16::try_from(i.end_minute)
                            .map_err(|_| inconsistent("invalid schedule minute"))?,
                    })
                })
                .collect::<MigrationBootstrapResult<Vec<_>>>()?;
            count += selected.len();
            Ok(BaseRuleV1 {
                rule_key: rule.rule_key,
                name: rule.name,
                day_kind: parse(&rule.day_kind)?,
                intervals: selected,
            })
        })
        .collect::<MigrationBootstrapResult<Vec<_>>>()?;
    if count != intervals.len() {
        return Err(inconsistent("orphan schedule interval"));
    }
    let validated = ValidatedPricingScheduleV1::try_new(PricingSchedulePayloadV1 {
        timezone: row.timezone.clone(),
        rules,
        include_dates: includes
            .into_iter()
            .map(|i| IncludedDateV1 {
                date: i.date,
                rule_key: i.rule_key,
            })
            .collect(),
        exclude_dates: excludes.into_iter().map(|i| i.date).collect(),
    })
    .map_err(|_| inconsistent("invalid schedule content"))?;
    if validated.digest().as_bytes().as_slice() != row.canonical_sha256 {
        return Err(inconsistent("schedule hash mismatch"));
    }
    if row.version_no <= 0 {
        return Err(inconsistent("invalid schedule publication counter"));
    }
    cyder_domain::cost::pricing_schedule::v2::PricingScheduleVersionV2 {
        id: row.id,
        schedule_id: row.schedule_id,
        effective_from: row.effective_from,
        created_at: row.created_at,
        cancelled_at: row.cancelled_at,
        cancellation_reason: row.cancellation_reason.clone(),
        schema_version: 1,
        canonical_payload: validated.canonical().into(),
        payload_digest: validated.digest(),
    }
    .validated_payload()
    .map_err(|_| inconsistent("invalid schedule metadata"))?;
    Ok(validated)
}

fn reconstruct_price(
    source: &mut SourceConnection<'_>,
    row: &RateVersionRow,
    scene: BillingScene,
) -> MigrationBootstrapResult<ValidatedPricingPayloadV3> {
    #[derive(QueryableByName)]
    struct SpecBudget {
        #[diesel(sql_type=BigInt)]
        rows: i64,
        #[diesel(sql_type=BigInt)]
        bytes: i64,
    }
    let bytes = source.bytes_expression("s.spec_key");
    let budget=source.load::<SpecBudget>(&format!("SELECT COUNT(*) AS rows,COALESCE(SUM({bytes}),0) AS bytes FROM rate_image_spec_price s JOIN rate_price_item i ON i.id=s.price_item_id JOIN rate_price_band b ON b.id=i.price_band_id JOIN rate_price_profile p ON p.id=b.price_profile_id WHERE p.rate_card_version_id=$1"),row.id)?;
    if budget.len() != 1 || budget[0].rows > 512 || budget[0].bytes > 3 * 1024 * 1024 {
        return Err(inconsistent("source spec payload exceeds limits"));
    }
    let profiles=source.load::<PriceProfileRow>("SELECT id,profile_kind,timezone,tier_measure,tier_direction,tier_modality,tier_cache,tier_purpose FROM rate_price_profile WHERE rate_card_version_id=$1 ORDER BY profile_kind LIMIT 4",row.id)?;
    let mut standard = None;
    let mut default = None;
    let mut alternate = None;
    for profile in profiles {
        if profile.timezone.is_some() {
            return Err(inconsistent("V3 contains legacy timezone"));
        }
        if !source
            .load::<IdRow>(
                "SELECT ordinal AS id FROM rate_schedule_window WHERE price_profile_id=$1 LIMIT 1",
                profile.id,
            )?
            .is_empty()
        {
            return Err(inconsistent("V3 contains legacy windows"));
        }
        let value = reconstruct_profile(source, &profile)?;
        match profile.profile_kind.as_str() {
            "STANDARD" if standard.is_none() => standard = Some(value),
            "PERIODIC_DEFAULT" if default.is_none() => default = Some(value),
            "PERIODIC_ALTERNATE" if alternate.is_none() => alternate = Some(value),
            _ => return Err(inconsistent("invalid price profile ownership")),
        }
    }
    #[derive(QueryableByName)]
    struct RefRow {
        #[diesel(sql_type=BigInt)]
        schedule_id: i64,
        #[diesel(sql_type=BigInt)]
        rate_card_id: i64,
    }
    let refs=source.load::<RefRow>("SELECT schedule_id,rate_card_id FROM rate_card_schedule_ref WHERE rate_card_version_id=$1 ORDER BY schedule_id LIMIT 2",row.id)?;
    let scheduled = match (default, alternate, refs.as_slice()) {
        (Some(default_profile), Some(alternate_profile), [id]) => {
            if id.rate_card_id != row.rate_card_id
                || source
                    .load::<IdRow>(
                        "SELECT id FROM pricing_schedule WHERE id=$1",
                        id.schedule_id,
                    )?
                    .len()
                    != 1
            {
                return Err(inconsistent("invalid schedule reference"));
            }
            Some(ScheduledPricingV3 {
                default_profile,
                alternate_profile,
                schedule_id: id.schedule_id,
            })
        }
        (None, None, []) => None,
        _ => return Err(inconsistent("invalid V3 schedule binding")),
    };
    let old = ValidatedPricingPayloadV3::try_new(
        scene,
        PricingPayloadV3 {
            standard,
            scheduled,
        },
    )
    .map_err(|_| inconsistent("invalid V3 content"))?;
    if old.digest().as_bytes().as_slice() != row.canonical_sha256 {
        return Err(inconsistent("V3 hash mismatch"));
    }
    Ok(old)
}

fn reconstruct_profile(
    source: &mut SourceConnection<'_>,
    row: &PriceProfileRow,
) -> MigrationBootstrapResult<PriceProfileV2> {
    let tier_basis = match (
        row.tier_measure.as_deref(),
        row.tier_direction.as_deref(),
        row.tier_modality.as_deref(),
        row.tier_cache.as_deref(),
        row.tier_purpose.as_deref(),
    ) {
        (None, None, None, None, None) => None,
        (Some(measure), Some(direction), Some(modality), Some(cache), Some(purpose)) => {
            Some(UsageQuantityKey {
                measure: parse(measure)?,
                direction: parse(direction)?,
                modality: parse(modality)?,
                cache: parse(cache)?,
                purpose: parse(purpose)?,
                scope: UsageObservationScope::Component,
            })
        }
        _ => return Err(inconsistent("partial tier basis")),
    };
    let rows=source.load::<PriceBandRow>("SELECT id,ordinal,min_basis_quantity FROM rate_price_band WHERE price_profile_id=$1 ORDER BY ordinal LIMIT 34",row.id)?;
    if rows.is_empty() || rows.len() > 33 {
        return Err(inconsistent("invalid price band count"));
    }
    let mut bands = Vec::new();
    for (ordinal, band) in rows.into_iter().enumerate() {
        if band.ordinal != ordinal as i64 {
            return Err(inconsistent("noncontiguous price bands"));
        }
        bands.push(reconstruct_band(source, band)?);
    }
    let base = bands.remove(0);
    Ok(PriceProfileV2 {
        tier_basis,
        base,
        tiers: bands,
    })
}
fn reconstruct_band(
    source: &mut SourceConnection<'_>,
    row: PriceBandRow,
) -> MigrationBootstrapResult<PriceBandV2> {
    let rows=source.load::<PriceItemRow>("SELECT id,ordinal,selector_kind,measure,direction,modality,cache_kind,purpose,accounting_scope,unit_price_kind,amount_picos,pricing_quantity,charge_trigger,dimension_mask,unmatched_spec_default_picos FROM rate_price_item WHERE price_band_id=$1 ORDER BY ordinal LIMIT 33",row.id)?;
    if rows.is_empty() || rows.len() > 32 {
        return Err(inconsistent("invalid price item count"));
    }
    let mut items = Vec::new();
    for (ordinal, row) in rows.into_iter().enumerate() {
        if row.ordinal != ordinal as i64 {
            return Err(inconsistent("noncontiguous price items"));
        }
        let key = match (
            row.measure.as_deref(),
            row.direction.as_deref(),
            row.modality.as_deref(),
            row.cache_kind.as_deref(),
            row.purpose.as_deref(),
            row.accounting_scope.as_deref(),
        ) {
            (None, None, None, None, None, None) => None,
            (
                Some(measure),
                Some(direction),
                Some(modality),
                Some(cache),
                Some(purpose),
                Some(scope),
            ) => Some(UsageQuantityKey {
                measure: parse(measure)?,
                direction: parse(direction)?,
                modality: parse(modality)?,
                cache: parse(cache)?,
                purpose: parse(purpose)?,
                scope: parse(scope)?,
            }),
            _ => return Err(inconsistent("partial price selector")),
        };
        let selector = match (row.selector_kind.as_str(), key) {
            ("REQUEST_COUNT", None) => PriceSelectorV2::RequestCount,
            ("USAGE", Some(key)) => PriceSelectorV2::Usage { key },
            _ => return Err(inconsistent("invalid price selector")),
        };
        let unit_price = match row.unit_price_kind.as_str() {
            "FLAT" if row.dimension_mask == 0 && row.unmatched_spec_default_picos.is_none() => {
                UnitPriceV2::Flat {
                    amount_picos: row
                        .amount_picos
                        .ok_or_else(|| inconsistent("missing flat price"))?,
                    pricing_quantity: row.pricing_quantity,
                }
            }
            "SPEC_TABLE" if row.amount_picos.is_none() && (1..=7).contains(&row.dimension_mask) => {
                let specs=source.load::<SpecPriceRow>("SELECT ordinal,spec_key,amount_picos FROM rate_image_spec_price WHERE price_item_id=$1 ORDER BY ordinal LIMIT 129",row.id)?;
                if specs.len() > 128 {
                    return Err(inconsistent("too many image spec prices"));
                }
                let rows = specs
                    .into_iter()
                    .enumerate()
                    .map(|(ordinal, spec)| {
                        if spec.ordinal != ordinal as i64 || spec.spec_key.len() > 3 * 1024 * 1024 {
                            return Err(inconsistent("invalid image spec row"));
                        }
                        Ok(ImageSpecPriceRowV2 {
                            spec: serde_json::from_str(&spec.spec_key)
                                .map_err(|_| inconsistent("invalid image spec key"))?,
                            amount_picos: spec.amount_picos,
                        })
                    })
                    .collect::<MigrationBootstrapResult<Vec<_>>>()?;
                UnitPriceV2::SpecTable {
                    pricing_quantity: row.pricing_quantity,
                    dimensions: ImageSpecDimensionsV2 {
                        pixel_size: row.dimension_mask & 1 != 0,
                        resolution_tier: row.dimension_mask & 2 != 0,
                        quality: row.dimension_mask & 4 != 0,
                    },
                    rows,
                    unmatched_spec_default_price: row.unmatched_spec_default_picos,
                }
            }
            _ => return Err(inconsistent("invalid unit price")),
        };
        items.push(PriceItemV2 {
            selector,
            unit_price,
            charge_trigger: row.charge_trigger.as_deref().map(parse).transpose()?,
        });
    }
    Ok(PriceBandV2 {
        min_basis_quantity: row.min_basis_quantity,
        items,
    })
}

#[derive(QueryableByName)]
struct RateVersionRow {
    #[diesel(sql_type = BigInt)]
    id: i64,
    #[diesel(sql_type = BigInt)]
    rate_card_id: i64,
    #[diesel(sql_type = BigInt)]
    version_no: i64,
    #[diesel(sql_type = BigInt)]
    effective_from: i64,
    #[diesel(sql_type = BigInt)]
    pricing_schema_version: i64,
    #[diesel(sql_type = Binary)]
    canonical_sha256: Vec<u8>,
    #[diesel(sql_type = Nullable<BigInt>)]
    cancelled_at: Option<i64>,
    #[diesel(sql_type = Nullable<Text>)]
    cancellation_reason: Option<String>,
    #[diesel(sql_type = BigInt)]
    created_at: i64,
}

#[derive(QueryableByName)]
struct PriceProfileRow {
    #[diesel(sql_type = BigInt)]
    id: i64,
    #[diesel(sql_type = Text)]
    profile_kind: String,
    #[diesel(sql_type = Nullable<Text>)]
    timezone: Option<String>,
    #[diesel(sql_type = Nullable<Text>)]
    tier_measure: Option<String>,
    #[diesel(sql_type = Nullable<Text>)]
    tier_direction: Option<String>,
    #[diesel(sql_type = Nullable<Text>)]
    tier_modality: Option<String>,
    #[diesel(sql_type = Nullable<Text>)]
    tier_cache: Option<String>,
    #[diesel(sql_type = Nullable<Text>)]
    tier_purpose: Option<String>,
}

#[derive(QueryableByName)]
struct PriceBandRow {
    #[diesel(sql_type = BigInt)]
    id: i64,
    #[diesel(sql_type = BigInt)]
    ordinal: i64,
    #[diesel(sql_type = BigInt)]
    min_basis_quantity: i64,
}

#[derive(QueryableByName)]
struct PriceItemRow {
    #[diesel(sql_type = BigInt)]
    id: i64,
    #[diesel(sql_type = BigInt)]
    ordinal: i64,
    #[diesel(sql_type = Text)]
    selector_kind: String,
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
    #[diesel(sql_type = Nullable<Text>)]
    accounting_scope: Option<String>,
    #[diesel(sql_type = Text)]
    unit_price_kind: String,
    #[diesel(sql_type = Nullable<BigInt>)]
    amount_picos: Option<i64>,
    #[diesel(sql_type = BigInt)]
    pricing_quantity: i64,
    #[diesel(sql_type = Nullable<Text>)]
    charge_trigger: Option<String>,
    #[diesel(sql_type = BigInt)]
    dimension_mask: i64,
    #[diesel(sql_type = Nullable<BigInt>)]
    unmatched_spec_default_picos: Option<i64>,
}

#[derive(QueryableByName)]
struct SpecPriceRow {
    #[diesel(sql_type = BigInt)]
    ordinal: i64,
    #[diesel(sql_type = Text)]
    spec_key: String,
    #[diesel(sql_type = BigInt)]
    amount_picos: i64,
}

#[derive(QueryableByName)]
struct ScheduleVersionRow {
    #[diesel(sql_type = BigInt)]
    id: i64,
    #[diesel(sql_type = BigInt)]
    schedule_id: i64,
    #[diesel(sql_type = BigInt)]
    version_no: i64,
    #[diesel(sql_type = BigInt)]
    effective_from: i64,
    #[diesel(sql_type = Text)]
    timezone: String,
    #[diesel(sql_type = Binary)]
    canonical_sha256: Vec<u8>,
    #[diesel(sql_type = Nullable<BigInt>)]
    cancelled_at: Option<i64>,
    #[diesel(sql_type = Nullable<Text>)]
    cancellation_reason: Option<String>,
    #[diesel(sql_type = BigInt)]
    created_at: i64,
}

#[derive(QueryableByName)]
struct RuleRow {
    #[diesel(sql_type = Text)]
    rule_key: String,
    #[diesel(sql_type = Text)]
    name: String,
    #[diesel(sql_type = Text)]
    day_kind: String,
}

#[derive(QueryableByName)]
struct IntervalRow {
    #[diesel(sql_type = Text)]
    rule_key: String,
    #[diesel(sql_type = BigInt)]
    start_minute: i64,
    #[diesel(sql_type = BigInt)]
    end_minute: i64,
}

#[derive(QueryableByName)]
struct IncludeRow {
    #[diesel(sql_type = Text)]
    date: String,
    #[diesel(sql_type = Text)]
    rule_key: String,
}

#[derive(QueryableByName)]
struct DateRow {
    #[diesel(sql_type = Text)]
    date: String,
}
