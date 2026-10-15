//! SQL-owned retained values; opaque credentials never leave the database.
use super::{
    super::MigrationBootstrapResult,
    prepare::{SourceSessionTimes, migrated_key_mask, reset_revision, seconds_to_millis},
    schema_contract::TARGET_COLUMNS,
    source::{SourceConnection, on_source},
};
use diesel::{
    QueryableByName, RunQueryDsl,
    sql_types::{BigInt, Bool, Nullable, Text},
};

fn invalid(reason: &'static str) -> Box<dyn std::error::Error + Send + Sync> {
    std::io::Error::other(format!("phase1 preparation: {reason}")).into()
}
#[derive(QueryableByName)]
struct IdRow {
    #[diesel(sql_type=BigInt)]
    id: i64,
}

pub(crate) fn validate_pointers(source: &mut SourceConnection<'_>) -> MigrationBootstrapResult {
    for (root, version, owner) in [
        ("api_key", "api_key_version", "api_key_id"),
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
        ("rate_card", "rate_card_version", "rate_card_id"),
    ] {
        if source.count(&format!("SELECT COUNT(*) AS value FROM {root} r WHERE NOT EXISTS (SELECT 1 FROM {version} v WHERE v.id=r.current_version_id AND v.{owner}=r.id)"))?!=0 {return Err(invalid("invalid current version ownership"));}
    }
    if source.count("SELECT COUNT(*) AS value FROM pricing_schedule r WHERE r.current_version_id IS NOT NULL AND NOT EXISTS(SELECT 1 FROM pricing_schedule_version v WHERE v.id=r.current_version_id AND v.schedule_id=r.id)")?!=0 {return Err(invalid("invalid calendar current pointer"));}
    if source.count("SELECT COUNT(*) AS value FROM users WHERE (rate_limit_rpm IS NOT NULL AND (rate_limit_rpm<=0 OR rate_limit_rpm>2147483647)) OR (max_concurrent_requests IS NOT NULL AND (max_concurrent_requests<=0 OR max_concurrent_requests>2147483647))")?!=0 {return Err(invalid("invalid User admission limits"));}
    if source.count("SELECT COUNT(*) AS value FROM model_billing_profile p JOIN model_billing_profile_version v ON v.id=p.current_version_id WHERE v.model_id<>p.model_id")?!=0 {return Err(invalid("invalid accounting profile model ownership"));}
    Ok(())
}

pub(crate) fn maps(
    source: &mut SourceConnection<'_>,
    now_ms: i64,
    new_id: &mut impl FnMut() -> i64,
) -> MigrationBootstrapResult {
    if now_ms < 0 {
        return Err(invalid("invalid migration time"));
    }
    validate_pointers(source)?;
    stage_masks(source)?;
    stage_times(source)?;
    stage_settings(source)?;
    stage_schedule_names(source)?;
    validate_resets(source, now_ms)?;
    stage_profiles(source, now_ms, new_id)?;
    Ok(())
}

#[derive(QueryableByName)]
struct MaskRow {
    #[diesel(sql_type=BigInt)]
    id: i64,
    #[diesel(sql_type=Text)]
    key_prefix: String,
    #[diesel(sql_type=Text)]
    key_last4: String,
}
fn stage_masks(source: &mut SourceConnection<'_>) -> MigrationBootstrapResult {
    source.execute("CREATE TEMP TABLE phase1_mask(kind TEXT NOT NULL,id BIGINT NOT NULL,key_mask TEXT NOT NULL,PRIMARY KEY(kind,id));")?;
    for (kind, table) in [
        ("KEY", "api_key_credential"),
        ("PROVIDER", "provider_credential"),
    ] {
        let prefix = source.bytes_expression("key_prefix");
        let last4 = source.bytes_expression("key_last4");
        if source.count(&format!(
            "SELECT COUNT(*) AS value FROM {table} WHERE {prefix}>256 OR {last4}>16"
        ))? != 0
        {
            return Err(invalid("mask source exceeds bounds"));
        }
        let mut cursor = 0;
        loop {
            let rows = source.load::<MaskRow>(
                &format!(
                    "SELECT id,key_prefix,key_last4 FROM {table} WHERE id>$1 ORDER BY id LIMIT 64"
                ),
                cursor,
            )?;
            if rows.is_empty() {
                break;
            }
            for row in rows {
                cursor = row.id;
                let mask = migrated_key_mask(&row.key_prefix, &row.key_last4)?;
                on_source!(source, conn, {
                    diesel::sql_query("INSERT INTO phase1_mask VALUES($1,$2,$3)")
                        .bind::<Text, _>(kind)
                        .bind::<BigInt, _>(row.id)
                        .bind::<Text, _>(&mask)
                        .execute(*conn)
                })?;
            }
        }
    }
    Ok(())
}

#[derive(QueryableByName)]
struct TimeRow {
    #[diesel(sql_type=BigInt)]
    id: i64,
    #[diesel(sql_type=BigInt)]
    created_at: i64,
    #[diesel(sql_type=BigInt)]
    last_rotated_at: i64,
    #[diesel(sql_type=BigInt)]
    idle_expires_at: i64,
    #[diesel(sql_type=BigInt)]
    absolute_expires_at: i64,
    #[diesel(sql_type=Nullable<BigInt>)]
    revoked_at: Option<i64>,
}
#[derive(QueryableByName)]
struct TotpRow {
    #[diesel(sql_type=BigInt)]
    id: i64,
    #[diesel(sql_type=BigInt)]
    enabled_at: i64,
}
fn stage_times(source: &mut SourceConnection<'_>) -> MigrationBootstrapResult {
    source.execute("CREATE TEMP TABLE phase1_session_time(id BIGINT PRIMARY KEY,created_at BIGINT NOT NULL,last_rotated_at BIGINT NOT NULL,idle_expires_at BIGINT NOT NULL,absolute_expires_at BIGINT NOT NULL,revoked_at BIGINT); CREATE TEMP TABLE phase1_totp_time(user_id BIGINT PRIMARY KEY,enabled_at BIGINT NOT NULL);")?;
    let mut cursor = 0;
    loop {
        let rows=source.load::<TimeRow>("SELECT id,created_at,last_rotated_at,idle_expires_at,absolute_expires_at,revoked_at FROM user_auth_session WHERE id>$1 ORDER BY id LIMIT 64",cursor)?;
        if rows.is_empty() {
            break;
        }
        for row in rows {
            cursor = row.id;
            let time = SourceSessionTimes {
                created_at: row.created_at,
                last_rotated_at: row.last_rotated_at,
                idle_expires_at: row.idle_expires_at,
                absolute_expires_at: row.absolute_expires_at,
                revoked_at: row.revoked_at,
            }
            .milliseconds()?;
            if time.last_rotated_at < time.created_at
                || time.idle_expires_at < time.last_rotated_at
                || time.absolute_expires_at < time.idle_expires_at
                || time.revoked_at.is_some_and(|v| v < time.created_at)
            {
                return Err(invalid("invalid session time ordering"));
            }
            on_source!(source, conn, {
                diesel::sql_query("INSERT INTO phase1_session_time VALUES($1,$2,$3,$4,$5,$6)")
                    .bind::<BigInt, _>(row.id)
                    .bind::<BigInt, _>(time.created_at)
                    .bind::<BigInt, _>(time.last_rotated_at)
                    .bind::<BigInt, _>(time.idle_expires_at)
                    .bind::<BigInt, _>(time.absolute_expires_at)
                    .bind::<Nullable<BigInt>, _>(time.revoked_at)
                    .execute(*conn)
            })?;
        }
    }
    cursor = 0;
    loop {
        let rows=source.load::<TotpRow>("SELECT user_id AS id,enabled_at FROM user_totp WHERE user_id>$1 ORDER BY user_id LIMIT 64",cursor)?;
        if rows.is_empty() {
            break;
        }
        for row in rows {
            cursor = row.id;
            let enabled_at = seconds_to_millis(row.enabled_at)?;
            on_source!(source, conn, {
                diesel::sql_query("INSERT INTO phase1_totp_time VALUES($1,$2)")
                    .bind::<BigInt, _>(row.id)
                    .bind::<BigInt, _>(enabled_at)
                    .execute(*conn)
            })?;
        }
    }
    Ok(())
}

#[derive(QueryableByName)]
struct KeyPolicyRow {
    #[diesel(sql_type=BigInt)]
    value: i64,
    #[diesel(sql_type=BigInt)]
    revision: i64,
    #[diesel(sql_type=BigInt)]
    updated_at: i64,
}
#[derive(QueryableByName)]
struct AccessPolicyRow {
    #[diesel(sql_type=Nullable<BigInt>)]
    default_group_id: Option<i64>,
    #[diesel(sql_type=BigInt)]
    access_revision: i64,
    #[diesel(sql_type=BigInt)]
    updated_at: i64,
}
fn stage_settings(source: &mut SourceConnection<'_>) -> MigrationBootstrapResult {
    if source.count("SELECT COUNT(*) AS value FROM user_key_policy")? != 1
        || source.count("SELECT COUNT(*) AS value FROM user_model_access_policy")? != 1
    {
        return Err(invalid("missing singleton configuration"));
    }
    let key=source.load::<KeyPolicyRow>("SELECT CAST(max_keys_per_user AS BIGINT) AS value,revision,updated_at FROM user_key_policy WHERE id=$1",1)?;
    let access=source.load::<AccessPolicyRow>("SELECT default_group_id,access_revision,updated_at FROM user_model_access_policy WHERE id=$1",1)?;
    let ([key], [access]) = (key.as_slice(), access.as_slice()) else {
        return Err(invalid("invalid singleton configuration"));
    };
    if !(1..=i32::MAX as i64).contains(&key.value)
        || key.revision < 0
        || key.updated_at < 0
        || access.access_revision < 0
        || access.updated_at < 0
    {
        return Err(invalid("invalid singleton values"));
    }
    if let Some(group) = access.default_group_id {
        if group <= 0
            || source
                .load::<IdRow>(
                    "SELECT id FROM user_group WHERE id=$1 AND is_enabled AND deleted_at IS NULL",
                    group,
                )?
                .len()
                != 1
        {
            return Err(invalid("default Group is unavailable"));
        }
    }
    source.execute("CREATE TEMP TABLE phase1_keep_system_setting(setting_key TEXT PRIMARY KEY,value_json TEXT NOT NULL,schema_version INTEGER NOT NULL,revision BIGINT NOT NULL,updated_at BIGINT NOT NULL);")?;
    for (name, value, revision, updated) in [
        (
            "user.max_keys_per_user",
            key.value.to_string(),
            key.revision,
            key.updated_at,
        ),
        (
            "user.default_group_id",
            serde_json::to_string(&access.default_group_id)?,
            access.access_revision,
            access.updated_at,
        ),
    ] {
        on_source!(source, conn, {
            diesel::sql_query("INSERT INTO phase1_keep_system_setting VALUES($1,$2,1,$3,$4)")
                .bind::<Text, _>(name)
                .bind::<Text, _>(&value)
                .bind::<BigInt, _>(revision)
                .bind::<BigInt, _>(updated)
                .execute(*conn)
        })?;
    }
    Ok(())
}

#[derive(QueryableByName)]
struct NameRow {
    #[diesel(sql_type=BigInt)]
    id: i64,
    #[diesel(sql_type=Text)]
    name: String,
}
fn stage_schedule_names(source: &mut SourceConnection<'_>) -> MigrationBootstrapResult {
    source.execute(
        "CREATE TEMP TABLE phase1_schedule_name(id BIGINT PRIMARY KEY,name TEXT NOT NULL UNIQUE);",
    )?;
    let mut cursor = 0;
    loop {
        let rows = source.load::<NameRow>(
            "SELECT id,name FROM pricing_schedule WHERE id>$1 ORDER BY id LIMIT 64",
            cursor,
        )?;
        if rows.is_empty() {
            break;
        }
        for row in rows {
            cursor = row.id;
            let name = row.name.trim();
            if name.is_empty() || name.len() > 120 || name.chars().any(char::is_control) {
                return Err(invalid("invalid calendar name"));
            }
            on_source!(source, conn, {
                diesel::sql_query("INSERT INTO phase1_schedule_name VALUES($1,$2)")
                    .bind::<BigInt, _>(row.id)
                    .bind::<Text, _>(name)
                    .execute(*conn)
            })?;
        }
    }
    Ok(())
}

#[derive(QueryableByName)]
struct BalanceRow {
    #[diesel(sql_type=BigInt)]
    id: i64,
    #[diesel(sql_type=BigInt)]
    revision: i64,
    #[diesel(sql_type=BigInt)]
    available_amount_picos: i64,
    #[diesel(sql_type=BigInt)]
    consumed_amount_picos: i64,
    #[diesel(sql_type=BigInt)]
    unknown_exposure_count: i64,
    #[diesel(sql_type=BigInt)]
    updated_at: i64,
}
#[derive(QueryableByName)]
struct PlanRow {
    #[diesel(sql_type=BigInt)]
    id: i64,
    #[diesel(sql_type=BigInt)]
    revision: i64,
    #[diesel(sql_type=Bool)]
    enabled: bool,
    #[diesel(sql_type=Nullable<BigInt>)]
    next_scheduled_at: Option<i64>,
    #[diesel(sql_type=BigInt)]
    updated_at: i64,
}
fn validate_resets(source: &mut SourceConnection<'_>, now: i64) -> MigrationBootstrapResult {
    let mut cursor = 0;
    loop {
        let rows=source.load::<BalanceRow>("SELECT credit_account_id AS id,revision,available_amount_picos,consumed_amount_picos,unknown_exposure_count,updated_at FROM credit_balance_projection WHERE credit_account_id>$1 ORDER BY credit_account_id LIMIT 64",cursor)?;
        if rows.is_empty() {
            break;
        }
        for r in rows {
            cursor = r.id;
            let changed = r.available_amount_picos != 0
                || r.consumed_amount_picos != 0
                || r.unknown_exposure_count != 0;
            reset_revision(r.revision, changed)?;
            if changed && now < r.updated_at {
                return Err(invalid("wallet reset time regresses"));
            }
        }
    }
    cursor = 0;
    loop {
        let rows=source.load::<PlanRow>("SELECT id,revision,enabled,next_scheduled_at,updated_at FROM credit_replenishment_plan WHERE id>$1 ORDER BY id LIMIT 64",cursor)?;
        if rows.is_empty() {
            break;
        }
        for r in rows {
            cursor = r.id;
            let changed = r.enabled || r.next_scheduled_at.is_some();
            reset_revision(r.revision, changed)?;
            if changed && now < r.updated_at {
                return Err(invalid("plan reset time regresses"));
            }
        }
    }
    Ok(())
}

#[derive(QueryableByName)]
struct ProfileRow {
    #[diesel(sql_type=BigInt)]
    id: i64,
    #[diesel(sql_type=BigInt)]
    model_id: i64,
    #[diesel(sql_type=Text)]
    billing_scene: String,
    #[diesel(sql_type=BigInt)]
    revision: i64,
    #[diesel(sql_type=BigInt)]
    created_at: i64,
    #[diesel(sql_type=BigInt)]
    updated_at: i64,
}
#[derive(QueryableByName)]
struct ModelRow {
    #[diesel(sql_type=BigInt)]
    id: i64,
    #[diesel(sql_type=BigInt)]
    current_version_id: i64,
}
#[derive(QueryableByName)]
struct CapabilityRow {
    #[diesel(sql_type=Text)]
    capability: String,
}

fn checked_id(
    source: &mut SourceConnection<'_>,
    next: &mut impl FnMut() -> i64,
) -> MigrationBootstrapResult<i64> {
    let id = next();
    if id <= 0 {
        return Err(invalid("invalid generated profile ID"));
    }
    if !source.load::<IdRow>("SELECT id FROM model_billing_profile WHERE id=$1 UNION ALL SELECT id FROM model_billing_profile_version WHERE id=$1 UNION ALL SELECT id FROM phase1_generated_profile_id WHERE id=$1",id)?.is_empty() {return Err(invalid("generated profile ID collision"));}
    on_source!(source, conn, {
        diesel::sql_query("INSERT INTO phase1_generated_profile_id VALUES($1)")
            .bind::<BigInt, _>(id)
            .execute(*conn)
    })?;
    Ok(id)
}
fn insert_profile(
    source: &mut SourceConnection<'_>,
    id: i64,
    model_id: i64,
    scene: &str,
    revision: i64,
    created: i64,
    now: i64,
    new_id: &mut impl FnMut() -> i64,
) -> MigrationBootstrapResult {
    let version = checked_id(source, new_id)?;
    on_source!(source, conn, {
        diesel::sql_query(
            "INSERT INTO phase1_keep_model_billing_profile VALUES($1,$2,$3,$4,$5,$6,$7)",
        )
        .bind::<BigInt, _>(id)
        .bind::<BigInt, _>(model_id)
        .bind::<Text, _>(scene)
        .bind::<BigInt, _>(version)
        .bind::<BigInt, _>(revision)
        .bind::<BigInt, _>(created)
        .bind::<BigInt, _>(now)
        .execute(*conn)
    })?;
    on_source!(source, conn, {
        diesel::sql_query("INSERT INTO phase1_keep_model_billing_profile_version VALUES($1,$2,$3,'VALUATION_ONLY',NULL,$4)").bind::<BigInt,_>(version).bind::<BigInt,_>(id).bind::<BigInt,_>(model_id).bind::<BigInt,_>(now).execute(*conn)
    })?;
    Ok(())
}
fn stage_profiles(
    source: &mut SourceConnection<'_>,
    now: i64,
    new_id: &mut impl FnMut() -> i64,
) -> MigrationBootstrapResult {
    source.execute("CREATE TEMP TABLE phase1_keep_model_billing_profile(id BIGINT PRIMARY KEY,model_id BIGINT NOT NULL,billing_scene TEXT NOT NULL,current_version_id BIGINT NOT NULL,revision BIGINT NOT NULL,created_at BIGINT NOT NULL,updated_at BIGINT NOT NULL,UNIQUE(model_id,billing_scene)); CREATE TEMP TABLE phase1_keep_model_billing_profile_version(id BIGINT PRIMARY KEY,profile_id BIGINT NOT NULL UNIQUE,model_id BIGINT NOT NULL,accounting_mode TEXT NOT NULL,rate_card_id BIGINT,created_at BIGINT NOT NULL); CREATE TEMP TABLE phase1_generated_profile_id(id BIGINT PRIMARY KEY);")?;
    let mut cursor = 0;
    loop {
        let rows=source.load::<ProfileRow>("SELECT id,model_id,billing_scene,revision,created_at,updated_at FROM model_billing_profile WHERE id>$1 ORDER BY id LIMIT 64",cursor)?;
        if rows.is_empty() {
            break;
        }
        for row in rows {
            cursor = row.id;
            if now < row.updated_at || row.created_at < 0 {
                return Err(invalid("profile reset time regresses"));
            }
            let _: cyder_domain::model::BillingScene =
                serde_json::from_value(serde_json::Value::String(row.billing_scene.clone()))
                    .map_err(|_| invalid("unknown accounting scene"))?;
            insert_profile(
                source,
                row.id,
                row.model_id,
                &row.billing_scene,
                reset_revision(row.revision, true)?,
                row.created_at,
                now,
                new_id,
            )?;
        }
    }
    cursor = 0;
    loop {
        let models = source.load::<ModelRow>(
            "SELECT id,current_version_id FROM model WHERE id>$1 ORDER BY id LIMIT 64",
            cursor,
        )?;
        if models.is_empty() {
            break;
        }
        for model in models {
            cursor = model.id;
            let capabilities=source.load::<CapabilityRow>("SELECT capability FROM model_version_capability WHERE model_version_id=$1 ORDER BY capability LIMIT 9",model.current_version_id)?;
            let capabilities = capabilities
                .into_iter()
                .map(|c| {
                    serde_json::from_value::<cyder_domain::model::ModelCapability>(
                        serde_json::Value::String(c.capability),
                    )
                    .map_err(|_| invalid("unknown model capability"))
                })
                .collect::<MigrationBootstrapResult<Vec<_>>>()?;
            let capabilities = cyder_domain::model::ModelCapabilitySet::try_from_vec(capabilities)
                .map_err(|_| invalid("invalid model capability set"))?;
            capabilities
                .validate_physical()
                .map_err(|_| invalid("invalid model capability dependency"))?;
            for scene in capabilities.billing_scenes() {
                let scene = serde_json::to_value(scene)?
                    .as_str()
                    .ok_or_else(|| invalid("invalid billing scene"))?
                    .to_owned();
                let exists = on_source!(source, conn, {
                    diesel::sql_query("SELECT id FROM phase1_keep_model_billing_profile WHERE model_id=$1 AND billing_scene=$2").bind::<BigInt,_>(model.id).bind::<Text,_>(&scene).load::<IdRow>(*conn)
                })?;
                if exists.is_empty() {
                    let root = checked_id(source, new_id)?;
                    insert_profile(source, root, model.id, &scene, 0, now, now, new_id)?;
                }
            }
        }
    }
    Ok(())
}

pub(crate) fn retained_projection(table: &str, columns: &[&str], now: i64) -> (String, String) {
    let changed_balance =
        "s.available_amount_picos<>0 OR s.consumed_amount_picos<>0 OR s.unknown_exposure_count<>0";
    let changed_plan = "s.enabled OR s.next_scheduled_at IS NOT NULL";
    let from = match table {
        "api_key" => {
            "api_key s JOIN api_key_version v ON v.id=s.current_version_id AND v.api_key_id=s.id"
                .into()
        }
        "api_key_credential" => {
            "api_key_credential s JOIN phase1_mask m ON m.id=s.id AND m.kind='KEY'".into()
        }
        "provider_credential" => {
            "provider_credential s JOIN phase1_mask m ON m.id=s.id AND m.kind='PROVIDER'".into()
        }
        "user_auth_session" => "user_auth_session s JOIN phase1_session_time t ON t.id=s.id".into(),
        "user_totp" => "user_totp s JOIN phase1_totp_time t ON t.user_id=s.user_id".into(),
        "user_admission_policy" => "users s".into(),
        "pricing_schedule" => "pricing_schedule s JOIN phase1_schedule_name n ON n.id=s.id".into(),
        "rate_card" => {
            "rate_card s JOIN phase1_rate_card_report r ON r.id=s.id AND r.action='RETAINED'".into()
        }
        "rate_card_version" => "phase1_rate_version s".into(),
        "pricing_schedule_version" => "phase1_schedule_version s".into(),
        _ => format!("{table} s"),
    };
    let fields = columns
        .iter()
        .map(|&column| {
            let expression = match (table, column) {
                ("provider", "name") => "s.current_name".into(),
                ("api_key", "name") => "v.name".into(),
                ("api_key", "is_enabled" | "expires_at") => format!("v.{column}"),
                ("api_key", "revoked_at") => "s.deleted_at".into(),
                ("api_key_credential" | "provider_credential", "key_mask") => "m.key_mask".into(),
                ("provider_credential", "revision") => "1".into(),
                (
                    "user_auth_session",
                    "created_at"
                    | "last_rotated_at"
                    | "idle_expires_at"
                    | "absolute_expires_at"
                    | "revoked_at",
                ) => format!("t.{column}"),
                ("user_totp", "enabled_at") => "t.enabled_at".into(),
                ("user_admission_policy", "user_id") => "s.id".into(),
                ("user_admission_policy", "revision") => "1".into(),
                ("pricing_schedule", "name") => "n.name".into(),
                (
                    "credit_balance_projection",
                    "available_amount_picos" | "consumed_amount_picos" | "unknown_exposure_count",
                ) => "0".into(),
                ("credit_balance_projection", "revision") => {
                    format!("CASE WHEN {changed_balance} THEN s.revision+1 ELSE s.revision END")
                }
                ("credit_balance_projection", "updated_at") => {
                    format!("CASE WHEN {changed_balance} THEN {now} ELSE s.updated_at END")
                }
                ("credit_replenishment_plan", "enabled") => "FALSE".into(),
                ("credit_replenishment_plan", "next_scheduled_at") => "CAST(NULL AS BIGINT)".into(),
                ("credit_replenishment_plan", "revision") => {
                    format!("CASE WHEN {changed_plan} THEN s.revision+1 ELSE s.revision END")
                }
                ("credit_replenishment_plan", "updated_at") => {
                    format!("CASE WHEN {changed_plan} THEN {now} ELSE s.updated_at END")
                }
                _ => format!("s.\"{column}\""),
            };
            format!("{expression} AS \"{column}\"")
        })
        .collect::<Vec<_>>()
        .join(",");
    (fields, from)
}

pub(crate) fn snapshot_retained(
    source: &mut SourceConnection<'_>,
    now: i64,
) -> MigrationBootstrapResult {
    for &(table, columns) in TARGET_COLUMNS {
        if super::prepare::RESET_TABLES.contains(&table)
            || matches!(
                table,
                "system_setting" | "model_billing_profile" | "model_billing_profile_version"
            )
        {
            continue;
        }
        let (fields, from) = retained_projection(table, columns, now);
        source.execute(&format!(
            "CREATE TEMP TABLE phase1_keep_{table} AS SELECT {fields} FROM {from};"
        ))?;
    }
    Ok(())
}
