use super::*;
use cyder_domain::{
    canonical::ContentDigest,
    channel::{ChannelConfig, ChannelType, MAX_CHANNEL_CONFIG_JSON_BYTES},
    cost::{
        pricing_schedule::{MAX_SCHEDULE_PAYLOAD_BYTES, v2::PricingScheduleVersionV2},
        rate_card::v2::PricingAdjustmentV2,
    },
    request_patch::RequestPatchRulesPayload,
    system_setting::{SystemSetting, SystemSettingKey},
};
use diesel::{
    QueryableByName,
    sql_types::{BigInt, Binary, Nullable, Text},
};
use serde::de::DeserializeOwned;

#[derive(QueryableByName)]
struct Id {
    #[diesel(sql_type=BigInt)]
    id: i64,
}
pub(crate) fn parse_enum<T: DeserializeOwned>(
    value: &str,
) -> std::result::Result<T, serde_json::Error> {
    serde_json::from_value(serde_json::Value::String(value.to_owned()))
}
fn reject(
    source: &mut SourceConnection<'_>,
    table: &'static str,
    sql: &str,
    field: &'static str,
) -> Result {
    if let Some(row) = source.query::<Id>(table, sql)?.first() {
        return Err(PreparationError::new(
            PreparationCode::Ownership,
            table,
            Some(row.id),
            field,
        ));
    }
    Ok(())
}
pub(crate) fn source_values(source: &mut SourceConnection<'_>, now: i64) -> Result {
    for (table, column, max) in [
        ("provider_version", "channel_type", 64),
        ("credit_account", "currency_code", 3),
        ("credit_account", "status", 8),
        ("credit_replenishment_plan_version", "mode", 32),
        ("credit_replenishment_plan_version", "interval_kind", 32),
        ("credit_replenishment_plan_version", "timezone", 128),
        ("pricing_adjustment", "name", 500),
        ("pricing_adjustment", "description", 4000),
        ("pricing_schedule_version", "cancellation_reason", 500),
    ] {
        convert::reject_oversize(source, table, column, max)?;
    }
    for (table, column) in [
        ("pricing_schedule_version", "canonical_sha256"),
        ("request_patch_variant_version", "payload_hash"),
    ] {
        convert::reject_digest_length(source, table, column)?;
    }
    for (root, version, owner) in [
        ("provider", "provider_version", "provider_id"),
        ("model", "model_version", "model_id"),
        ("logical_model", "logical_model_version", "logical_model_id"),
        (
            "request_patch_variant",
            "request_patch_variant_version",
            "variant_id",
        ),
        (
            "model_billing_profile",
            "model_billing_profile_version",
            "profile_id",
        ),
    ] {
        reject(
            source,
            root,
            &format!(
                "SELECT r.id FROM {root} r WHERE NOT EXISTS(SELECT 1 FROM {version} v WHERE v.id=r.current_version_id AND v.{owner}=r.id) ORDER BY r.id LIMIT 1"
            ),
            "current_version_id owner",
        )?;
    }
    for (table, sql, field) in [
        (
            "credit_account",
            "SELECT a.id FROM credit_account a WHERE NOT EXISTS(SELECT 1 FROM credit_balance_projection b WHERE b.credit_account_id=a.id) ORDER BY a.id LIMIT 1",
            "balance projection missing",
        ),
        (
            "credit_replenishment_plan",
            "SELECT MIN(id) AS id FROM credit_replenishment_plan GROUP BY credit_account_id HAVING COUNT(*)>1 LIMIT 1",
            "multiple plans per User wallet",
        ),
        (
            "model_billing_profile_version",
            "SELECT v.id FROM model_billing_profile_version v JOIN model_billing_profile p ON p.id=v.profile_id LEFT JOIN rate_card r ON r.id=v.rate_card_id WHERE v.model_id<>p.model_id OR (v.rate_card_id IS NOT NULL AND (r.id IS NULL OR r.billing_scene<>p.billing_scene)) ORDER BY v.id LIMIT 1",
            "model/profile/card scene owner",
        ),
        (
            "user_auth_session",
            "SELECT id FROM user_auth_session WHERE created_at<0 OR last_rotated_at<created_at OR idle_expires_at<last_rotated_at OR absolute_expires_at<idle_expires_at OR revoked_at<created_at OR (revoked_at IS NULL AND revoked_reason IS NOT NULL) OR (revoked_at IS NOT NULL AND revoked_reason IS NULL) ORDER BY id LIMIT 1",
            "session timestamps/revocation shape",
        ),
    ] {
        reject(source, table, sql, field)?;
    }
    calendars(source, now)?;
    patches(source)?;
    providers(source)?;
    adjustments(source)?;
    settings(source)
}

#[derive(QueryableByName)]
struct Calendar {
    #[diesel(sql_type=BigInt)]
    id: i64,
    #[diesel(sql_type=BigInt)]
    schedule_id: i64,
    #[diesel(sql_type=BigInt)]
    effective_from: i64,
    #[diesel(sql_type=BigInt)]
    schema_version: i64,
    #[diesel(sql_type=Text)]
    schedule_payload: String,
    #[diesel(sql_type=Binary)]
    canonical_sha256: Vec<u8>,
    #[diesel(sql_type=Nullable<BigInt>)]
    cancelled_at: Option<i64>,
    #[diesel(sql_type=Nullable<Text>)]
    cancellation_reason: Option<String>,
    #[diesel(sql_type=BigInt)]
    created_at: i64,
}
fn calendars(source: &mut SourceConnection<'_>, now: i64) -> Result {
    convert::reject_oversize(
        source,
        "pricing_schedule_version",
        "schedule_payload",
        MAX_SCHEDULE_PAYLOAD_BYTES,
    )?;
    let mut cursor = 0;
    loop {
        let Some(r)=source.load::<Calendar>("pricing_schedule_version","SELECT id,schedule_id,effective_from,CAST(schema_version AS BIGINT) AS schema_version,schedule_payload,canonical_sha256,cancelled_at,cancellation_reason,created_at FROM pricing_schedule_version WHERE id>$1 ORDER BY id LIMIT 1",cursor)?.into_iter().next()else{break};
        cursor = r.id;
        let err = || {
            PreparationError::new(
                PreparationCode::InvalidDigest,
                "pricing_schedule_version",
                Some(r.id),
                "payload/schema/digest/timeline",
            )
            .related(r.schedule_id)
        };
        let v = PricingScheduleVersionV2 {
            id: r.id,
            schedule_id: r.schedule_id,
            effective_from: r.effective_from,
            created_at: r.created_at,
            cancelled_at: r.cancelled_at,
            cancellation_reason: r.cancellation_reason,
            schema_version: u32::try_from(r.schema_version).map_err(|_| err())?,
            canonical_payload: r.schedule_payload,
            payload_digest: ContentDigest::try_from_slice(&r.canonical_sha256)
                .map_err(|_| err())?,
        };
        v.validated_payload().map_err(|_| err())?;
        safe_time(v.effective_from, "pricing_schedule_version", Some(v.id))?;
    }
    reject(
        source,
        "pricing_schedule_version",
        &format!(
            "SELECT MIN(id) AS id FROM pricing_schedule_version WHERE cancelled_at IS NULL AND effective_from>{now} GROUP BY schedule_id HAVING COUNT(*)>1 LIMIT 1"
        ),
        "multiple future calendar versions",
    )
}
#[derive(QueryableByName)]
struct Patch {
    #[diesel(sql_type=BigInt)]
    id: i64,
    #[diesel(sql_type=BigInt)]
    rules_schema_version: i64,
    #[diesel(sql_type=Text)]
    rules_payload: String,
    #[diesel(sql_type=Binary)]
    payload_hash: Vec<u8>,
}
fn patches(source: &mut SourceConnection<'_>) -> Result {
    convert::reject_oversize(
        source,
        "request_patch_variant_version",
        "rules_payload",
        cyder_domain::payload::MAX_REQUEST_PATCH_PAYLOAD_BYTES,
    )?;
    let mut cursor = 0;
    loop {
        let Some(r)=source.load::<Patch>("request_patch_variant_version","SELECT id,CAST(rules_schema_version AS BIGINT) AS rules_schema_version,rules_payload,payload_hash FROM request_patch_variant_version WHERE id>$1 ORDER BY id LIMIT 1",cursor)?.into_iter().next()else{break};
        cursor = r.id;
        let err = || {
            PreparationError::new(
                PreparationCode::InvalidDigest,
                "request_patch_variant_version",
                Some(r.id),
                "rules/schema/digest",
            )
        };
        if r.rules_schema_version != 1 {
            return Err(err());
        }
        RequestPatchRulesPayload::decode(
            &r.rules_payload,
            ContentDigest::try_from_slice(&r.payload_hash).map_err(|_| err())?,
        )
        .map_err(|_| err())?;
    }
    Ok(())
}
#[derive(QueryableByName)]
struct Provider {
    #[diesel(sql_type=BigInt)]
    id: i64,
    #[diesel(sql_type=Text)]
    channel_type: String,
    #[diesel(sql_type=BigInt)]
    config_structure_version: i64,
    #[diesel(sql_type=Text)]
    config_json: String,
}
fn providers(source: &mut SourceConnection<'_>) -> Result {
    convert::reject_oversize(
        source,
        "provider_version",
        "config_json",
        MAX_CHANNEL_CONFIG_JSON_BYTES,
    )?;
    let mut cursor = 0;
    loop {
        let Some(r)=source.load::<Provider>("provider_version","SELECT id,channel_type,CAST(config_structure_version AS BIGINT) AS config_structure_version,config_json FROM provider_version WHERE id>$1 ORDER BY id LIMIT 1",cursor)?.into_iter().next()else{break};
        cursor = r.id;
        let err = || {
            PreparationError::new(
                PreparationCode::InvalidValue,
                "provider_version",
                Some(r.id),
                "channel/config structure",
            )
        };
        let channel: ChannelType = parse_enum(&r.channel_type).map_err(|_| err())?;
        ChannelConfig::from_json(
            channel,
            u32::try_from(r.config_structure_version).map_err(|_| err())?,
            &r.config_json,
        )
        .map_err(|_| err())?;
    }
    Ok(())
}
#[derive(QueryableByName)]
struct Adjustment {
    #[diesel(sql_type=BigInt)]
    id: i64,
    #[diesel(sql_type=BigInt)]
    model_id: i64,
    #[diesel(sql_type=Text)]
    name: String,
    #[diesel(sql_type=Nullable<Text>)]
    description: Option<String>,
    #[diesel(sql_type=BigInt)]
    factor_ppm: i64,
    #[diesel(sql_type=BigInt)]
    starts_at: i64,
    #[diesel(sql_type=BigInt)]
    ends_at: i64,
    #[diesel(sql_type=Nullable<BigInt>)]
    stopped_at: Option<i64>,
    #[diesel(sql_type=BigInt)]
    created_at: i64,
}
fn adjustments(source: &mut SourceConnection<'_>) -> Result {
    let mut cursor = 0;
    loop {
        let Some(r)=source.load::<Adjustment>("pricing_adjustment","SELECT id,model_id,name,description,CAST(factor_ppm AS BIGINT) AS factor_ppm,starts_at,ends_at,stopped_at,created_at FROM pricing_adjustment WHERE id>$1 ORDER BY id LIMIT 1",cursor)?.into_iter().next()else{break};
        cursor = r.id;
        let err = || {
            PreparationError::new(
                PreparationCode::InvalidValue,
                "pricing_adjustment",
                Some(r.id),
                "adjustment configuration",
            )
        };
        PricingAdjustmentV2 {
            id: r.id,
            model_id: r.model_id,
            name: r.name,
            description: r.description,
            factor_ppm: r.factor_ppm,
            starts_at: r.starts_at,
            ends_at: r.ends_at,
            stopped_at: r.stopped_at,
            created_at: r.created_at,
        }
        .validate()
        .map_err(|_| err())?;
    }
    Ok(())
}
#[derive(QueryableByName)]
struct Setting {
    #[diesel(sql_type=Text)]
    setting_key: String,
    #[diesel(sql_type=Text)]
    value_json: String,
    #[diesel(sql_type=BigInt)]
    schema_version: i64,
    #[diesel(sql_type=BigInt)]
    revision: i64,
    #[diesel(sql_type=BigInt)]
    updated_at: i64,
}
fn settings(source: &mut SourceConnection<'_>) -> Result {
    if source.count(
        "system_setting",
        &format!(
            "SELECT COUNT(*) AS value FROM system_setting WHERE {}>64",
            source.bytes("value_json")
        ),
    )? != 0
    {
        return Err(PreparationError::new(
            PreparationCode::InvalidValue,
            "system_setting",
            None,
            "scalar byte bound",
        ));
    }
    let rows=source.query::<Setting>("system_setting","SELECT setting_key,value_json,CAST(schema_version AS BIGINT) AS schema_version,revision,updated_at FROM system_setting ORDER BY setting_key")?;
    if rows.len() != 2 {
        return Err(PreparationError::new(
            PreparationCode::Ownership,
            "system_setting",
            None,
            "exact required keys",
        ));
    }
    for r in rows {
        let key = match r.setting_key.as_str() {
            "user.max_keys_per_user" => SystemSettingKey::UserMaxKeysPerUser,
            "user.default_group_id" => SystemSettingKey::UserDefaultGroupId,
            _ => {
                return Err(PreparationError::new(
                    PreparationCode::InvalidValue,
                    "system_setting",
                    None,
                    "closed key registry",
                ));
            }
        };
        let bad = || {
            PreparationError::new(
                PreparationCode::InvalidValue,
                "system_setting",
                None,
                key.as_str(),
            )
        };
        let s = SystemSetting::decode(
            key,
            &r.value_json,
            i32::try_from(r.schema_version).map_err(|_| bad())?,
            r.revision,
            r.updated_at,
        )
        .map_err(|_| bad())?;
        if let cyder_domain::system_setting::SystemSettingValue::UserDefaultGroupId(Some(id)) =
            s.value()
        {
            if source
                .load::<Id>(
                    "user_group",
                    "SELECT id FROM user_group WHERE id=$1 AND is_enabled AND deleted_at IS NULL",
                    id,
                )?
                .len()
                != 1
            {
                return Err(bad().related(id));
            }
        }
    }
    Ok(())
}
