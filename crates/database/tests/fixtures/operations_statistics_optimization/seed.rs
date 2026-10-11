//! Native V20 receipts, including real Cost V6 and settlement/ledger facts.
use super::{Shape, ids, scalar};
use cyder_database::{
    TestDatabase,
    terminal_v19::{BillingProfileSnapshotV17, TerminalRequestInputV19},
    terminal_v20::TerminalStoreV20,
};
use cyder_domain::{
    cost::{accounting::AccountingMode, rating::v6::*},
    credit::{
        AccountCurrency,
        settlement_v3::{CreditSettlementAccountV3, TerminalCreditSettlementDraftV3},
    },
    request_evidence::{
        RequestRecordId,
        v19::{EvidenceEnvelopeV19, EvidenceEnvelopeV19Input},
    },
    usage::v2::*,
};
use std::collections::BTreeMap;

pub async fn populate(
    database: TestDatabase,
    shape: Shape,
    requests: usize,
) -> (TestDatabase, Vec<i64>) {
    let (database, ids, _) = populate_observed(database, shape, requests).await;
    (database, ids)
}

pub async fn populate_observed(
    database: TestDatabase,
    shape: Shape,
    requests: usize,
) -> (TestDatabase, Vec<i64>, Vec<u64>) {
    let (database, ids, observed, _) =
        populate_observed_boundary(database, shape, requests, false, false).await;
    (database, ids, observed)
}

pub async fn populate_pinned25(
    database: TestDatabase,
    shape: Shape,
    requests: usize,
) -> (TestDatabase, Vec<i64>) {
    let (database, ids, _, _) =
        populate_observed_boundary(database, shape, requests, true, false).await;
    (database, ids)
}

pub async fn populate_with_template(
    database: TestDatabase,
    shape: Shape,
    requests: usize,
) -> (TestDatabase, Vec<i64>, TerminalRequestInputV19) {
    let (database, ids, _, template) =
        populate_observed_boundary(database, shape, requests, false, false).await;
    (database, ids, template)
}

/// Explicit phase diagnosis uses the same native writer and bounded inputs.
/// Instrumented times are not substituted for uninstrumented formal samples.
pub async fn terminal_diagnostic(sqlite: bool) {
    for pinned25 in [true, false] {
        for shape in [Shape::Dense, Shape::Sparse] {
            let (database, _, _, _) = populate_observed_boundary(
                super::fresh_database(sqlite).await,
                shape,
                1024,
                pinned25,
                true,
            )
            .await;
            if !pinned25 {
                crate::summary::audit(&database);
            }
            database.runtime().close_and_drain().await;
        }
    }
}

/// Diagnose the failing small workload without rerunning the 1024-request
/// matrix. The schema-25 boundary uses the current writer with summary disabled;
/// it is an overhead comparison, not the original performance baseline.
pub async fn terminal_dense32_diagnostic(sqlite: bool) {
    for pinned25 in [true, false] {
        for sample in 0..=5 {
            println!(
                "OPT_TERMINAL_PHASE_CONTEXT {}",
                serde_json::json!({
                    "schema_boundary": if pinned25 {25} else {26},
                    "shape":"dense", "requests":32, "sample":sample,
                    "warmup":sample==0, "diagnostic_only":true
                })
            );
            let (database, _, _, _) = populate_observed_boundary(
                super::fresh_database(sqlite).await,
                Shape::Dense,
                32,
                pinned25,
                true,
            )
            .await;
            let source = super::observe::source_digest(&database);
            if !pinned25 {
                crate::summary::audit(&database);
            }
            assert_eq!(super::observe::source_digest(&database), source);
            database.runtime().close_and_drain().await;
        }
    }
}

async fn populate_observed_boundary(
    database: TestDatabase,
    shape: Shape,
    requests: usize,
    pinned25: bool,
    diagnose_terminal: bool,
) -> (TestDatabase, Vec<i64>, Vec<u64>, TerminalRequestInputV19) {
    assert!(matches!(requests, 16 | 32 | 48 | 256 | 1024));
    let (database, template) = super::source_with_template_boundary(database, pinned25).await;
    let retained = ids(&database).len();
    assert!(retained < requests);
    let schema = crate::source_fixture::login::source_graph(&database);
    let cloner = ResourceCloner {
        columns: schema
            .into_iter()
            .map(|(name, (columns, _))| (name, columns))
            .collect(),
    };
    let mut terminal_us = Vec::with_capacity(requests - retained);
    let measurement = diagnose_terminal.then(cyder_database::runtime::DatabaseMeasurement::default);
    let mut phases = Vec::new();
    let wal_bytes = || sqlite_wal_bytes(&database);
    for index in 0..requests - retained {
        let mut input = template.clone();
        input.record_id = 10_000 + index as i64;
        let mut record = template.envelope.request_record().clone();
        record.request_id =
            RequestRecordId::parse(format!("20000000-0000-4000-8000-{:012}", input.record_id))
                .unwrap();
        let old_context = template.envelope.rating_context().unwrap();
        let mut context = old_context
            .components()
            .iter()
            .filter(|c| shape == Shape::Sparse || c.identity.role == UsageComponentRole::Primary)
            .cloned()
            .collect::<Vec<_>>();
        for (leaf, component) in context.iter_mut().enumerate() {
            if shape == Shape::Sparse {
                let base = 100_000 + index as i64 * 2 + leaf as i64;
                let old = component.clone();
                let model = base;
                let version = base + 10_000;
                let profile = base + 20_000;
                let profile_version = base + 30_000;
                let name = format!("bounded-model-{index}-{leaf}");
                let mode = AccountingMode::WalletAndCost;
                let mut sql = String::from("BEGIN;");
                sql.push_str(&cloner.clone_row(
                    "model",
                    old.identity.model_id,
                    &[
                        ("id", model.to_string()),
                        ("current_version_id", version.to_string()),
                        ("current_public_name", quote(&name)),
                        ("deleted_at", "NULL".into()),
                    ],
                ));
                sql.push_str(&cloner.clone_row(
                    "model_version",
                    old.identity.model_version_id,
                    &[
                        ("id", version.to_string()),
                        ("model_id", model.to_string()),
                        ("version_no", "1".into()),
                        ("public_name", quote(&name)),
                        ("default_image_tool_model_id", "NULL".into()),
                    ],
                ));
                sql.push_str(&cloner.clone_row(
                    "model_billing_profile",
                    old.profile.profile_id,
                    &[
                        ("id", profile.to_string()),
                        ("model_id", model.to_string()),
                        ("current_version_id", profile_version.to_string()),
                    ],
                ));
                sql.push_str(&cloner.clone_row(
                    "model_billing_profile_version",
                    old.profile.profile_version_id,
                    &[
                        ("id", profile_version.to_string()),
                        ("model_id", model.to_string()),
                        ("profile_id", profile.to_string()),
                        ("version_no", "1".into()),
                        ("billing_mode", quote(mode.as_str())),
                        (
                            "rate_card_id",
                            old.profile.rate_card_id.unwrap().to_string(),
                        ),
                    ],
                ));
                sql.push_str(&format!("INSERT INTO model_version_capability(model_version_id,capability) SELECT {version},capability FROM model_version_capability WHERE model_version_id={};COMMIT;", old.identity.model_version_id));
                database.execute_batch(sql).await.unwrap();
                component.identity = UsageComponentIdentity::new(
                    old.identity.component_id,
                    old.identity.role,
                    old.identity.scene,
                    old.identity.provider_id,
                    model,
                    version,
                    name,
                    old.identity.upstream_model_name.as_str(),
                )
                .unwrap();
                component.profile.model_id = model;
                component.profile.profile_id = profile;
                component.profile.profile_version_id = profile_version;
            }
        }

        record.execution.as_mut().unwrap().components =
            context.iter().map(|c| c.identity.clone()).collect();
        let usage = usage_with_identities(template.envelope.usage_fact(), &context);
        let rating = RatingContextV5::try_new(
            record.request_id.as_str(),
            old_context.pricing_at(),
            Some(old_context.account_currency().unwrap().clone()),
            context,
        )
        .unwrap();
        let cost = rate_cost_fact_v6(&usage, &rating).unwrap();
        let credit = TerminalCreditSettlementDraftV3::from_cost_fact(
            &cost,
            &rating,
            Some(CreditSettlementAccountV3 {
                api_key_id: record.api_key_id,
                credit_account_id: 70,
                account_currency: AccountCurrency::Usd,
            }),
        )
        .unwrap();
        input.billing_profiles = rating
            .components()
            .iter()
            .map(|c| BillingProfileSnapshotV17 {
                component_id: c.identity.component_id,
                profile_id: c.profile.profile_id,
                profile_version_id: c.profile.profile_version_id,
            })
            .collect();
        input.envelope = EvidenceEnvelopeV19::try_new(EvidenceEnvelopeV19Input {
            request_record: record,
            usage_fact: usage,
            rating_context: Some(rating),
            cost_fact: Some(cost),
            terminal_credit: credit,
            diagnostics: vec![],
            artifact_initial_manifests: vec![],
        })
        .unwrap();
        let native = crate::source_fixture::native(input, &database);
        let wal_before = diagnose_terminal.then(&wal_bytes).flatten();
        if let Some(measurement) = &measurement {
            measurement.reset();
            database
                .runtime()
                .set_test_measurement(Some(measurement.clone()));
        }
        let started = std::time::Instant::now();
        TerminalStoreV20::persist(&database, native).await.unwrap();
        let elapsed = super::resources::micros(started);
        terminal_us.push(elapsed);
        if let Some(measurement) = &measurement {
            database.runtime().set_test_measurement(None);
            let observed = measurement.snapshot();
            assert_eq!(observed.transaction_commits, 1);
            assert_eq!(observed.transaction_rollbacks, 0);
            assert_eq!(observed.query_errors, 0);
            phases.push(serde_json::json!({
                "record_id": 10_000 + index, "wall_us":elapsed,
                "database":observed, "wal_bytes_before":wal_before,
                "wal_bytes_after":wal_bytes()
            }));
        }
    }
    assert_eq!(
        scalar(&database, "SELECT COUNT(*) AS value FROM request_record") as usize,
        requests
    );
    let ids = ids(&database);
    if diagnose_terminal {
        println!(
            "OPT_TERMINAL_PHASE {}",
            serde_json::json!({
                "backend":if database.backend()==cyder_database::runtime::DatabaseBackendKind::Sqlite {"sqlite"} else {"postgres17"},
                "shape":shape, "schema_boundary":if pinned25 {25} else {26},
                "requests":requests, "diagnostic_only":true,
                "measurement_overhead":"Diesel event counters enabled only during each native persist; no SQL or binds retained",
                "wal_note":"File size only, no checkpoint invoked; size cannot prove a checkpoint caused latency",
                "phase_samples":phases
            })
        );
    }
    (database, ids, terminal_us, template)
}

fn sqlite_wal_bytes(database: &TestDatabase) -> Option<u64> {
    (database.backend() == cyder_database::runtime::DatabaseBackendKind::Sqlite)
        .then(|| {
            std::fs::metadata(format!("{}-wal", database.database_url()))
                .ok()
                .map(|m| m.len())
        })
        .flatten()
}

fn usage_with_identities(
    source: &RequestUsageFact,
    context: &[ComponentRatingContextV5],
) -> RequestUsageFact {
    let mut request = RequestUsageObservation::default();
    for identity in context.iter().map(|c| &c.identity) {
        let old = source
            .components()
            .iter()
            .find(|c| c.identity().component_id == identity.component_id)
            .unwrap();
        let mut observation =
            UsageComponentObservation::new(identity.clone(), old.producer_profile()).unwrap();
        for quantity in old.quantities() {
            match quantity.value {
                UsageQuantityValue::Known {
                    quantity: value,
                    source,
                } => observation
                    .observe_quantity(
                        quantity.key,
                        value,
                        source,
                        quantity.accounting_role,
                        UsageObservationSemantics::TerminalAbsolute,
                    )
                    .unwrap(),
                UsageQuantityValue::Unknown { reason } => observation
                    .mark_unknown(quantity.key, quantity.accounting_role, reason)
                    .unwrap(),
                UsageQuantityValue::NotApplicable => observation
                    .mark_not_applicable(quantity.key, quantity.accounting_role)
                    .unwrap(),
            }
        }
        for image in old.image_results() {
            observation
                .observe_image_result(
                    image.identity.clone(),
                    image.class,
                    image.source,
                    image.spec.clone(),
                    image.upstream_produced,
                    image.downstream_materialized,
                )
                .unwrap();
        }
        assert_eq!(old.finality(), UsageFactFinality::Final);
        observation.observe_terminal();
        request.add_component(observation).unwrap();
    }
    request.freeze(UsageFactFinality::Final).unwrap()
}

struct ResourceCloner {
    columns: BTreeMap<String, Vec<String>>,
}
impl ResourceCloner {
    fn clone_row(&self, table: &str, source: i64, replacements: &[(&str, String)]) -> String {
        let columns = &self.columns[table];
        let values = columns
            .iter()
            .map(|column| {
                replacements
                    .iter()
                    .find(|(name, _)| name == column)
                    .map_or_else(|| format!("t.\"{column}\""), |(_, value)| value.clone())
            })
            .collect::<Vec<_>>()
            .join(",");
        format!(
            "INSERT INTO {table}({}) SELECT {values} FROM {table} t WHERE t.id={source};",
            columns.join(",")
        )
    }
}
fn quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "''"))
}
