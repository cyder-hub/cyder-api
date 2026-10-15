#[path = "fixtures/home_usage_accounting/mod.rs"]
#[allow(dead_code)]
mod fixture;
#[path = "fixtures/accounting_transition/mod.rs"]
#[allow(dead_code)]
mod transition;

use cyder_database::{
    TestDatabase,
    catalog_v2::accounting_historical::SourceAccountingRepository as CatalogV2Repository,
    source27_query_v2::QueryV2Repository,
    terminal_v18::TerminalRequestInputV18,
    terminal_v19::{
        BillingProfileSnapshotV17, TerminalPersistOutcomeV19, TerminalRequestInputV19,
        TerminalStoreV19, TerminalStoreV19Error,
    },
};
use cyder_domain::{
    cost::{
        accounting::{AccountingMode, CostAttribution},
        rating::{
            v5::ComponentBillingContextV4,
            v6::{
                ComponentRatingContextV5, FrozenAccountingProfileV1, FrozenComponentPricingV1,
                FrozenValuationPrice, RatingContextV5, rate_cost_fact_v6,
            },
        },
    },
    credit::{
        AccountCurrency,
        settlement_v3::{CreditSettlementAccountV3, TerminalCreditSettlementDraftV3},
    },
    model::accounting_historical::{ModelAccountingProfileDraft, VersionedModelAccountingProfile},
    request_evidence::{
        RequestRecordId,
        v19::{EvidenceEnvelopeV19, EvidenceEnvelopeV19Input},
    },
};
use fixture::snapshot::{finance, rows};

fn input(
    source: &TerminalRequestInputV18,
    profile: &VersionedModelAccountingProfile,
    record_id: i64,
) -> TerminalRequestInputV19 {
    let mode = profile.current.accounting_mode;
    let old = source.envelope.rating_context().unwrap();
    let component = &old.components()[0];
    let ComponentBillingContextV4::Metered {
        rate_card: Some(card),
        adjustment,
    } = &component.billing
    else {
        panic!("scheduled sample has a real card")
    };
    let mut record = source.envelope.request_record().clone();
    record.request_id =
        RequestRecordId::parse(&format!("00000000-0000-0000-0000-{record_id:012}")).unwrap();
    if !mode.requires_wallet() {
        record.execution.as_mut().unwrap().credit = None;
    }
    let rating = RatingContextV5::try_new(
        record.request_id.as_str(),
        old.pricing_at(),
        mode.requires_wallet()
            .then(|| old.account_currency().clone()),
        vec![ComponentRatingContextV5 {
            identity: component.identity.clone(),
            profile: FrozenAccountingProfileV1 {
                profile_id: profile.root.id,
                profile_version_id: profile.current.id,
                model_id: profile.root.model_id,
                scene: profile.root.scene,
                accounting_mode: mode,
                rate_card_id: profile.current.rate_card_id,
            },
            pricing: FrozenComponentPricingV1::Ready(FrozenValuationPrice {
                rate_card: card.clone(),
                adjustment: adjustment.clone(),
                dispatch_price_issues: vec![],
            }),
            wallet_fx: if mode.requires_wallet() {
                component.fx.clone()
            } else {
                None
            },
        }],
    )
    .unwrap();
    let usage = source.envelope.usage_fact().clone();
    let cost = rate_cost_fact_v6(&usage, &rating).unwrap();
    assert_eq!(cost.components()[0].adjusted_amount_picos, Some(100));
    let settlement = TerminalCreditSettlementDraftV3::from_cost_fact(
        &cost,
        &rating,
        mode.requires_wallet().then_some(CreditSettlementAccountV3 {
            api_key_id: 50,
            credit_account_id: 70,
            account_currency: AccountCurrency::Usd,
        }),
    )
    .unwrap();
    let envelope = EvidenceEnvelopeV19::try_new(EvidenceEnvelopeV19Input {
        request_record: record,
        usage_fact: usage,
        rating_context: Some(rating),
        cost_fact: Some(cost),
        terminal_credit: settlement,
        diagnostics: vec![],
        artifact_initial_manifests: vec![],
    })
    .unwrap();
    TerminalRequestInputV19 {
        record_id,
        billing_profiles: vec![BillingProfileSnapshotV17 {
            component_id: component.identity.component_id,
            profile_id: profile.root.id,
            profile_version_id: profile.current.id,
        }],
        envelope,
        api_key_version_id: source.api_key_version_id.clone(),
        api_key_credential_id: source.api_key_credential_id.clone(),
        client_request_id: source.client_request_id.clone(),
        client_ip: source.client_ip.clone(),
        logical_model_id: source.logical_model_id.clone(),
        logical_model_version_id: source.logical_model_version_id.clone(),
        requested_model_name: source.requested_model_name.clone(),
        base_requested_model_name: source.base_requested_model_name.clone(),
        resolved_patch_suffix: source.resolved_patch_suffix.clone(),
        requested_model_namespace: source.requested_model_namespace.clone(),
        requested_model_variant: source.requested_model_variant.clone(),
        visibility: source.visibility.clone(),
        upstream_outcome: source.upstream_outcome.clone(),
        actual_response_mode: source.actual_response_mode.clone(),
        error_code: source.error_code.clone(),
        received_at: source.received_at.clone(),
        persisted_at: source.persisted_at.clone(),
        total_duration_ms: source.total_duration_ms.clone(),
        upstream_request_sent_after_ms: source.upstream_request_sent_after_ms.clone(),
        first_response_body_after_ms: source.first_response_body_after_ms.clone(),
        first_token_after_ms: source.first_token_after_ms.clone(),
        upstream_request_sent_at: source.upstream_request_sent_at.clone(),
        upstream_response_headers_after_ms: source.upstream_response_headers_after_ms.clone(),
        upstream_first_body_chunk_after_ms: source.upstream_first_body_chunk_after_ms.clone(),
        max_upstream_response_idle_ms: source.max_upstream_response_idle_ms.clone(),
        downstream_route_id: source.downstream_route_id.clone(),
        upstream_http_status: source.upstream_http_status.clone(),
        downstream_http_status: source.downstream_http_status.clone(),
        error_http_status: source.error_http_status.clone(),
        timeout_phase: source.timeout_phase.clone(),
        retry_after_seconds: source.retry_after_seconds.clone(),
        error_summary: source.error_summary.clone(),
        error_summary_truncated: source.error_summary_truncated.clone(),
        error_summary_original_bytes: source.error_summary_original_bytes.clone(),
        channel: source.channel.clone(),
        diagnostic_context: source.diagnostic_context.clone(),
    }
}

async fn matrix(db: &TestDatabase) {
    let sources = fixture::seed(db).await;
    let before = finance(db);
    let canonical = fixture::canonical_snapshot(&sources);
    // Exercise the registered production startup, not the candidate helper.
    drop(db.startup_connection());
    assert_eq!(finance(db), before);
    assert_eq!(fixture::canonical_snapshot(&sources), canonical);
    assert_eq!(
        rows(
            db,
            "SELECT version AS value FROM __diesel_schema_migrations ORDER BY version"
        )
        .len(),
        16
    );
    let versions = rows(
        db,
        "SELECT id || ':' || current_version_id || ':' || revision AS value FROM model_billing_profile ORDER BY id",
    );
    drop(db.startup_connection());
    assert_eq!(
        rows(
            db,
            "SELECT id || ':' || current_version_id || ':' || revision AS value FROM model_billing_profile ORDER BY id"
        ),
        versions
    );
    let source = sources
        .iter()
        .find(|value| value.record_id == 1004)
        .unwrap();
    for (ordinal, mode) in AccountingMode::ALL.into_iter().enumerate() {
        let current = CatalogV2Repository::get_accounting_profile(db, 42)
            .await
            .unwrap();
        let now = current.root.updated_at + 1;
        let plan = current
            .plan_update(
                current.root.revision,
                8000 + ordinal as i64,
                now,
                ModelAccountingProfileDraft {
                    accounting_mode: mode,
                    rate_card_id: Some(400),
                },
            )
            .unwrap();
        CatalogV2Repository::commit_accounting_profile(db, plan, now)
            .await
            .unwrap();
        let current = CatalogV2Repository::get_accounting_profile(db, 42)
            .await
            .unwrap();
        let input = input(source, &current, 2000 + ordinal as i64);
        let mut inconsistent = input.clone();
        inconsistent.billing_profiles[0].profile_version_id = 43;
        assert!(matches!(
            TerminalStoreV19::persist(db, inconsistent).await,
            Err(TerminalStoreV19Error::InvalidInput)
        ));
        assert_eq!(
            TerminalStoreV19::persist(db, input.clone()).await.unwrap(),
            TerminalPersistOutcomeV19::Inserted
        );
        let committed = finance(db);
        assert_eq!(
            TerminalStoreV19::persist(db, input.clone()).await.unwrap(),
            TerminalPersistOutcomeV19::Existing
        );
        assert_eq!(finance(db), committed, "receipt retry must not debit twice");
        let components = QueryV2Repository::load_cost_components(db, input.record_id)
            .await
            .unwrap();
        assert_eq!(components.len(), 1);
        assert_eq!(components[0].valuation_amount_picos.as_deref(), Some("100"));
        assert_eq!(components[0].wallet_debit_enabled, mode.requires_wallet());
        assert_eq!(
            components[0].cost_attribution,
            if mode.includes_cost() {
                CostAttribution::Included
            } else {
                CostAttribution::Excluded
            }
        );
        let debit = QueryV2Repository::load_wallet_debit(db, input.record_id)
            .await
            .unwrap();
        if mode.requires_wallet() {
            let debit = debit.expect("wallet mode has a committed ledger debit");
            assert_eq!(debit.amount_picos, "100");
            assert_eq!(debit.account_currency_code, "USD");
            assert!(debit.breakdown_complete);
            assert_eq!(debit.components.len(), 1);
            assert_eq!(debit.components[0].amount_picos, "100");
        } else {
            assert!(debit.is_none());
        }
        assert!(
            QueryV2Repository::load_usd_projection(db, input.record_id, "VALUATION")
                .await
                .unwrap()
                .is_some(),
            "USD already belongs to the terminal commit"
        );
        let valuation = QueryV2Repository::load_usd_projection(db, input.record_id, "VALUATION")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(valuation.usd_amount_picos.as_deref(), Some("100"));
        let wallet = QueryV2Repository::load_usd_projection(db, input.record_id, "WALLET_DEBIT")
            .await
            .unwrap();
        assert_eq!(
            wallet.map(|v| v.usd_amount_picos),
            mode.requires_wallet().then_some(Some("100".to_owned()))
        );
        assert_eq!(
            rows(
                db,
                &format!(
                    "SELECT billing_mode || ':' || adjusted_subtotal_picos AS value FROM cost_component WHERE request_record_id={}",
                    input.record_id
                )
            ),
            vec![format!("{}:100", mode.as_str())]
        );
        assert_eq!(
            rows(
                db,
                &format!(
                    "SELECT schema_version || ':' || converted_amount_picos AS value FROM credit_settlement WHERE request_record_id={}",
                    input.record_id
                )
            ),
            if mode.requires_wallet() {
                vec!["3:100".to_owned()]
            } else {
                vec![]
            }
        );
        assert_eq!(
            rows(
                db,
                &format!(
                    "SELECT evidence_schema_version || ':' || c.schema_version AS value FROM request_record r JOIN cost_fact c ON c.request_record_id=r.record_id WHERE r.record_id={}",
                    input.record_id
                )
            ),
            vec!["19:6".to_owned()]
        );
        assert_eq!(
            rows(
                db,
                &format!(
                    "SELECT schedule_id || ':' || schedule_version_id AS value FROM cost_component_schedule_ref WHERE request_record_id={}",
                    input.record_id
                )
            ),
            rows(
                db,
                "SELECT schedule_id || ':' || schedule_version_id AS value FROM cost_component_schedule_ref WHERE request_record_id=1004"
            )
        );
    }
    assert_eq!(
        rows(
            db,
            "SELECT available_amount_picos || ':' || consumed_amount_picos || ':' || unknown_exposure_count AS value FROM credit_balance_projection WHERE credit_account_id=70"
        ),
        vec!["440:560:1".to_owned()]
    );
    assert_eq!(
        rows(
            db,
            "SELECT COUNT(*) || '' AS value FROM credit_transaction WHERE request_record_id>=2000"
        ),
        vec!["2".to_owned()]
    );
    assert_eq!(fixture::canonical_snapshot(&sources), canonical);
    let current = CatalogV2Repository::get_accounting_profile(db, 42)
        .await
        .unwrap();
    assert!(matches!(
        TerminalStoreV19::persist(db, input(source, &current, 2000)).await,
        Err(TerminalStoreV19Error::IdempotencyConflict)
    ));
    let after = finance(db);
    for (key, retained) in before.as_object().unwrap() {
        if key == "accounts" || key == "totals" {
            continue;
        }
        for row in retained.as_array().unwrap() {
            assert!(
                after[key].as_array().unwrap().contains(row),
                "retained {key} row changed: {row}"
            );
        }
    }
    // Fail after the balance mutation, while inserting the wallet debit.
    let (install, cleanup) = match db.backend() {
        cyder_database::runtime::DatabaseBackendKind::Sqlite => (
            "CREATE TRIGGER accounting_test_fail_debit BEFORE INSERT ON credit_transaction WHEN NEW.request_record_id=2900 BEGIN SELECT RAISE(ABORT,'injected debit failure'); END;",
            "DROP TRIGGER accounting_test_fail_debit;",
        ),
        cyder_database::runtime::DatabaseBackendKind::Postgres => (
            "CREATE FUNCTION accounting_test_fail_debit() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN IF NEW.request_record_id=2900 THEN RAISE EXCEPTION 'injected debit failure'; END IF; RETURN NEW; END $$; CREATE TRIGGER accounting_test_fail_debit BEFORE INSERT ON credit_transaction FOR EACH ROW EXECUTE FUNCTION accounting_test_fail_debit();",
            "DROP TRIGGER accounting_test_fail_debit ON credit_transaction; DROP FUNCTION accounting_test_fail_debit();",
        ),
    };
    db.execute_batch(install).await.unwrap();
    assert!(
        TerminalStoreV19::persist(db, input(source, &current, 2900))
            .await
            .is_err()
    );
    assert_eq!(
        finance(db),
        after,
        "failed debit rolls back evidence, costs, schedule refs and balance"
    );
    db.execute_batch(cleanup).await.unwrap();
    drop(db.startup_connection());
    assert_eq!(finance(db), after);
    db.runtime().close_and_drain().await;
}

#[tokio::test]
async fn sqlite_registered_upgrade_and_v19_four_policy_receipts_are_atomic() {
    let db = transition::sqlite_database("accounting-terminal.sqlite").await;
    matrix(&db).await;
}

#[tokio::test]
#[ignore = "requires dedicated loopback PostgreSQL 17 cyder_accounting_migration_test; run separately from accounting_migration"]
async fn postgres17_registered_upgrade_and_v19_four_policy_receipts_are_atomic() {
    let url = fixture::dedicated_postgres_url(transition::POSTGRES_DATABASE);
    let db = transition::postgres_database(&url).await;
    matrix(&db).await;
}
