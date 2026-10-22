use super::source::{db, on_source};
use super::*;
use cyder_domain::credit::{
    AccountCurrency, CreditReplenishmentInterval, CreditReplenishmentMode,
    v2::{CreditPlanRulesV2, CreditPlanVersionV2, CreditTermsV2},
};
use diesel::{
    QueryableByName, RunQueryDsl,
    sql_types::{BigInt, Nullable, Text},
};

#[derive(QueryableByName)]
struct Wallet {
    #[diesel(sql_type=BigInt)]
    id: i64,
    #[diesel(sql_type=BigInt)]
    user_id: i64,
    #[diesel(sql_type=Text)]
    currency_code: String,
    #[diesel(sql_type=Text)]
    status: String,
    #[diesel(sql_type=BigInt)]
    revision: i64,
    #[diesel(sql_type=BigInt)]
    created_at: i64,
    #[diesel(sql_type=BigInt)]
    updated_at: i64,
    #[diesel(sql_type=Nullable<BigInt>)]
    closed_at: Option<i64>,
    #[diesel(sql_type=BigInt)]
    balance_revision: i64,
    #[diesel(sql_type=BigInt)]
    consumed_amount_picos: i64,
    #[diesel(sql_type=BigInt)]
    unknown_exposure_count: i64,
    #[diesel(sql_type=BigInt)]
    balance_updated_at: i64,
}
#[derive(QueryableByName)]
struct Plan {
    #[diesel(sql_type=BigInt)]
    id: i64,
    #[diesel(sql_type=BigInt)]
    user_id: i64,
    #[diesel(sql_type=BigInt)]
    revision: i64,
    #[diesel(sql_type=BigInt)]
    created_at: i64,
    #[diesel(sql_type=BigInt)]
    updated_at: i64,
    #[diesel(sql_type=Nullable<BigInt>)]
    next_scheduled_at: Option<i64>,
}
#[derive(QueryableByName)]
struct PlanVersion {
    #[diesel(sql_type=BigInt)]
    id: i64,
    #[diesel(sql_type=BigInt)]
    version_no: i64,
    #[diesel(sql_type=BigInt)]
    schema_version: i64,
    #[diesel(sql_type=Text)]
    mode: String,
    #[diesel(sql_type=BigInt)]
    amount_picos: i64,
    #[diesel(sql_type=Nullable<BigInt>)]
    cap_amount_picos: Option<i64>,
    #[diesel(sql_type=Text)]
    interval_kind: String,
    #[diesel(sql_type=Text)]
    timezone: String,
    #[diesel(sql_type=BigInt)]
    effective_from: i64,
    #[diesel(sql_type=BigInt)]
    created_at: i64,
}
pub(crate) fn stage(
    source: &mut SourceConnection<'_>,
    now: i64,
    summary: &mut PreparationSummary,
) -> Result {
    let mut cursor = 0;
    loop {
        // Bounded pages; SQL keeps all monetary source values inside the DB.
        let rows=source.load::<Wallet>("credit_account","SELECT a.id,a.user_id,a.currency_code,a.status,a.revision,a.created_at,a.updated_at,a.closed_at,b.revision AS balance_revision,b.consumed_amount_picos,b.unknown_exposure_count,b.updated_at AS balance_updated_at FROM credit_account a JOIN credit_balance_projection b ON b.credit_account_id=a.id WHERE a.id>$1 ORDER BY a.id LIMIT 64",cursor)?;
        if rows.is_empty() {
            break;
        }
        for w in rows {
            cursor = w.id;
            let invalid = |field| {
                PreparationError::new(
                    PreparationCode::InvalidValue,
                    "credit_account",
                    Some(w.id),
                    field,
                )
                .related(w.user_id)
            };
            let currency: AccountCurrency = w
                .currency_code
                .parse()
                .map_err(|_| invalid("currency_code"))?;
            if currency.as_str() != w.currency_code
                || w.user_id <= 0
                || w.revision < 0
                || w.consumed_amount_picos < 0
                || w.unknown_exposure_count < 0
            {
                return Err(invalid("wallet identity/summary"));
            }
            for at in [
                Some(w.created_at),
                Some(w.updated_at),
                Some(w.balance_updated_at),
                w.closed_at,
            ]
            .into_iter()
            .flatten()
            {
                safe_time(at, "credit_account", Some(w.id))?;
            }
            if w.updated_at < w.created_at
                || !matches!(w.status.as_str(), "OPEN" | "CLOSED")
                || (w.status == "CLOSED") != w.closed_at.is_some()
            {
                return Err(invalid("lifecycle"));
            }
            next_revision(w.balance_revision, "credit_balance_projection", w.id)?;
        }
    }
    summary.reset_wallets = source.count(
        "credit_account",
        "SELECT COUNT(*) AS value FROM credit_account",
    )?;
    summary.closed_wallets = source.count(
        "credit_account",
        "SELECT COUNT(*) AS value FROM credit_account WHERE status='CLOSED'",
    )?;
    source.execute("credit_account",&format!("CREATE TEMP TABLE phase2_keep_credit_account AS SELECT a.user_id,a.currency_code,CAST(0 AS BIGINT) AS available_amount_picos,CAST(0 AS BIGINT) AS consumed_amount_picos,CAST(0 AS BIGINT) AS unknown_exposure_count,b.revision+1 AS revision,CASE WHEN a.updated_at>b.updated_at AND a.updated_at>{now} THEN a.updated_at WHEN b.updated_at>{now} THEN b.updated_at ELSE {now} END AS updated_at FROM credit_account a JOIN credit_balance_projection b ON b.credit_account_id=a.id; CREATE TEMP TABLE phase2_closed_wallet AS SELECT user_id FROM credit_account WHERE status='CLOSED'"))?;
    source.execute("credit_replenishment_plan","CREATE TEMP TABLE phase2_keep_credit_replenishment_plan AS SELECT CAST(0 AS BIGINT) AS user_id,CAST(0 AS BIGINT) AS current_version_id,revision,FALSE AS enabled,CAST(NULL AS TEXT) AS last_processed_cycle_key,next_scheduled_at,created_at,updated_at FROM credit_replenishment_plan WHERE 1=0; CREATE TEMP TABLE phase2_keep_credit_replenishment_plan_version AS SELECT id,CAST(0 AS BIGINT) AS user_id,mode,amount_picos,cap_amount_picos,interval_kind,timezone,created_at FROM credit_replenishment_plan_version WHERE 1=0")?;
    cursor = 0;
    loop {
        let Some(p)=source.load::<Plan>("credit_replenishment_plan","SELECT p.id,a.user_id,p.revision,p.created_at,p.updated_at,p.next_scheduled_at FROM credit_replenishment_plan p JOIN credit_account a ON a.id=p.credit_account_id WHERE p.id>$1 ORDER BY p.id LIMIT 1",cursor)?.into_iter().next() else{break};
        cursor = p.id;
        for at in [Some(p.created_at), Some(p.updated_at), p.next_scheduled_at]
            .into_iter()
            .flatten()
        {
            safe_time(at, "credit_replenishment_plan", Some(p.id))?;
        }
        if p.updated_at < p.created_at {
            return Err(PreparationError::new(
                PreparationCode::InvalidValue,
                "credit_replenishment_plan",
                Some(p.id),
                "time ordering",
            ));
        }
        let revision = next_revision(p.revision, "credit_replenishment_plan", p.id)?;
        let mut version_cursor = 0;
        let mut latest: Option<PlanVersion> = None;
        let mut count = 0_i64;
        loop {
            let sql = format!(
                "SELECT id,CAST(version_no AS BIGINT) AS version_no,CAST(schema_version AS BIGINT) AS schema_version,mode,amount_picos,cap_amount_picos,interval_kind,timezone,effective_from,created_at FROM credit_replenishment_plan_version WHERE plan_id={} AND id>$1 ORDER BY id LIMIT 1",
                p.id
            );
            let Some(v) = source
                .load::<PlanVersion>("credit_replenishment_plan_version", &sql, version_cursor)?
                .into_iter()
                .next()
            else {
                break;
            };
            version_cursor = v.id;
            let invalid = |field| {
                PreparationError::new(
                    PreparationCode::InvalidValue,
                    "credit_replenishment_plan_version",
                    Some(v.id),
                    field,
                )
                .related(p.id)
            };
            if v.version_no <= 0 || v.schema_version != 1 {
                return Err(invalid("version_no/schema_version"));
            }
            safe_time(
                v.created_at,
                "credit_replenishment_plan_version",
                Some(v.id),
            )?;
            safe_time(
                v.effective_from,
                "credit_replenishment_plan_version",
                Some(v.id),
            )?;
            let mode: CreditReplenishmentMode =
                validate::parse_enum(&v.mode).map_err(|_| invalid("mode"))?;
            let interval: CreditReplenishmentInterval =
                validate::parse_enum(&v.interval_kind).map_err(|_| invalid("interval_kind"))?;
            let zone = v.timezone.parse().map_err(|_| invalid("timezone"))?;
            let terms = CreditTermsV2::try_new(mode, v.amount_picos, v.cap_amount_picos)
                .map_err(|_| invalid("terms"))?;
            CreditPlanVersionV2::try_new(
                v.id,
                p.user_id,
                CreditPlanRulesV2::new(terms, interval, zone),
                v.created_at,
            )
            .map_err(|_| invalid("ownership/configuration"))?;
            count = count
                .checked_add(1)
                .ok_or_else(|| invalid("version count"))?;
            if latest
                .as_ref()
                .is_none_or(|old| v.version_no > old.version_no)
            {
                latest = Some(v);
            }
        }
        let v = latest.ok_or_else(|| {
            PreparationError::new(
                PreparationCode::Ownership,
                "credit_replenishment_plan",
                Some(p.id),
                "missing saved version",
            )
        })?;
        on_source!(source,conn,{
            diesel::sql_query("INSERT INTO phase2_keep_credit_replenishment_plan VALUES($1,$2,$3,FALSE,NULL,NULL,$4,$5)")
            .bind::<BigInt,_>(p.user_id).bind::<BigInt,_>(v.id).bind::<BigInt,_>(revision).bind::<BigInt,_>(p.created_at).bind::<BigInt,_>(p.updated_at.max(now)).execute(*conn)
        }).map_err(|_|db("credit_replenishment_plan"))?;
        on_source!(source,conn,{
            diesel::sql_query("INSERT INTO phase2_keep_credit_replenishment_plan_version VALUES($1,$2,$3,$4,$5,$6,$7,$8)")
            .bind::<BigInt,_>(v.id).bind::<BigInt,_>(p.user_id).bind::<Text,_>(v.mode).bind::<BigInt,_>(v.amount_picos).bind::<Nullable<BigInt>,_>(v.cap_amount_picos).bind::<Text,_>(v.interval_kind).bind::<Text,_>(v.timezone).bind::<BigInt,_>(v.created_at).execute(*conn)
        }).map_err(|_|db("credit_replenishment_plan_version"))?;
        summary.reset_plans += 1;
        summary.removed_plan_versions += count - 1;
    }
    Ok(())
}
