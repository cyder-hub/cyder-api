#[path = "fixtures/phase1_terminal_v21.rs"]
mod current_fixture;
use current_fixture::{AT, NOW, fixture, setup, setup_mode, summary};
use cyder_database::{TestDatabase, runtime::DatabaseBackendKind, terminal_v21::*};
use cyder_domain::request_evidence::{v17::*, v21::*};
#[path = "phase1_terminal_v21/cost_integrity.rs"]
mod cost_integrity;
macro_rules! paired {
    ($sq:ident,$pg:ident,$case:ident) => {
        #[tokio::test]
        async fn $sq() {
            $case(
                TestDatabase::new_sqlite_source16_default(concat!(stringify!($sq), ".sqlite"))
                    .await,
            )
            .await;
        }
        #[tokio::test]
        #[ignore = "requires dedicated loopback PostgreSQL17 cyder_database_refactor_phase1_test"]
        async fn $pg() {
            let url = std::env::var("CYDER_TEST_POSTGRES_URL").unwrap();
            TestDatabase::validate_phase1_postgres_url(&url).unwrap();
            TestDatabase::reset_dedicated_postgres17_schema(
                &url,
                "cyder_database_refactor_phase1_test",
                "postgres",
            );
            $case(TestDatabase::new_postgres_source16(&url).await).await;
        }
    };
}
async fn roundtrip(db: TestDatabase) {
    let input = setup(&db).await;
    for change in 0..3 {
        let mut invalid = input.clone();
        match change {
            0 => invalid.visibility = "body_started".into(),
            1 => invalid.requested_model_namespace = "LOGICAL".into(),
            _ => invalid.requested_model_variant = "SUFFIX".into(),
        }
        assert!(matches!(
            TerminalStoreV21::persist(&db, invalid).await,
            Err(TerminalStoreV21Error::InvalidInput)
        ));
    }
    let before = fixture::fixture::rows(
        &db,
        "SELECT CAST(revision AS TEXT) AS value FROM api_key WHERE id=90",
    );
    let request_id = input.envelope.request_id().as_str().to_owned();
    assert_eq!(
        TerminalStoreV21::persist(&db, input.clone()).await.unwrap(),
        TerminalPersistOutcomeV21::Inserted
    );
    let mut retry = input.clone();
    retry.record_id += 1;
    assert_eq!(
        TerminalStoreV21::persist(&db, retry).await.unwrap(),
        TerminalPersistOutcomeV21::Existing
    );
    let summary = TerminalStoreV21::load_summary(&db, request_id)
        .await
        .unwrap();
    assert_eq!(summary.evidence_schema_version, 21);
    assert_eq!(summary.cost_schema_version, Some(7));
    assert_eq!(summary.execution_components, 1);
    assert_eq!(summary.cost_components, 1);
    assert_eq!(summary.cost_lines, 3);
    assert_eq!(summary.debit_count, 0);
    assert_eq!(
        fixture::fixture::rows(
            &db,
            "SELECT CAST(usd_amount_picos AS TEXT) AS value FROM cost_usd_fact WHERE request_record_id=23000 AND amount_kind='VALUATION'"
        ),
        vec!["175"]
    );
    assert_eq!(
        fixture::fixture::rows(
            &db,
            "SELECT CAST(revision AS TEXT) AS value FROM api_key WHERE id=90"
        ),
        before
    );
    let mut changed = input.clone();
    changed.channel.as_mut().unwrap().actual_upstream_url = "https://another.invalid/".into();
    assert!(matches!(
        TerminalStoreV21::persist(&db, changed).await,
        Err(TerminalStoreV21Error::IdempotencyConflict)
    ));
    // Both costs are independently valid and reference real persisted configuration.
    cyder_database::catalog_v2::CatalogV2Repository::insert_adjustment(
        &db,
        cyder_domain::cost::rate_card::v2::PricingAdjustmentV2 {
            id: 25900,
            model_id: 22,
            name: "Changed frozen cost".into(),
            description: None,
            factor_ppm: 500_000,
            starts_at: NOW,
            ends_at: AT + 100,
            stopped_at: None,
            created_at: NOW,
        },
    )
    .await
    .unwrap();
    let mut different_cost = input.clone();
    let mut component = input.envelope.rating_context().unwrap().components()[0].clone();
    if let cyder_domain::cost::rating::v7::FrozenComponentPricingV2::Ready(price) =
        &mut component.pricing
    {
        price.adjustment = Some(
            cyder_domain::cost::rating::v4::FrozenPricingAdjustmentV2::try_new(25900, 22, 500_000)
                .unwrap(),
        );
    } else {
        panic!("ready price fixture");
    }
    replace_context(&mut different_cost, component);
    assert_eq!(
        different_cost.envelope.cost_fact().unwrap().components()[0].adjusted_amount_picos,
        Some(88)
    );
    assert!(matches!(
        TerminalStoreV21::persist(&db, different_cost).await,
        Err(TerminalStoreV21Error::IdempotencyConflict)
    ));
    let mut changed = input;
    changed.requested_model_name = "changed".into();
    assert!(matches!(
        TerminalStoreV21::persist(&db, changed).await,
        Err(TerminalStoreV21Error::IdempotencyConflict)
    ));
    assert_eq!(
        fixture::fixture::rows(
            &db,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM request_record"
        ),
        vec!["1"]
    );
    let committed = current_fixture::fingerprints(&db);
    db.upgrade_to_phase1_boundary_for_test().unwrap();
    db.upgrade_to_phase1_boundary_for_test().unwrap();
    assert_eq!(
        current_fixture::fingerprints(&db),
        committed,
        "restart must preserve the newly committed V21 graph and current price inputs"
    );
    db.runtime().close_and_drain().await;
}
paired!(
    sqlite_phase1_terminal_v21_roundtrip,
    postgres17_phase1_terminal_v21_roundtrip,
    roundtrip
);
async fn rollback(db: TestDatabase) {
    let input = setup_mode(
        &db,
        cyder_domain::cost::accounting::AccountingMode::WalletAndCost,
    )
    .await;
    let before = balance(&db);
    let sql = match db.backend() {
        DatabaseBackendKind::Sqlite => {
            "CREATE TRIGGER terminal_fault BEFORE INSERT ON cost_usd_fact BEGIN SELECT RAISE(ABORT,'synthetic terminal failure'); END;"
        }
        DatabaseBackendKind::Postgres => {
            "CREATE FUNCTION terminal_fault_fn() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN RAISE EXCEPTION 'synthetic terminal failure'; END $$; CREATE TRIGGER terminal_fault BEFORE INSERT ON cost_usd_fact FOR EACH ROW EXECUTE FUNCTION terminal_fault_fn();"
        }
    };
    db.execute_batch(sql).await.unwrap();
    let error = TerminalStoreV21::persist(&db, input).await.unwrap_err();
    assert!(
        format!("{error:?}").contains("synthetic terminal failure"),
        "{error:?}"
    );
    for table in [
        "request_record",
        "request_record_detail",
        "request_channel_api_snapshot",
        "request_execution_component",
        "request_usage_fact",
        "request_usage_quantity",
        "cost_fact",
        "cost_component",
        "cost_line",
        "cost_usd_component",
        "cost_usd_fact",
    ] {
        assert_eq!(
            fixture::fixture::rows(
                &db,
                &format!("SELECT CAST(COUNT(*) AS TEXT) AS value FROM {table}")
            ),
            vec!["0"],
            "{table}"
        );
    }
    assert_eq!(balance(&db), before);
    assert_eq!(
        fixture::fixture::rows(
            &db,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM credit_transaction WHERE request_record_id IS NOT NULL"
        ),
        vec!["0"]
    );
    db.runtime().close_and_drain().await;
}
paired!(
    sqlite_phase1_terminal_v21_rollback,
    postgres17_phase1_terminal_v21_rollback,
    rollback
);

fn balance(db: &TestDatabase) -> Vec<String> {
    fixture::fixture::rows(
        db,
        "SELECT CAST(b.available_amount_picos AS TEXT)||':'||CAST(b.consumed_amount_picos AS TEXT)||':'||CAST(b.unknown_exposure_count AS TEXT)||':'||CAST(b.revision AS TEXT) AS value FROM credit_balance_projection b JOIN credit_account a ON a.id=b.credit_account_id JOIN api_key k ON k.user_id=a.user_id WHERE k.id=90",
    )
}
async fn wallet(db: TestDatabase) {
    let input = setup_mode(
        &db,
        cyder_domain::cost::accounting::AccountingMode::WalletAndCost,
    )
    .await;
    let before = balance(&db)[0]
        .split(':')
        .map(|n| n.parse::<i64>().unwrap())
        .collect::<Vec<_>>();
    let (a, b) = tokio::join!(
        TerminalStoreV21::persist(&db, input.clone()),
        TerminalStoreV21::persist(&db, input.clone())
    );
    let result = [a.unwrap(), b.unwrap()];
    assert_eq!(
        result
            .iter()
            .filter(|v| **v == TerminalPersistOutcomeV21::Inserted)
            .count(),
        1
    );
    assert_eq!(
        result
            .iter()
            .filter(|v| **v == TerminalPersistOutcomeV21::Existing)
            .count(),
        1
    );
    let after = balance(&db)[0]
        .split(':')
        .map(|n| n.parse::<i64>().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(
        after,
        vec![before[0] - 175, before[1] + 175, before[2], before[3] + 1]
    );
    assert_eq!(
        fixture::fixture::rows(
            &db,
            "SELECT CAST(amount_picos AS TEXT) AS value FROM credit_transaction WHERE request_record_id=23000"
        ),
        vec!["-175"]
    );
    let summary = TerminalStoreV21::load_summary(&db, input.envelope.request_id().as_str().into())
        .await
        .unwrap();
    assert_eq!(summary.debit_count, 1);
    assert_eq!(summary.settlement_schema_version, Some(3));
    db.runtime().close_and_drain().await;
}
paired!(
    sqlite_phase1_terminal_v21_wallet,
    postgres17_phase1_terminal_v21_wallet,
    wallet
);
async fn unknown_wallet(db: TestDatabase) {
    let mut input = setup_mode(
        &db,
        cyder_domain::cost::accounting::AccountingMode::WalletAndCost,
    )
    .await;
    let old = &input.envelope;
    let context = old.rating_context().unwrap();
    let usage = fixture::usage(context, true);
    let cost = cyder_domain::cost::rating::v7::rate_cost_fact_v7(&usage, context).unwrap();
    let credit = old
        .request_record()
        .execution
        .as_ref()
        .unwrap()
        .credit
        .as_ref()
        .unwrap();
    let terminal =
        cyder_domain::credit::settlement_v3::TerminalCreditSettlementDraftV3::from_cost_fact_v7(
            &cost,
            context,
            Some(
                cyder_domain::credit::settlement_v3::CreditSettlementAccountV3 {
                    api_key_id: 90,
                    credit_account_id: credit.credit_account_id,
                    account_currency: credit.account_currency,
                },
            ),
        )
        .unwrap();
    input.envelope = EvidenceEnvelopeV21::try_new(EvidenceEnvelopeV21Input {
        user_identity: old.user_identity().clone(),
        credentials: old.credentials().clone(),
        request_record: old.request_record().clone(),
        usage_fact: usage,
        rating_context: Some(context.clone()),
        cost_fact: Some(cost),
        terminal_credit: terminal,
        diagnostics: vec![],
        artifact_initial_manifests: vec![],
    })
    .unwrap();
    let before = balance(&db)[0]
        .split(':')
        .map(|n| n.parse::<i64>().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(
        TerminalStoreV21::persist(&db, input.clone()).await.unwrap(),
        TerminalPersistOutcomeV21::Inserted
    );
    assert_eq!(
        TerminalStoreV21::persist(&db, input).await.unwrap(),
        TerminalPersistOutcomeV21::Existing
    );
    let after = balance(&db)[0]
        .split(':')
        .map(|n| n.parse::<i64>().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(
        after,
        vec![before[0], before[1], before[2] + 1, before[3] + 1]
    );
    assert_eq!(
        fixture::fixture::rows(
            &db,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM credit_transaction WHERE request_record_id=23000"
        ),
        vec!["0"]
    );
    assert_eq!(
        fixture::fixture::rows(
            &db,
            "SELECT COALESCE(CAST(adjusted_subtotal_picos AS TEXT),'UNKNOWN') AS value FROM cost_component WHERE request_record_id=23000"
        ),
        vec!["UNKNOWN"]
    );
    db.runtime().close_and_drain().await;
}
paired!(
    sqlite_phase1_terminal_v21_unknown,
    postgres17_phase1_terminal_v21_unknown,
    unknown_wallet
);

fn replace_context(
    input: &mut TerminalRequestInputV21,
    component: cyder_domain::cost::rating::v7::ComponentRatingContextV6,
) {
    use cyder_domain::cost::rating::v7::{RatingContextV6, rate_cost_fact_v7};
    let old = &input.envelope;
    let context =
        RatingContextV6::try_new(old.request_id().as_str(), AT, None, vec![component]).unwrap();
    let usage = fixture::usage(&context, false);
    let cost = rate_cost_fact_v7(&usage, &context).unwrap();
    input.envelope = EvidenceEnvelopeV21::try_new(EvidenceEnvelopeV21Input {
        user_identity: old.user_identity().clone(),
        credentials: old.credentials().clone(),
        request_record: old.request_record().clone(),
        usage_fact: usage,
        rating_context: Some(context),
        cost_fact: Some(cost),
        terminal_credit: None,
        diagnostics: vec![],
        artifact_initial_manifests: vec![],
    })
    .unwrap();
}
async fn frozen_reference_rejection(db: TestDatabase) {
    use cyder_domain::cost::{
        accounting::AccountingMode,
        rating::{v4::FrozenPricingAdjustmentV2, v7::FrozenComponentPricingV2},
    };
    let initial = setup(&db).await;
    let mut forged = initial.clone();
    let mut c = initial.envelope.rating_context().unwrap().components()[0].clone();
    c.profile.accounting_mode = AccountingMode::ValuationOnly;
    replace_context(&mut forged, c);
    assert!(matches!(
        TerminalStoreV21::persist(&db, forged).await,
        Err(TerminalStoreV21Error::HistoricalShared(
            cyder_database::terminal_v19::TerminalStoreV19Error::InvalidInput
        ))
    ));
    let mut forged = initial.clone();
    let mut c = initial.envelope.rating_context().unwrap().components()[0].clone();
    if let FrozenComponentPricingV2::Ready(price) = &mut c.pricing {
        price.adjustment = Some(FrozenPricingAdjustmentV2::try_new(29900, 22, 600_000).unwrap());
    } else {
        panic!("price fixture")
    }
    cyder_database::catalog_v2::CatalogV2Repository::insert_adjustment(
        &db,
        cyder_domain::cost::rate_card::v2::PricingAdjustmentV2 {
            id: 29900,
            model_id: 22,
            name: "Captured adjustment".into(),
            description: None,
            factor_ppm: 500_000,
            starts_at: NOW,
            ends_at: AT + 100,
            created_at: NOW,
            stopped_at: None,
        },
    )
    .await
    .unwrap();
    replace_context(&mut forged, c);
    assert!(matches!(
        TerminalStoreV21::persist(&db, forged).await,
        Err(TerminalStoreV21Error::HistoricalShared(
            cyder_database::terminal_v19::TerminalStoreV19Error::InvalidInput
        ))
    ));
    assert_eq!(
        fixture::fixture::rows(
            &db,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM request_record"
        ),
        vec!["0"]
    );
    assert_eq!(
        TerminalStoreV21::persist(&db, initial).await.unwrap(),
        TerminalPersistOutcomeV21::Inserted
    );
    db.runtime().close_and_drain().await;
}
paired!(
    sqlite_phase1_terminal_v21_frozen_references,
    postgres17_phase1_terminal_v21_frozen_references,
    frozen_reference_rejection
);

async fn summary_identity(db: TestDatabase) {
    let mut input = setup(&db).await;
    input.sensitive_content_summary = Some(summary(&input, 1));
    assert_eq!(
        TerminalStoreV21::persist(&db, input.clone()).await.unwrap(),
        TerminalPersistOutcomeV21::Inserted
    );
    assert_eq!(
        TerminalStoreV21::persist(&db, input.clone()).await.unwrap(),
        TerminalPersistOutcomeV21::Existing
    );
    let mut changed = input.clone();
    changed.sensitive_content_summary = None;
    assert_eq!(
        changed.envelope.content_digest(),
        input.envelope.content_digest()
    );
    assert!(matches!(
        TerminalStoreV21::persist(&db, changed).await,
        Err(TerminalStoreV21Error::IdempotencyConflict)
    ));
    let mut changed = input.clone();
    changed.sensitive_content_summary = Some(summary(&input, 2));
    assert!(matches!(
        TerminalStoreV21::persist(&db, changed).await,
        Err(TerminalStoreV21Error::IdempotencyConflict)
    ));
    let mut changed = input;
    changed
        .sensitive_content_summary
        .as_mut()
        .unwrap()
        .payload
        .push(' ');
    assert!(matches!(
        TerminalStoreV21::persist(&db, changed).await,
        Err(TerminalStoreV21Error::InvalidInput)
    ));
    assert_eq!(
        fixture::fixture::rows(
            &db,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM request_sensitive_content_summary"
        ),
        vec!["1"]
    );
    db.runtime().close_and_drain().await;
}
paired!(
    sqlite_phase1_terminal_v21_summary_identity,
    postgres17_phase1_terminal_v21_summary_identity,
    summary_identity
);
async fn inflight_rotation(db: TestDatabase) {
    let input = setup(&db).await;
    let provider = input.envelope.credentials().provider.as_ref().unwrap();
    // Synthetic SQL lifecycle writes happen after the immutable dispatch capture.
    db.execute_transactional_fixture_batch(format!("UPDATE api_key_credential SET revoked_at={AT},api_key_hash=NULL,secret_ciphertext=NULL,secret_nonce=NULL,secret_format_version=NULL,secret_key_fingerprint=NULL WHERE id=92;
        INSERT INTO api_key_credential(id,api_key_id,api_key_hash,key_mask,created_at) VALUES(29300,90,'cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc','cyde****new1',{AT});
        UPDATE api_key SET is_enabled=FALSE,revoked_at={AT},revision=revision+1,updated_at={AT} WHERE id=90;
        INSERT INTO provider_credential(id,provider_id,credential_form,description,key_mask,revision,is_enabled,created_at,updated_at,secret_ciphertext,secret_nonce,secret_format_version,secret_key_fingerprint,secret_hmac) SELECT 29301,provider_id,credential_form,NULL,'upst****new2',1,TRUE,{AT},{AT},secret_ciphertext,secret_nonce,secret_format_version,secret_key_fingerprint,'dddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddd' FROM provider_credential WHERE id={old};
        UPDATE provider_credential SET is_enabled=FALSE,deleted_at={AT},revision=revision+1,updated_at={AT},secret_ciphertext=NULL,secret_nonce=NULL,secret_format_version=NULL,secret_key_fingerprint=NULL,secret_hmac=NULL WHERE id={old};",old=provider.provider_credential_id)).await.unwrap();
    assert_eq!(
        TerminalStoreV21::persist(&db, input.clone()).await.unwrap(),
        TerminalPersistOutcomeV21::Inserted
    );
    assert_eq!(
        fixture::fixture::rows(
            &db,
            "SELECT CAST(api_key_credential_id AS TEXT) AS value FROM request_record WHERE record_id=23000"
        ),
        vec!["92"]
    );
    assert_eq!(
        fixture::fixture::rows(
            &db,
            "SELECT CAST(provider_credential_id AS TEXT) AS value FROM request_channel_api_snapshot WHERE request_record_id=23000"
        ),
        vec![provider.provider_credential_id.to_string()]
    );
    let mut different = input.clone();
    let old = &input.envelope;
    let mut credentials = old.credentials().clone();
    credentials.api_key_credential_id = 29300;
    different.envelope = EvidenceEnvelopeV21::try_new(EvidenceEnvelopeV21Input {
        user_identity: old.user_identity().clone(),
        credentials,
        request_record: old.request_record().clone(),
        usage_fact: old.usage_fact().clone(),
        rating_context: old.rating_context().cloned(),
        cost_fact: old.cost_fact().cloned(),
        terminal_credit: old.terminal_credit().cloned(),
        diagnostics: old.diagnostics().to_vec(),
        artifact_initial_manifests: old.artifact_initial_manifests().to_vec(),
    })
    .unwrap();
    assert!(matches!(
        TerminalStoreV21::persist(&db, different).await,
        Err(TerminalStoreV21Error::IdempotencyConflict)
    ));
    assert_eq!(
        TerminalStoreV21::persist(&db, input).await.unwrap(),
        TerminalPersistOutcomeV21::Existing
    );
    db.runtime().close_and_drain().await;
}
paired!(
    sqlite_phase1_terminal_v21_inflight_rotation,
    postgres17_phase1_terminal_v21_inflight_rotation,
    inflight_rotation
);

async fn fx_identity(db: TestDatabase) {
    use cyder_database::{
        catalog_v2::{
            CatalogV2Repository as Repo, rate_card_json::RateCardJsonRepository as Rates,
        },
        fx_rate::{FxManualObservationInput, FxRateRepository},
    };
    use cyder_domain::{
        cost::{
            accounting::AccountingMode,
            rate_card::{CurrencyCode, v4::*},
            rating::{v4::FrozenFxConversionV2, v7::*},
        },
        credit::settlement_v3::*,
        fx::{FxRatePair, FxRatio},
        model::{BillingScene, ModelAccountingProfileDraft},
    };
    let mut input = setup(&db).await;
    let old_context = input.envelope.rating_context().unwrap();
    let mut component = old_context.components()[0].clone();
    let FrozenComponentPricingV2::Ready(old_price) = &component.pricing else {
        panic!("price fixture")
    };
    let pricing = ValidatedPricingPayloadV4::try_new(
        BillingScene::Conversation,
        None,
        old_price.rate_card.pricing().payload().clone(),
    )
    .unwrap();
    let eur = CurrencyCode::parse("EUR").unwrap();
    let usd = CurrencyCode::parse("USD").unwrap();
    Rates::insert_with_initial_version(
        &db,
        RateCardAggregateV4 {
            root: RateCardRootV4 {
                id: 22110,
                name_key: "fx cost".into(),
                name: "FX Cost".into(),
                description: None,
                scene: BillingScene::Conversation,
                currency_code: eur.clone(),
                archived_at: None,
                revision: 0,
                created_at: NOW,
                updated_at: NOW,
            },
            versions: vec![RateCardVersionV4 {
                id: 22111,
                rate_card_id: 22110,
                effective_from: AT,
                pricing_schema_version: 4,
                pricing_payload: pricing.canonical().into(),
                schedule_id: None,
                payload_hash: pricing.digest(),
                cancelled_at: None,
                cancellation_reason: None,
                created_at: NOW,
            }],
        },
        NOW,
    )
    .await
    .unwrap();
    let profile = Repo::get_accounting_profile(&db, 42).await.unwrap();
    Repo::commit_accounting_profile(
        &db,
        profile
            .plan_update(
                profile.root.revision,
                22602,
                NOW + 2,
                ModelAccountingProfileDraft {
                    accounting_mode: AccountingMode::WalletAndCost,
                    rate_card_id: Some(22110),
                },
            )
            .unwrap(),
        NOW + 2,
    )
    .await
    .unwrap();
    let fx_input = FxManualObservationInput::try_new(
        uuid::Uuid::new_v4(),
        FxRatePair::try_new(eur.clone(), usd.clone()).unwrap(),
        FxRatio::try_new(3, 2).unwrap(),
        "Synthetic terminal FX",
        NOW,
        chrono::DateTime::from_timestamp_millis(NOW)
            .unwrap()
            .date_naive(),
    )
    .unwrap();
    FxRateRepository::append_manual(&db, fx_input)
        .await
        .unwrap();
    let fx = FxRateRepository::resolve(&db, eur.clone(), usd.clone(), AT)
        .await
        .unwrap();
    component.profile.profile_version_id = 22602;
    component.profile.accounting_mode = AccountingMode::WalletAndCost;
    component.profile.rate_card_id = Some(22110);
    component.pricing = FrozenComponentPricingV2::Ready(FrozenValuationPriceV2 {
        rate_card: FrozenRateCardV4::try_new(
            22110,
            22111,
            AT,
            eur.clone(),
            pricing,
            None,
            BillingScene::Conversation,
            AT,
        )
        .unwrap(),
        adjustment: None,
        dispatch_price_issues: vec![],
    });
    component.wallet_fx = Some(
        FrozenFxConversionV2::rate(
            fx.fact_id,
            eur.clone(),
            usd.clone(),
            fx.ratio,
            fx.observed_at,
        )
        .unwrap(),
    );
    let account=fixture::fixture::rows(&db,"SELECT CAST(a.id AS TEXT) AS value FROM credit_account a JOIN api_key k ON k.user_id=a.user_id WHERE k.id=90")[0].parse().unwrap();
    let mut record = input.envelope.request_record().clone();
    record.execution.as_mut().unwrap().credit = Some(CreditAccountSnapshotV17 {
        api_key_id: 90,
        credit_account_id: account,
        account_currency: cyder_domain::enums::AccountCurrency::Usd,
        verified_at: AT,
    });
    let rebuild = |component| {
        let context = RatingContextV6::try_new(
            input.envelope.request_id().as_str(),
            AT,
            Some(usd.clone()),
            vec![component],
        )
        .unwrap();
        let usage = fixture::usage(&context, false);
        let cost = rate_cost_fact_v7(&usage, &context).unwrap();
        let terminal = TerminalCreditSettlementDraftV3::from_cost_fact_v7(
            &cost,
            &context,
            Some(CreditSettlementAccountV3 {
                api_key_id: 90,
                credit_account_id: account,
                account_currency: cyder_domain::enums::AccountCurrency::Usd,
            }),
        )
        .unwrap();
        EvidenceEnvelopeV21::try_new(EvidenceEnvelopeV21Input {
            user_identity: input.envelope.user_identity().clone(),
            credentials: input.envelope.credentials().clone(),
            request_record: record.clone(),
            usage_fact: usage,
            rating_context: Some(context),
            cost_fact: Some(cost),
            terminal_credit: terminal,
            diagnostics: vec![],
            artifact_initial_manifests: vec![],
        })
        .unwrap()
    };
    let inverse=fixture::fixture::rows(&db,"SELECT CAST(id AS TEXT) AS value FROM fx_rate_fact WHERE base_currency='USD' AND quote_currency='EUR' ORDER BY id DESC LIMIT 1")[0].parse().unwrap();
    for mutation in 0..3 {
        let mut forged = component.clone();
        forged.wallet_fx = Some(
            FrozenFxConversionV2::rate(
                if mutation == 2 { inverse } else { fx.fact_id },
                eur.clone(),
                usd.clone(),
                if mutation == 0 {
                    FxRatio::try_new(7, 2).unwrap()
                } else {
                    fx.ratio
                },
                fx.observed_at + i64::from(mutation == 1),
            )
            .unwrap(),
        );
        let mut candidate = input.clone();
        candidate.billing_profiles[0].profile_version_id = 22602;
        candidate.envelope = rebuild(forged);
        assert!(matches!(
            TerminalStoreV21::persist(&db, candidate).await,
            Err(TerminalStoreV21Error::HistoricalShared(
                cyder_database::terminal_v19::TerminalStoreV19Error::InvalidInput
            ))
        ));
        assert_eq!(
            fixture::fixture::rows(
                &db,
                "SELECT CAST(COUNT(*) AS TEXT) AS value FROM request_record"
            ),
            vec!["0"]
        );
    }
    let envelope = rebuild(component);
    assert_eq!(
        envelope
            .terminal_credit()
            .unwrap()
            .settlement
            .converted_amount_picos,
        Some(263)
    );
    input.envelope = envelope;
    input.billing_profiles[0].profile_version_id = 22602;
    assert_eq!(
        TerminalStoreV21::persist(&db, input.clone()).await.unwrap(),
        TerminalPersistOutcomeV21::Inserted
    );
    assert_eq!(
        TerminalStoreV21::persist(&db, input).await.unwrap(),
        TerminalPersistOutcomeV21::Existing
    );
    assert_eq!(
        fixture::fixture::rows(
            &db,
            "SELECT CAST(amount_picos AS TEXT) AS value FROM credit_transaction WHERE request_record_id=23000"
        ),
        vec!["-263"]
    );
    db.runtime().close_and_drain().await;
}
paired!(
    sqlite_phase1_terminal_v21_fx_identity,
    postgres17_phase1_terminal_v21_fx_identity,
    fx_identity
);

async fn artifact_and_summary_atomicity(db: TestDatabase) {
    use cyder_domain::request_evidence::*;
    let mut input = setup_mode(
        &db,
        cyder_domain::cost::accounting::AccountingMode::WalletAndCost,
    )
    .await;
    let old = &input.envelope;
    let manifest = ArtifactInitialManifestV4::try_failed(FailedArtifactManifestInputV4 {
        request_id: old.request_id().clone(),
        artifact_kind: ArtifactKindV4::DownstreamResponse,
        failure_code: ArtifactFailureCodeV4::WriterUnavailable,
        content_type: ArtifactContentTypeV4::Json,
        content_encoding: ArtifactContentEncodingV4::Identity,
        original_size_bytes: Some(0),
        captured_at: AT,
    })
    .unwrap();
    input.envelope = EvidenceEnvelopeV21::try_new(EvidenceEnvelopeV21Input {
        user_identity: old.user_identity().clone(),
        credentials: old.credentials().clone(),
        request_record: old.request_record().clone(),
        usage_fact: old.usage_fact().clone(),
        rating_context: old.rating_context().cloned(),
        cost_fact: old.cost_fact().cloned(),
        terminal_credit: old.terminal_credit().cloned(),
        diagnostics: old.diagnostics().to_vec(),
        artifact_initial_manifests: vec![manifest],
    })
    .unwrap();
    input.sensitive_content_summary = Some(summary(&input, 1));
    let before = current_fixture::fingerprints(&db);
    let trigger = match db.backend() {
        DatabaseBackendKind::Sqlite => {
            "CREATE TRIGGER terminal_summary_fault BEFORE INSERT ON request_sensitive_content_summary BEGIN SELECT RAISE(ABORT,'synthetic post-artifact failure'); END;"
        }
        DatabaseBackendKind::Postgres => {
            "CREATE FUNCTION terminal_summary_fault_fn() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN RAISE EXCEPTION 'synthetic post-artifact failure'; END $$; CREATE TRIGGER terminal_summary_fault BEFORE INSERT ON request_sensitive_content_summary FOR EACH ROW EXECUTE FUNCTION terminal_summary_fault_fn();"
        }
    };
    db.execute_batch(trigger).await.unwrap();
    let error = TerminalStoreV21::persist(&db, input.clone())
        .await
        .unwrap_err();
    assert!(
        format!("{error:?}").contains("synthetic post-artifact failure"),
        "{error:?}"
    );
    assert_eq!(
        current_fixture::fingerprints(&db),
        before,
        "all 73 business tables must roll back, including Artifact, wallet and ledger"
    );
    let drop_trigger = match db.backend() {
        DatabaseBackendKind::Sqlite => "DROP TRIGGER terminal_summary_fault;",
        DatabaseBackendKind::Postgres => {
            "DROP TRIGGER terminal_summary_fault ON request_sensitive_content_summary; DROP FUNCTION terminal_summary_fault_fn();"
        }
    };
    db.execute_batch(drop_trigger).await.unwrap();
    assert_eq!(
        TerminalStoreV21::persist(&db, input.clone()).await.unwrap(),
        TerminalPersistOutcomeV21::Inserted
    );
    assert_eq!(
        TerminalStoreV21::persist(&db, input).await.unwrap(),
        TerminalPersistOutcomeV21::Existing
    );
    for table in [
        "request_record",
        "request_artifact",
        "request_sensitive_content_summary",
        "credit_settlement",
    ] {
        assert_eq!(
            fixture::fixture::rows(
                &db,
                &format!("SELECT CAST(COUNT(*) AS TEXT) AS value FROM {table}")
            ),
            vec!["1"],
            "{table}"
        );
    }
    assert_eq!(
        fixture::fixture::rows(
            &db,
            "SELECT CAST(amount_picos AS TEXT) AS value FROM credit_transaction WHERE request_record_id=23000"
        ),
        vec!["-175"]
    );
    db.runtime().close_and_drain().await;
}
paired!(
    sqlite_phase1_terminal_v21_artifact_summary,
    postgres17_phase1_terminal_v21_artifact_summary,
    artifact_and_summary_atomicity
);
