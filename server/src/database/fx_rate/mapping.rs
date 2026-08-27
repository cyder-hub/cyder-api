use std::collections::BTreeMap;

use sha2::{Digest, Sha256};

use super::*;
use crate::database::fx::{FxRateFactRow, FxRateObservationRow, FxRateSourceStateRow};

#[derive(Clone)]
pub(super) struct PreparedObservation {
    pub(super) candidate: FxObservationCandidate,
    pub(super) database_provider: FxRateProvider,
    pub(super) database_provider_date: NaiveDate,
    pub(super) published_at: i64,
    pub(super) fetched_at: i64,
    pub(super) effective_at: i64,
    pub(super) identity_fingerprint: String,
    pub(super) raw_sha256: Option<String>,
    pub(super) manual_reason: Option<String>,
}

impl PreparedObservation {
    pub(super) fn automatic(input: FxAutomaticObservationInput) -> Self {
        let provider = input
            .candidate
            .provider()
            .expect("automatic candidate constructor requires a provider");
        let provider_date = input
            .candidate
            .provider_date()
            .expect("automatic candidate constructor requires a provider date");
        let identity_fingerprint = automatic_identity_fingerprint(
            provider,
            provider_date,
            input.candidate.server_local_date(),
            &input.source_fingerprint,
        );
        Self {
            fetched_at: input.candidate.observed_at_ms(),
            candidate: input.candidate,
            database_provider: provider,
            database_provider_date: provider_date,
            published_at: input.published_at,
            effective_at: input.effective_at,
            identity_fingerprint,
            raw_sha256: input.raw_sha256,
            manual_reason: None,
        }
    }

    pub(super) fn manual(input: FxManualObservationInput) -> Self {
        let observed_at = input.candidate.observed_at_ms();
        let server_local_date = input.candidate.server_local_date();
        Self {
            candidate: input.candidate,
            // The R7.6 schema has one provider registry entry. The MANUAL kind is
            // the authoritative source discriminator; this column remains the
            // configured automatic adapter identity for schema parity.
            database_provider: FxRateProvider::Ecb,
            database_provider_date: server_local_date,
            published_at: observed_at,
            fetched_at: observed_at,
            effective_at: observed_at,
            identity_fingerprint: manual_identity_fingerprint(input.operation_id),
            raw_sha256: None,
            manual_reason: Some(input.reason),
        }
    }

    pub(super) fn equivalent_to(&self, persisted: &PersistedFxRateObservation) -> bool {
        match self.candidate.kind() {
            FxObservationKind::Automatic => {
                self.database_provider == persisted.database_provider
                    && self.database_provider_date == persisted.database_provider_date
                    && self.identity_fingerprint == persisted.identity_fingerprint
                    && self.manual_reason == persisted.manual_reason
                    && self.candidate.provider() == persisted.candidate.provider()
                    && self.candidate.provider_date() == persisted.candidate.provider_date()
                    && self.candidate.server_local_date() == persisted.candidate.server_local_date()
                    && self.candidate.facts() == persisted.candidate.facts()
            }
            FxObservationKind::Manual => {
                self.database_provider == persisted.database_provider
                    && self.identity_fingerprint == persisted.identity_fingerprint
                    && self.manual_reason == persisted.manual_reason
                    && self.candidate.facts() == persisted.candidate.facts()
            }
        }
    }
}

pub(super) fn source_state_after_success(
    current: &FxRateSourceStateRow,
    prepared: &PreparedObservation,
) -> Result<FxRateSourceStateRow, FxRateRepositoryError> {
    let revision = next_source_revision(current.revision)?;
    match prepared.candidate.kind() {
        FxObservationKind::Automatic => {
            ensure_automatic_source_accepts(current, prepared.database_provider)?;
            Ok(FxRateSourceStateRow {
                id: 1,
                automatic_enabled: true,
                active_provider: prepared.database_provider,
                pending_provider: None,
                manual_override: false,
                revision,
                last_attempt_at: Some(
                    prepared
                        .fetched_at
                        .max(current.last_attempt_at.unwrap_or_default()),
                ),
                last_success_at: Some(
                    prepared
                        .fetched_at
                        .max(current.last_success_at.unwrap_or_default()),
                ),
                last_error_code: None,
                updated_at: prepared.fetched_at.max(current.updated_at),
            })
        }
        FxObservationKind::Manual => Ok(FxRateSourceStateRow {
            id: 1,
            automatic_enabled: false,
            active_provider: current.active_provider,
            pending_provider: None,
            manual_override: true,
            revision,
            last_attempt_at: current.last_attempt_at,
            last_success_at: Some(
                prepared
                    .fetched_at
                    .max(current.last_success_at.unwrap_or_default()),
            ),
            last_error_code: None,
            updated_at: prepared.fetched_at.max(current.updated_at),
        }),
    }
}

pub(super) fn ensure_automatic_source_accepts(
    current: &FxRateSourceStateRow,
    provider: FxRateProvider,
) -> Result<(), FxRateRepositoryError> {
    if !current.automatic_enabled {
        return Err(FxRateRepositoryError::AutomaticSourceDisabled);
    }
    if current.active_provider != provider && current.pending_provider != Some(provider) {
        return Err(FxRateRepositoryError::SourceProviderConflict);
    }
    Ok(())
}

pub(super) fn next_source_revision(revision: i64) -> Result<i64, FxRateRepositoryError> {
    revision
        .checked_add(1)
        .ok_or_else(|| integrity("FX source state revision is exhausted"))
}

pub(super) fn decode_source_state(
    row: FxRateSourceStateRow,
) -> Result<PersistedFxRateSourceState, FxRateRepositoryError> {
    if row.id != 1
        || row.revision < 0
        || row.updated_at < 0
        || row.last_attempt_at.is_some_and(|value| value < 0)
        || row.last_success_at.is_some_and(|value| value < 0)
        || row
            .last_error_code
            .as_deref()
            .is_some_and(|value| value.is_empty() || value.len() > 64)
        || row
            .pending_provider
            .is_some_and(|provider| provider == row.active_provider)
    {
        return Err(integrity("FX source singleton contains invalid state"));
    }
    Ok(PersistedFxRateSourceState {
        automatic_enabled: row.automatic_enabled,
        active_provider: row.active_provider,
        pending_provider: row.pending_provider,
        manual_override: row.manual_override,
        revision: row.revision,
        last_attempt_at: row.last_attempt_at,
        last_success_at: row.last_success_at,
        last_error_code: row.last_error_code,
        updated_at: row.updated_at,
    })
}

pub(super) fn snapshot_from_observation(
    source_currency: CurrencyCode,
    account_currency: CurrencyCode,
    ratio: FxRatio,
    derivation: Option<FxRateDerivation>,
    readiness_anchor_only: bool,
    observation: PersistedFxRateObservation,
) -> Result<FxRateSnapshot, FxRateRepositoryError> {
    let fact = if readiness_anchor_only {
        observation
            .facts
            .iter()
            .max_by_key(|fact| (fact.effective_at, fact.id))
    } else {
        observation.facts.iter().find(|fact| {
            fact.candidate.pair().base() == &source_currency
                && fact.candidate.pair().quote() == &account_currency
                && fact.candidate.ratio() == ratio
        })
    }
    .ok_or_else(|| integrity("resolved FX observation contains no selected fact"))?;
    Ok(FxRateSnapshot {
        source_currency,
        account_currency,
        ratio,
        fact_id: fact.id,
        observation_id: observation.id,
        derivation,
        readiness_anchor_only,
        provider: observation.database_provider,
        provider_date: observation.database_provider_date,
        published_at: observation.published_at,
        fetched_at: observation.fetched_at,
        effective_at: fact.effective_at,
        created_at: observation.created_at,
    })
}

pub(super) fn encode_observation(
    observation_id: i64,
    fact_ids: &[i64],
    prepared: &PreparedObservation,
) -> Result<(FxRateObservationRow, Vec<FxRateFactRow>), FxRateRepositoryError> {
    if fact_ids.len() != prepared.candidate.facts().len() {
        return Err(integrity("FX fact ID allocation length mismatch"));
    }
    let provider_date = prepared.database_provider_date.to_string();
    let created_at = prepared.fetched_at;
    let parent = FxRateObservationRow {
        id: observation_id,
        kind: prepared.candidate.kind(),
        provider: prepared.database_provider,
        provider_date: provider_date.clone(),
        published_at: prepared.published_at,
        fetched_at: prepared.fetched_at,
        effective_at: prepared.effective_at,
        server_local_date: prepared.candidate.server_local_date().to_string(),
        fingerprint: prepared.identity_fingerprint.clone(),
        raw_sha256: prepared.raw_sha256.clone(),
        manual_reason: prepared.manual_reason.clone(),
        created_at,
    };
    let facts = prepared
        .candidate
        .facts()
        .iter()
        .enumerate()
        .map(|(ordinal, candidate)| {
            let parent_ids = candidate
                .parent_ordinals()
                .iter()
                .map(|ordinal| {
                    fact_ids
                        .get(usize::from(*ordinal))
                        .copied()
                        .ok_or_else(|| integrity("FX parent ordinal is out of bounds"))
                })
                .collect::<Result<Vec<_>, _>>()?;
            let fingerprint = fact_fingerprint(&prepared.identity_fingerprint, ordinal, candidate);
            Ok(FxRateFactRow {
                id: fact_ids[ordinal],
                observation_id,
                base_currency: candidate.pair().base().to_string(),
                quote_currency: candidate.pair().quote().to_string(),
                rate_numerator: candidate.ratio().numerator(),
                rate_denominator: candidate.ratio().denominator(),
                derivation: candidate.derivation(),
                parent_fact_id_a: parent_ids.first().copied(),
                parent_fact_id_b: parent_ids.get(1).copied(),
                provider_date: provider_date.clone(),
                published_at: prepared.published_at,
                effective_at: prepared.effective_at,
                fingerprint,
                created_at,
            })
        })
        .collect::<Result<Vec<_>, FxRateRepositoryError>>()?;
    Ok((parent, facts))
}

pub(super) fn decode_observation(
    parent: FxRateObservationRow,
    facts: Vec<FxRateFactRow>,
) -> Result<PersistedFxRateObservation, FxRateRepositoryError> {
    validate_fact_count(facts.len()).map_err(|_| {
        integrity(format!(
            "FX observation {} has an out-of-bounds fact count",
            parent.id
        ))
    })?;
    validate_sha256("observation identity fingerprint", &parent.fingerprint).map_err(|_| {
        integrity(format!(
            "FX observation {} has invalid fingerprint",
            parent.id
        ))
    })?;
    if let Some(raw_sha256) = &parent.raw_sha256 {
        validate_sha256("raw response fingerprint", raw_sha256)
            .map_err(|_| integrity(format!("FX observation {} has invalid raw hash", parent.id)))?;
    }
    if parent.id <= 0
        || parent.published_at < 0
        || parent.fetched_at < 0
        || parent.published_at > parent.fetched_at
        || parent.effective_at < 0
        || parent.created_at < 0
        || parent.created_at != parent.fetched_at
    {
        return Err(integrity(format!(
            "FX observation {} has invalid timestamps",
            parent.id
        )));
    }
    let provider_date = parse_date(&parent.provider_date, "provider date")?;
    let server_local_date = parse_date(&parent.server_local_date, "server local date")?;
    let manual_reason = match parent.kind {
        FxObservationKind::Automatic => {
            if parent.manual_reason.is_some() {
                return Err(integrity(format!(
                    "automatic FX observation {} has a manual reason",
                    parent.id
                )));
            }
            None
        }
        FxObservationKind::Manual => {
            if parent.raw_sha256.is_some() {
                return Err(integrity(format!(
                    "manual FX observation {} has a raw response hash",
                    parent.id
                )));
            }
            let reason = parent.manual_reason.as_deref().unwrap_or_default();
            let trimmed = reason.trim();
            if trimmed != reason || !(1..=500).contains(&reason.chars().count()) {
                return Err(integrity(format!(
                    "manual FX observation {} has an invalid reason",
                    parent.id
                )));
            }
            Some(reason.to_string())
        }
    };

    let mut id_to_ordinal = BTreeMap::<i64, u16>::new();
    let mut persisted_facts = Vec::with_capacity(facts.len());
    let mut candidates = Vec::with_capacity(facts.len());
    for (ordinal, fact) in facts.into_iter().enumerate() {
        if fact.observation_id != parent.id
            || fact.id <= 0
            || fact.provider_date != parent.provider_date
            || fact.published_at != parent.published_at
            || fact.effective_at != parent.effective_at
            || fact.created_at != parent.created_at
        {
            return Err(integrity(format!(
                "FX fact {} disagrees with observation {} metadata",
                fact.id, parent.id
            )));
        }
        let pair = FxRatePair::try_new(
            CurrencyCode::parse(&fact.base_currency)
                .map_err(|_| integrity(format!("FX fact {} has invalid base currency", fact.id)))?,
            CurrencyCode::parse(&fact.quote_currency).map_err(|_| {
                integrity(format!("FX fact {} has invalid quote currency", fact.id))
            })?,
        )
        .map_err(|_| integrity(format!("FX fact {} has an invalid pair", fact.id)))?;
        let ratio = FxRatio::try_new(fact.rate_numerator, fact.rate_denominator)
            .map_err(|_| integrity(format!("FX fact {} has an invalid ratio", fact.id)))?;
        if ratio.numerator() != fact.rate_numerator || ratio.denominator() != fact.rate_denominator
        {
            return Err(integrity(format!(
                "FX fact {} ratio is not gcd-normalized",
                fact.id
            )));
        }
        let parent_fact_ids = [fact.parent_fact_id_a, fact.parent_fact_id_b]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>();
        let parent_ordinals = parent_fact_ids
            .iter()
            .map(|parent_id| {
                id_to_ordinal.get(parent_id).copied().ok_or_else(|| {
                    integrity(format!(
                        "FX fact {} references a parent outside its earlier observation facts",
                        fact.id
                    ))
                })
            })
            .collect::<Result<Vec<_>, _>>()?;
        let candidate = FxFactCandidate::try_new(pair, ratio, fact.derivation, parent_ordinals)
            .map_err(|_| {
                integrity(format!(
                    "FX fact {} has invalid derivation parents",
                    fact.id
                ))
            })?;
        let expected_fingerprint = fact_fingerprint(&parent.fingerprint, ordinal, &candidate);
        if fact.fingerprint != expected_fingerprint {
            return Err(integrity(format!(
                "FX fact {} fingerprint does not match canonical content",
                fact.id
            )));
        }
        let ordinal = u16::try_from(ordinal)
            .map_err(|_| integrity("FX observation fact ordinal exceeds u16"))?;
        id_to_ordinal.insert(fact.id, ordinal);
        candidates.push(candidate.clone());
        persisted_facts.push(PersistedFxRateFact {
            id: fact.id,
            observation_id: fact.observation_id,
            candidate,
            parent_fact_ids,
            provider_date,
            published_at: fact.published_at,
            effective_at: fact.effective_at,
            fingerprint: fact.fingerprint,
            created_at: fact.created_at,
        });
    }
    let candidate = match parent.kind {
        FxObservationKind::Automatic => FxObservationCandidate::automatic(
            parent.provider,
            provider_date,
            server_local_date,
            parent.fetched_at,
            candidates,
        ),
        FxObservationKind::Manual => FxObservationCandidate::manual_with_facts(
            server_local_date,
            parent.fetched_at,
            candidates,
        ),
    }
    .map_err(|_| integrity(format!("FX observation {} candidate is invalid", parent.id)))?;
    Ok(PersistedFxRateObservation {
        id: parent.id,
        candidate,
        database_provider: parent.provider,
        database_provider_date: provider_date,
        published_at: parent.published_at,
        fetched_at: parent.fetched_at,
        effective_at: parent.effective_at,
        identity_fingerprint: parent.fingerprint,
        raw_sha256: parent.raw_sha256,
        manual_reason,
        created_at: parent.created_at,
        facts: persisted_facts,
    })
}

pub(super) fn validate_fact_count(count: usize) -> Result<(), FxRateRepositoryError> {
    if count == 0 || count > MAX_FX_FACTS_PER_OBSERVATION {
        return Err(FxRateRepositoryError::InvalidObservation(
            "FX observation fact count is outside the bounded repository range",
        ));
    }
    Ok(())
}

pub(super) fn validate_sha256(
    label: &'static str,
    value: &str,
) -> Result<(), FxRateRepositoryError> {
    if value.len() != 64
        || !value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    {
        return Err(FxRateRepositoryError::InvalidObservation(label));
    }
    Ok(())
}

fn parse_date(value: &str, label: &'static str) -> Result<NaiveDate, FxRateRepositoryError> {
    let parsed = NaiveDate::parse_from_str(value, "%Y-%m-%d")
        .map_err(|_| integrity(format!("persisted FX {label} is invalid")))?;
    if parsed.to_string() != value {
        return Err(integrity(format!("persisted FX {label} is not canonical")));
    }
    Ok(parsed)
}

fn automatic_identity_fingerprint(
    provider: FxRateProvider,
    provider_date: NaiveDate,
    server_local_date: NaiveDate,
    source_fingerprint: &str,
) -> String {
    sha256(&format!(
        "fx-observation-key:v1\nsource-instance:1\nkind:AUTOMATIC\nprovider:{}\nprovider-date:{provider_date}\nserver-local-date:{server_local_date}\nsource-fingerprint:{source_fingerprint}",
        provider_name(provider),
    ))
}

fn manual_identity_fingerprint(operation_id: Uuid) -> String {
    sha256(&format!(
        "fx-observation-key:v1\nsource-instance:1\nkind:MANUAL\noperation-id:{operation_id}"
    ))
}

pub(super) fn fact_fingerprint(
    observation_fingerprint: &str,
    ordinal: usize,
    candidate: &FxFactCandidate,
) -> String {
    let parents = candidate
        .parent_ordinals()
        .iter()
        .map(u16::to_string)
        .collect::<Vec<_>>()
        .join(",");
    sha256(&format!(
        "fx-fact:v1\nobservation:{observation_fingerprint}\nordinal:{ordinal}\nbase:{}\nquote:{}\nnumerator:{}\ndenominator:{}\nderivation:{}\nparents:{parents}",
        candidate.pair().base(),
        candidate.pair().quote(),
        candidate.ratio().numerator(),
        candidate.ratio().denominator(),
        derivation_name(candidate.derivation()),
    ))
}

fn sha256(value: &str) -> String {
    format!("{:x}", Sha256::digest(value.as_bytes()))
}

const fn provider_name(provider: FxRateProvider) -> &'static str {
    match provider {
        FxRateProvider::Ecb => "ECB",
    }
}

const fn derivation_name(derivation: FxRateDerivation) -> &'static str {
    match derivation {
        FxRateDerivation::Direct => "DIRECT",
        FxRateDerivation::Inverse => "INVERSE",
        FxRateDerivation::Triangulated => "TRIANGULATED",
    }
}
