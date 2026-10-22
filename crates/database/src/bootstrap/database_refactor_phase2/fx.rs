//! The selected Source28 observation is decoded only inside this frozen upgrade
//! boundary. Target rows contain no graph, runtime timestamps or legacy hash.
use super::source::{db, on_source};
use super::*;
use cyder_domain::{
    cost::rate_card::CurrencyCode,
    enums::{FxObservationKind, FxRateDerivation, FxRateProvider},
    fx::{
        FxFactCandidate, FxObservationCandidate, FxRatePair, FxRatio,
        v2::{FxFactCandidateV2, FxRateFactV2, FxSourceV2},
    },
    system_setting::{SystemSetting, SystemSettingValue},
};
use diesel::{
    QueryableByName, RunQueryDsl,
    sql_types::{BigInt, Binary, Bool, Nullable, Text},
};
use std::collections::BTreeMap;

#[derive(QueryableByName)]
struct State {
    #[diesel(sql_type=BigInt)]
    id: i64,
    #[diesel(sql_type=Bool)]
    automatic_enabled: bool,
    #[diesel(sql_type=BigInt)]
    revision: i64,
    #[diesel(sql_type=BigInt)]
    updated_at: i64,
}
#[derive(QueryableByName)]
struct Fact {
    #[diesel(sql_type=BigInt)]
    id: i64,
    #[diesel(sql_type=BigInt)]
    observation_id: i64,
    #[diesel(sql_type=BigInt)]
    ordinal: i64,
    #[diesel(sql_type=Text)]
    base_currency: String,
    #[diesel(sql_type=Text)]
    quote_currency: String,
    #[diesel(sql_type=BigInt)]
    rate_numerator: i64,
    #[diesel(sql_type=BigInt)]
    rate_denominator: i64,
    #[diesel(sql_type=Text)]
    derivation: String,
    #[diesel(sql_type=Nullable<BigInt>)]
    parent_fact_id_a: Option<i64>,
    #[diesel(sql_type=Nullable<BigInt>)]
    parent_fact_id_b: Option<i64>,
    #[diesel(sql_type=BigInt)]
    effective_at: i64,
}
#[derive(QueryableByName)]
struct Observation {
    #[diesel(sql_type=BigInt)]
    id: i64,
    #[diesel(sql_type=Text)]
    kind: String,
    #[diesel(sql_type=Nullable<Text>)]
    provider: Option<String>,
    #[diesel(sql_type=Nullable<Text>)]
    provider_date: Option<String>,
    #[diesel(sql_type=Nullable<BigInt>)]
    published_at: Option<i64>,
    #[diesel(sql_type=BigInt)]
    observed_at: i64,
    #[diesel(sql_type=Text)]
    server_local_date: String,
    #[diesel(sql_type=Binary)]
    idempotency_sha256: Vec<u8>,
    #[diesel(sql_type=Nullable<Binary>)]
    raw_sha256: Option<Vec<u8>>,
    #[diesel(sql_type=Nullable<Text>)]
    manual_reason: Option<String>,
}
const FACT_FIELDS: &str = "id,observation_id,CAST(ordinal AS BIGINT) AS ordinal,base_currency,quote_currency,rate_numerator,rate_denominator,derivation,parent_fact_id_a,parent_fact_id_b,effective_at";
fn bad(id: i64, field: &str) -> PreparationError {
    PreparationError::new(
        PreparationCode::InvalidValue,
        "fx_rate_fact",
        Some(id),
        field,
    )
}

pub(crate) fn stage(
    source: &mut SourceConnection<'_>,
    now: i64,
    report: &mut PreparationSummary,
) -> Result {
    let state=source.query::<State>("fx_rate_source_state","SELECT CAST(id AS BIGINT) AS id,automatic_enabled,revision,updated_at FROM fx_rate_source_state")?;
    let [state] = state.as_slice() else {
        return Err(bad(0, "source singleton"));
    };
    if state.id != 1 || state.revision < 0 {
        return Err(bad(0, "source identity/revision"));
    }
    safe_time(state.updated_at, "fx_rate_source_state", Some(1))?;
    let setting = SystemSetting::initialize(
        SystemSettingValue::FxAutomaticEnabled(state.automatic_enabled),
        state.updated_at.max(now),
    )
    .map_err(|_| bad(0, "independent boolean setting"))?;
    on_source!(source,conn,{
        diesel::sql_query("INSERT INTO phase2_keep_system_setting(setting_key,value_json,schema_version,revision,updated_at) VALUES('fx.automatic_enabled',$1,1,0,$2)").bind::<Text,_>(setting.value().canonical_json()).bind::<BigInt,_>(setting.updated_at()).execute(*conn)
    }).map_err(|_|db("system_setting"))?;
    source.execute("fx_rate_fact","CREATE TEMP TABLE phase2_keep_fx_rate_fact AS SELECT id,base_currency,quote_currency,rate_numerator,rate_denominator,CAST('' AS TEXT) AS source,CAST(NULL AS TEXT) AS provider_date,CAST(NULL AS TEXT) AS manual_reason,effective_at FROM fx_rate_fact WHERE 1=0")?;
    let sql = format!(
        "SELECT {FACT_FIELDS} FROM fx_rate_fact WHERE base_currency='USD' AND quote_currency='CNY' AND effective_at<={now} ORDER BY effective_at DESC,id DESC LIMIT 1"
    );
    let Some(selected) = source
        .query::<Fact>("fx_rate_fact", &sql)?
        .into_iter()
        .next()
    else {
        return Ok(());
    };
    let obs_id = selected.observation_id;
    let blob = source.bytes("idempotency_sha256");
    let raw = source.bytes("raw_sha256");
    let reason = source.bytes("manual_reason");
    if let Some(bound)=source.load::<ObservationBounds>("fx_rate_observation",&format!("SELECT id FROM fx_rate_observation WHERE id=$1 AND ({blob}<>32 OR (raw_sha256 IS NOT NULL AND {raw}<>32) OR {reason}>2000 OR length(kind)>16 OR length(provider)>16 OR length(provider_date)>16 OR length(server_local_date)>16)"),obs_id)?.first() {return Err(bad(selected.id,"bounded source metadata/digests").related(bound.id));}
    if let Some(bound)=source.load::<ObservationBounds>("fx_rate_fact","SELECT id FROM fx_rate_fact WHERE observation_id=$1 AND (length(base_currency)<>3 OR length(quote_currency)<>3 OR length(derivation)>16) LIMIT 1",obs_id)?.first(){return Err(bad(bound.id,"bounded source graph labels"));}
    let obs=source.load::<Observation>("fx_rate_observation","SELECT id,kind,provider,provider_date,published_at,observed_at,server_local_date,idempotency_sha256,raw_sha256,manual_reason FROM fx_rate_observation WHERE id=$1",obs_id)?.into_iter().next().ok_or_else(||bad(selected.id,"observation missing"))?;
    let graph=source.load::<Fact>("fx_rate_fact",&format!("SELECT {FACT_FIELDS} FROM fx_rate_fact WHERE observation_id=$1 ORDER BY ordinal LIMIT 11"),obs_id)?;
    validate_selected(&selected, &obs, graph)?;
    let source_kind = match obs.kind.as_str() {
        "AUTOMATIC" => FxSourceV2::Ecb,
        "MANUAL" => FxSourceV2::Manual,
        _ => return Err(bad(selected.id, "source")),
    };
    let provider_date = obs
        .provider_date
        .as_deref()
        .map(|d| date(d, selected.id))
        .transpose()?;
    let candidate = FxFactCandidateV2::from_storage(
        FxRatio::try_new(selected.rate_numerator, selected.rate_denominator)
            .map_err(|_| bad(selected.id, "ratio"))?,
        source_kind,
        provider_date,
        obs.manual_reason.as_deref(),
    )
    .map_err(|_| bad(selected.id, "new source contract"))?;
    let fact = FxRateFactV2::try_new(selected.id, candidate, selected.effective_at)
        .map_err(|_| bad(selected.id, "fact identity/time"))?;
    let row = crate::fx_rate::v2::FxRateFactRowV2::from(&fact);
    on_source!(source, conn, {
        diesel::sql_query("INSERT INTO phase2_keep_fx_rate_fact VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9)")
            .bind::<BigInt, _>(row.id)
            .bind::<Text, _>(row.base_currency)
            .bind::<Text, _>(row.quote_currency)
            .bind::<BigInt, _>(row.rate_numerator)
            .bind::<BigInt, _>(row.rate_denominator)
            .bind::<Text, _>(row.source)
            .bind::<Nullable<Text>, _>(row.provider_date)
            .bind::<Nullable<Text>, _>(row.manual_reason)
            .bind::<BigInt, _>(row.effective_at)
            .execute(*conn)
    })
    .map_err(|_| db("fx_rate_fact"))?;
    report.retained_fx_fact_id = Some(fact.id());
    Ok(())
}
#[derive(QueryableByName)]
struct ObservationBounds {
    #[diesel(sql_type=BigInt)]
    id: i64,
}
fn date(s: &str, id: i64) -> Result<chrono::NaiveDate> {
    let d = chrono::NaiveDate::parse_from_str(s, "%Y-%m-%d").map_err(|_| bad(id, "date"))?;
    if d.to_string() != s {
        return Err(bad(id, "canonical date"));
    }
    Ok(d)
}
fn validate_selected(selected: &Fact, obs: &Observation, graph: Vec<Fact>) -> Result {
    let id = selected.id;
    safe_time(selected.effective_at, "fx_rate_fact", Some(id))?;
    safe_time(obs.observed_at, "fx_rate_observation", Some(obs.id))?;
    let kind: FxObservationKind = validate::parse_enum(&obs.kind).map_err(|_| bad(id, "kind"))?;
    let expected = match kind {
        FxObservationKind::Automatic => 10,
        FxObservationKind::Manual => 2,
    };
    if obs.id != selected.observation_id
        || graph.len() != expected
        || obs.idempotency_sha256.len() != 32
    {
        return Err(bad(id, "selected source graph"));
    }
    let mut ids = BTreeMap::new();
    let mut candidates = Vec::new();
    let mut found = false;
    for (ordinal, f) in graph.into_iter().enumerate() {
        if f.id <= 0
            || f.ordinal != ordinal as i64
            || f.observation_id != obs.id
            || f.effective_at != selected.effective_at
        {
            return Err(bad(id, "source graph identity/time"));
        }
        found |= f.id == selected.id;
        let ratio = FxRatio::try_new(f.rate_numerator, f.rate_denominator)
            .map_err(|_| bad(id, "source ratio"))?;
        if ratio.numerator() != f.rate_numerator || ratio.denominator() != f.rate_denominator {
            return Err(bad(id, "unnormalized source ratio"));
        }
        let derivation: FxRateDerivation =
            validate::parse_enum(&f.derivation).map_err(|_| bad(id, "source derivation"))?;
        let parents = [f.parent_fact_id_a, f.parent_fact_id_b]
            .into_iter()
            .flatten()
            .map(|p| ids.get(&p).copied().ok_or_else(|| bad(id, "source parent")))
            .collect::<Result<Vec<_>>>()?;
        let pair = FxRatePair::try_new(
            CurrencyCode::parse(&f.base_currency).map_err(|_| bad(id, "base currency"))?,
            CurrencyCode::parse(&f.quote_currency).map_err(|_| bad(id, "quote currency"))?,
        )
        .map_err(|_| bad(id, "pair"))?;
        candidates.push(
            FxFactCandidate::try_new(pair, ratio, derivation, parents)
                .map_err(|_| bad(id, "source graph formula"))?,
        );
        ids.insert(f.id, ordinal as u16);
    }
    if !found {
        return Err(bad(id, "selected fact absent from graph"));
    }
    let local = date(&obs.server_local_date, id)?;
    let hash: [u8; 32] = obs
        .idempotency_sha256
        .as_slice()
        .try_into()
        .map_err(|_| bad(id, "source digest"))?;
    match kind {
        FxObservationKind::Automatic => {
            let provider: FxRateProvider =
                validate::parse_enum(obs.provider.as_deref().ok_or_else(|| bad(id, "provider"))?)
                    .map_err(|_| bad(id, "provider"))?;
            let provider_date = date(
                obs.provider_date
                    .as_deref()
                    .ok_or_else(|| bad(id, "provider date"))?,
                id,
            )?;
            if obs.manual_reason.is_some()
                || obs.raw_sha256.as_ref().is_none_or(|h| h.len() != 32)
                || obs
                    .published_at
                    .is_none_or(|t| t < 0 || t > obs.observed_at)
            {
                return Err(bad(id, "automatic metadata"));
            }
            let candidate = FxObservationCandidate::automatic(
                provider,
                provider_date,
                local,
                obs.observed_at,
                candidates,
            )
            .map_err(|_| bad(id, "automatic graph"))?;
            if candidate.business_sha256() != &hash {
                return Err(PreparationError::new(
                    PreparationCode::InvalidDigest,
                    "fx_rate_observation",
                    Some(obs.id),
                    "business digest",
                ));
            }
        }
        FxObservationKind::Manual => {
            if obs.provider.is_some()
                || obs.provider_date.is_some()
                || obs.published_at.is_some()
                || obs.raw_sha256.is_some()
                || obs
                    .manual_reason
                    .as_ref()
                    .is_none_or(|s| s.trim() != s || s.is_empty() || s.chars().count() > 500)
            {
                return Err(bad(id, "manual metadata"));
            }
            FxObservationCandidate::manual_with_facts(local, obs.observed_at, candidates, hash)
                .map_err(|_| bad(id, "manual graph"))?;
        }
    }
    Ok(())
}
