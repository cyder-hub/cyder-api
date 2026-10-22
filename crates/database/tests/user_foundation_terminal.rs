#[path = "fixtures/user_foundation_baseline/mod.rs"]
mod baseline;
#[path = "fixtures/accounting_transition/mod.rs"]
#[allow(dead_code)]
mod older_source;
#[path = "fixtures/user_foundation_transition/mod.rs"]
mod transition;

use baseline::accounting::snapshot::rows;
use cyder_database::{
    TestDatabase,
    catalog_v2::accounting_historical::SourceAccountingRepository as CatalogV2Repository,
    terminal_v19::{TerminalPersistOutcomeV19, TerminalRequestInputV19, TerminalStoreV19},
    terminal_v20::{
        TerminalPersistOutcomeV20, TerminalRequestInputV20, TerminalStoreV20, TerminalStoreV20Error,
    },
};
use cyder_domain::{
    credit::settlement_v3::{CreditSettlementAccountV3, TerminalCreditSettlementDraftV3},
    request_evidence::{
        v17::{EvidenceTerminalStageV17, EvidenceTerminalStatusV17},
        v19::{EvidenceEnvelopeV19, EvidenceEnvelopeV19Input},
        v20::{EvidenceEnvelopeV20, EvidenceEnvelopeV20Input},
    },
    usage::v2::RequestUsageFact,
    user::UserIdentity,
};

fn owner(database: &TestDatabase, key_id: i64) -> UserIdentity {
    let row = rows(database, &format!(
        "SELECT CAST(u.id AS TEXT)||':'||u.username AS value FROM users u JOIN api_key k ON k.user_id=u.id WHERE k.id={key_id}"
    )).pop().unwrap();
    let (id, username) = row.split_once(':').unwrap();
    UserIdentity::try_new(id.parse::<i64>().unwrap(), username).unwrap()
}

fn envelope_input(graph: &EvidenceEnvelopeV19) -> EvidenceEnvelopeV19Input {
    EvidenceEnvelopeV19Input {
        request_record: graph.request_record().clone(),
        usage_fact: graph.usage_fact().clone(),
        rating_context: graph.rating_context().cloned(),
        cost_fact: graph.cost_fact().cloned(),
        terminal_credit: graph.terminal_credit().cloned(),
        diagnostics: graph.diagnostics().to_vec(),
        artifact_initial_manifests: graph.artifact_initial_manifests().to_vec(),
    }
}

fn v20(graph: TerminalRequestInputV19, identity: UserIdentity) -> TerminalRequestInputV20 {
    let envelope = EvidenceEnvelopeV20::try_new(EvidenceEnvelopeV20Input {
        user_identity: identity,
        graph: envelope_input(&graph.envelope),
    })
    .unwrap();
    TerminalRequestInputV20 {
        graph,
        envelope,
        sensitive_content_summary: None,
    }
}

fn with_terminal(
    mut graph: TerminalRequestInputV19,
    status: EvidenceTerminalStatusV17,
    stage: EvidenceTerminalStageV17,
    downstream_formed: bool,
) -> TerminalRequestInputV19 {
    let mut input = envelope_input(&graph.envelope);
    input.request_record.terminal.status = status;
    input.request_record.terminal.stage = stage;
    input.request_record.terminal.downstream_formed = downstream_formed;
    graph.envelope = EvidenceEnvelopeV19::try_new(input).unwrap();
    graph
}

async fn assert_terminal_v20(database: &TestDatabase) {
    let sources = baseline::seed(database).await;
    let old_v19 = transition::v19::seed(database, &sources).await;
    let old_digest = old_v19.envelope.content_digest().to_owned();
    assert!(transition::apply(database, false).unwrap());
    transition::install_key_policy_for_test(database, 100).await;
    transition::install_sensitive_content_for_test(database).await;
    assert_eq!(
        TerminalStoreV19::persist(database, old_v19.clone())
            .await
            .unwrap(),
        TerminalPersistOutcomeV19::Existing,
        "legacy V19 receipt must stay idempotent after migration"
    );
    assert_eq!(old_v19.envelope.content_digest(), old_digest);

    let profile = CatalogV2Repository::get_accounting_profile(database, 42)
        .await
        .unwrap();
    let source = sources
        .iter()
        .find(|source| source.record_id == 1004)
        .unwrap();
    let caller = owner(database, 50);
    let other = owner(database, 90);
    let graph = transition::v19::input(source, &profile, 2002);
    assert_eq!(graph.envelope.request_record().api_key_id, 50);
    assert_eq!(
        graph
            .envelope
            .request_record()
            .execution
            .as_ref()
            .unwrap()
            .credit
            .as_ref()
            .unwrap()
            .credit_account_id,
        70
    );
    assert_eq!(
        rows(
            database,
            &format!(
                "SELECT CAST(COUNT(*) AS TEXT) AS value FROM users u JOIN api_key k ON k.user_id=u.id AND k.id=50 JOIN credit_account a ON a.user_id=u.id WHERE u.id={} AND u.username='{}' AND a.id=70",
                caller.user_id(),
                caller.username()
            )
        ),
        ["1"]
    );
    let receipt = v20(graph.clone(), caller.clone());
    let before_ledger = rows(
        database,
        "SELECT CAST(COUNT(*) AS TEXT) AS value FROM credit_transaction",
    );
    let wrong_user = v20(graph.clone(), other.clone());
    assert!(matches!(
        TerminalStoreV20::persist(database.runtime().as_ref(), wrong_user).await,
        Err(TerminalStoreV20Error::OwnerMismatch)
    ));
    let wrong_name = v20(
        graph.clone(),
        UserIdentity::try_new(caller.user_id(), "wrong").unwrap(),
    );
    assert!(matches!(
        TerminalStoreV20::persist(database.runtime().as_ref(), wrong_name).await,
        Err(TerminalStoreV20Error::OwnerMismatch)
    ));
    assert_eq!(
        rows(
            database,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM request_record WHERE record_id=2002"
        ),
        ["0"]
    );

    assert_eq!(
        TerminalStoreV20::persist(database.runtime().as_ref(), receipt.clone())
            .await
            .unwrap(),
        TerminalPersistOutcomeV20::Inserted
    );
    assert_eq!(
        TerminalStoreV20::persist(database.runtime().as_ref(), receipt.clone())
            .await
            .unwrap(),
        TerminalPersistOutcomeV20::Existing
    );
    let summary = TerminalStoreV19::load_summary(
        database.runtime().as_ref(),
        receipt.envelope.request_id().as_str().to_owned(),
    )
    .await
    .unwrap();
    assert_eq!(summary.evidence_schema_version, 20);
    assert_eq!(summary.cost_schema_version, Some(6));
    assert_eq!(summary.settlement_schema_version, Some(3));
    assert_eq!(summary.debit_count, 1);
    assert_eq!(
        rows(
            database,
            "SELECT amount_kind AS value FROM cost_usd_fact WHERE request_record_id=2002 ORDER BY amount_kind"
        ),
        ["VALUATION", "WALLET_DEBIT"],
        "native V20 publishes both applicable USD facts in its terminal transaction",
    );
    assert_eq!(
        rows(
            database,
            "SELECT CAST(evidence_schema_version AS TEXT)||':'||CAST(user_id AS TEXT)||':'||username_snapshot AS value FROM request_record WHERE record_id=2002"
        ),
        [format!("20:{}:{}", caller.user_id(), caller.username())]
    );
    assert_eq!(
        rows(
            database,
            "SELECT CAST(api_key_id AS TEXT)||':'||CAST(credit_account_id AS TEXT) AS value FROM credit_settlement WHERE request_record_id=2002"
        ),
        ["50:70"]
    );
    let after_ledger = rows(
        database,
        "SELECT CAST(COUNT(*) AS TEXT) AS value FROM credit_transaction",
    );
    assert_eq!(
        after_ledger[0].parse::<i64>().unwrap(),
        before_ledger[0].parse::<i64>().unwrap() + 1
    );
    assert!(matches!(
        TerminalStoreV20::persist(database.runtime().as_ref(), v20(graph, other)).await,
        Err(TerminalStoreV20Error::IdempotencyConflict)
    ));
    assert_eq!(
        rows(
            database,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM credit_transaction"
        ),
        after_ledger
    );

    let mut mixed_graph = transition::v19::input(source, &profile, 2003);
    let old = &mixed_graph.envelope;
    let mut record = old.request_record().clone();
    record
        .execution
        .as_mut()
        .unwrap()
        .credit
        .as_mut()
        .unwrap()
        .credit_account_id = 91;
    let context = old.rating_context().unwrap().clone();
    let cost = old.cost_fact().unwrap().clone();
    let settlement = TerminalCreditSettlementDraftV3::from_cost_fact(
        &cost,
        &context,
        Some(CreditSettlementAccountV3 {
            api_key_id: 50,
            credit_account_id: 91,
            account_currency: cyder_domain::credit::AccountCurrency::Usd,
        }),
    )
    .unwrap();
    mixed_graph.envelope = EvidenceEnvelopeV19::try_new(EvidenceEnvelopeV19Input {
        request_record: record,
        usage_fact: old.usage_fact().clone(),
        rating_context: Some(context),
        cost_fact: Some(cost),
        terminal_credit: settlement,
        diagnostics: vec![],
        artifact_initial_manifests: vec![],
    })
    .unwrap();
    assert!(matches!(
        TerminalStoreV20::persist(
            database.runtime().as_ref(),
            v20(mixed_graph, caller.clone())
        )
        .await,
        Err(TerminalStoreV20Error::OwnerMismatch)
    ));
    assert_eq!(
        rows(
            database,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM request_record WHERE record_id=2003"
        ),
        ["0"]
    );

    // This suite is pinned to User-foundation Source20. Keep the real historical
    // Root/version/credential relationship here; Current Key issuance is covered
    // by phase1_keys and cannot write the deliberately old schema.
    let child_id = database.runtime().id_generator().generate_id();
    database.execute_batch(format!("BEGIN;
INSERT INTO api_key(id,user_id,current_version_id,current_name,description,revision,deleted_at,created_at,updated_at) VALUES({child_id},{owner},{child_id},'shared_wallet_child',NULL,0,NULL,1,1);
INSERT INTO api_key_version(id,api_key_id,version_no,name,is_enabled,expires_at,default_action,rate_limit_rpm,max_concurrent_requests,quota_daily_requests,quota_daily_tokens,quota_monthly_tokens,created_at) VALUES({child_id},{child_id},1,'shared_wallet_child',TRUE,NULL,'DENY',NULL,NULL,NULL,NULL,NULL,1);
INSERT INTO api_key_credential(id,api_key_id,api_key_hash,key_prefix,key_last4,created_at,revoked_at) VALUES({child_id},{child_id},'{hash}','cyder-sh','hild',1,NULL);
COMMIT;", owner=caller.user_id(), hash={ use sha2::Digest; format!("{:x}",sha2::Sha256::digest(b"cyder-shared-wallet-child")) })).await.unwrap();
    assert_eq!(
        rows(
            database,
            &format!(
                "SELECT CAST(a.id AS TEXT) AS value FROM credit_account a JOIN api_key k ON k.user_id=a.user_id WHERE k.id={child_id}"
            )
        ),
        ["70"]
    );
    let mut child_graph = transition::v19::input(source, &profile, 2004);
    let old = &child_graph.envelope;
    let mut record = old.request_record().clone();
    record.api_key_id = child_id;
    record
        .execution
        .as_mut()
        .unwrap()
        .credit
        .as_mut()
        .unwrap()
        .api_key_id = child_id;
    let context = old.rating_context().unwrap().clone();
    let cost = old.cost_fact().unwrap().clone();
    let settlement = TerminalCreditSettlementDraftV3::from_cost_fact(
        &cost,
        &context,
        Some(CreditSettlementAccountV3 {
            api_key_id: child_id,
            credit_account_id: 70,
            account_currency: cyder_domain::credit::AccountCurrency::Usd,
        }),
    )
    .unwrap();
    child_graph.envelope = EvidenceEnvelopeV19::try_new(EvidenceEnvelopeV19Input {
        request_record: record,
        usage_fact: old.usage_fact().clone(),
        rating_context: Some(context),
        cost_fact: Some(cost),
        terminal_credit: settlement,
        diagnostics: vec![],
        artifact_initial_manifests: vec![],
    })
    .unwrap();
    child_graph.api_key_version_id = child_id;
    child_graph.api_key_credential_id = child_id;
    assert_eq!(
        TerminalStoreV20::persist(
            database.runtime().as_ref(),
            v20(child_graph, caller.clone())
        )
        .await
        .unwrap(),
        TerminalPersistOutcomeV20::Inserted
    );
    assert_eq!(
        rows(
            database,
            "SELECT CAST(s.api_key_id AS TEXT)||':'||CAST(s.credit_account_id AS TEXT)||':'||CAST(r.user_id AS TEXT) AS value FROM credit_settlement s JOIN request_record r ON r.record_id=s.request_record_id WHERE s.request_record_id=2004"
        ),
        [format!("{}:70:{}", child_id, caller.user_id())]
    );
    let mut streaming = transition::v19::input(source, &profile, 2005);
    streaming.actual_response_mode = "STREAMING".into();
    streaming.visibility = "body_started".into();
    assert_eq!(
        TerminalStoreV20::persist(database.runtime().as_ref(), v20(streaming, caller.clone()))
            .await
            .unwrap(),
        TerminalPersistOutcomeV20::Inserted
    );
    assert_eq!(
        rows(
            database,
            "SELECT actual_response_mode AS value FROM request_record_detail WHERE request_record_id=2005"
        ),
        ["STREAMING"]
    );

    for (record_id, status, stage, outcome, expected) in [
        (
            2006,
            EvidenceTerminalStatusV17::Failed,
            EvidenceTerminalStageV17::Upstream,
            "FAILED",
            "ERROR",
        ),
        (
            2007,
            EvidenceTerminalStatusV17::Cancelled,
            EvidenceTerminalStageV17::DownstreamDelivery,
            "INDETERMINATE",
            "CANCELLED",
        ),
    ] {
        let mut graph = with_terminal(
            transition::v19::input(source, &profile, record_id),
            status,
            stage,
            true,
        );
        graph.upstream_outcome = outcome.into();
        graph.error_code = Some("fixture_failure".into());
        assert_eq!(
            TerminalStoreV20::persist(database.runtime().as_ref(), v20(graph, caller.clone()))
                .await
                .unwrap(),
            TerminalPersistOutcomeV20::Inserted
        );
        assert_eq!(
            rows(
                database,
                &format!("SELECT status AS value FROM request_record WHERE record_id={record_id}")
            ),
            [expected]
        );
    }

    let mut predispatch = transition::v19::input(source, &profile, 2008);
    let mut predispatch_graph = envelope_input(&predispatch.envelope);
    predispatch_graph.request_record.execution = None;
    predispatch_graph.request_record.terminal.status = EvidenceTerminalStatusV17::Rejected;
    predispatch_graph.request_record.terminal.stage = EvidenceTerminalStageV17::Admission;
    predispatch_graph.request_record.terminal.downstream_formed = false;
    predispatch_graph.usage_fact = RequestUsageFact::not_applicable();
    predispatch_graph.rating_context = None;
    predispatch_graph.cost_fact = None;
    predispatch_graph.terminal_credit = None;
    predispatch.envelope = EvidenceEnvelopeV19::try_new(predispatch_graph).unwrap();
    predispatch.billing_profiles.clear();
    predispatch.channel = None;
    predispatch.upstream_outcome = "NOT_DISPATCHED".into();
    predispatch.actual_response_mode = "NOT_FORMED".into();
    predispatch.visibility = "not_visible".into();
    predispatch.upstream_request_sent_after_ms = None;
    predispatch.upstream_request_sent_at = None;
    predispatch.upstream_response_headers_after_ms = None;
    predispatch.upstream_first_body_chunk_after_ms = None;
    predispatch.max_upstream_response_idle_ms = None;
    predispatch.first_response_body_after_ms = None;
    predispatch.first_token_after_ms = None;
    predispatch.upstream_http_status = None;
    predispatch.downstream_http_status = None;
    predispatch.error_code = Some("invalid_request".into());
    assert_eq!(
        TerminalStoreV20::persist(
            database.runtime().as_ref(),
            v20(predispatch, caller.clone())
        )
        .await
        .unwrap(),
        TerminalPersistOutcomeV20::Inserted
    );
    assert_eq!(
        rows(
            database,
            "SELECT status||':'||terminal_stage AS value FROM request_record WHERE record_id=2008"
        ),
        ["ERROR:PRE_DISPATCH"]
    );
    assert_eq!(
        rows(
            database,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM cost_fact WHERE request_record_id=2008"
        ),
        ["0"]
    );
    let mixed_source = sources
        .iter()
        .find(|source| source.record_id == 1003)
        .unwrap();
    database.execute_batch("BEGIN;
        INSERT INTO model_billing_profile_version(id,profile_id,model_id,version_no,billing_mode,rate_card_id,created_at)
        VALUES(8002,30,10,2,'WALLET_AND_COST',100,3),(8003,40,20,2,'WALLET_AND_COST',600,3);
        UPDATE model_billing_profile SET current_version_id=8002,revision=revision+1,updated_at=3 WHERE id=30;
        UPDATE model_billing_profile SET current_version_id=8003,revision=revision+1,updated_at=3 WHERE id=40;
        COMMIT;").await.unwrap();
    let mixed = transition::v19::mixed_input(database, mixed_source, source, 2009).await;
    assert_eq!(
        mixed
            .envelope
            .request_record()
            .execution
            .as_ref()
            .unwrap()
            .components
            .len(),
        2
    );
    assert_eq!(
        TerminalStoreV20::persist(database.runtime().as_ref(), v20(mixed, caller))
            .await
            .unwrap(),
        TerminalPersistOutcomeV20::Inserted
    );
    let multi = TerminalStoreV19::load_summary(
        database.runtime().as_ref(),
        "00000000-0000-0000-0000-000000002009".to_owned(),
    )
    .await
    .unwrap();
    assert_eq!(multi.execution_components, 2);
    assert_eq!(multi.cost_components, 2);
    assert_eq!(multi.settlement_components, 2);
    assert_eq!(
        multi.debit_count, 1,
        "one request produces one wallet debit"
    );
    database.runtime().close_and_drain().await;
}

#[tokio::test]
async fn sqlite_v20_terminal_graph_is_atomic_owner_checked_and_idempotent() {
    let database =
        TestDatabase::new_sqlite_source16_default("user_foundation_terminal.sqlite").await;
    assert_terminal_v20(&database).await;
}

#[tokio::test]
#[ignore = "requires dedicated loopback PostgreSQL 17 cyder_user_foundation_test"]
async fn postgres17_v20_terminal_graph_is_atomic_owner_checked_and_idempotent() {
    let url = baseline::accounting::dedicated_postgres_url(baseline::POSTGRES_DATABASE);
    TestDatabase::reset_dedicated_postgres17_schema(&url, baseline::POSTGRES_DATABASE, "postgres");
    let database = TestDatabase::new_postgres_source16(&url).await;
    assert_terminal_v20(&database).await;
}
