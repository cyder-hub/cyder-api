//! V20 native financial graph plus its independently hashed safe adjunct.
#[path = "../user_foundation_transition/mod.rs"]
mod transition;
use super::{previous::foundation, rows, start};
use cyder_database::{
    TestDatabase,
    catalog_v2::accounting_historical::SourceAccountingRepository as CatalogV2Repository,
    runtime::DatabaseBackendKind,
    sensitive_content::{PreparedSensitiveContentSummaryV1, SensitiveSummaryRepository},
    terminal_v20::{
        TerminalPersistOutcomeV20, TerminalRequestInputV20, TerminalStoreV20, TerminalStoreV20Error,
    },
};
use cyder_domain::{
    request_evidence::{
        v19::EvidenceEnvelopeV19Input,
        v20::{EvidenceEnvelopeV20, EvidenceEnvelopeV20Input},
    },
    sensitive_content::{
        EvaluationStatus, SensitiveContentSummaryInputV1, SensitiveContentSummaryV1,
    },
    user::UserIdentity,
};

pub async fn assert_terminal(database: &TestDatabase, present_first: bool) {
    let sources = foundation::seed(database).await;
    let old = transition::v19::seed(database, &sources).await;
    let historical_digest = old.envelope.content_digest().to_owned();
    assert!(transition::apply(database, false).unwrap());
    database.execute_batch("UPDATE manager_credential SET password_verifier='$argon2id$v=19$m=65536,t=3,p=4$cjEwM2ZpeHR1cmUtc2FsdA$lFnBotgnJ4vdftDBfxBvNZ1SjhkVqx2wmVIA2rXAI00'").await.unwrap();
    drop(start(database).unwrap());
    let owner=rows(database,"SELECT CAST(u.id AS TEXT)||':'||u.username AS value FROM users u JOIN api_key k ON k.user_id=u.id WHERE k.id=50")[0].clone();
    let (id, name) = owner.split_once(':').unwrap();
    let user = UserIdentity::try_new(id.parse::<i64>().unwrap(), name).unwrap();
    let profile = CatalogV2Repository::get_accounting_profile(database, 42)
        .await
        .unwrap();
    let mut graph = transition::v19::input(
        sources.iter().find(|v| v.record_id == 1004).unwrap(),
        &profile,
        2002,
    );
    graph.diagnostic_context = Some(diagnostic_context(&graph));
    graph.channel.as_mut().unwrap().selection_reason = "ADMIN_DIAGNOSTIC".into();
    let source = &graph.envelope;
    let envelope = EvidenceEnvelopeV20::try_new(EvidenceEnvelopeV20Input {
        user_identity: user.clone(),
        graph: EvidenceEnvelopeV19Input {
            request_record: source.request_record().clone(),
            usage_fact: source.usage_fact().clone(),
            rating_context: source.rating_context().cloned(),
            cost_fact: source.cost_fact().cloned(),
            terminal_credit: source.terminal_credit().cloned(),
            diagnostics: source.diagnostics().to_vec(),
            artifact_initial_manifests: source.artifact_initial_manifests().to_vec(),
        },
    })
    .unwrap();
    let digest = envelope.content_digest().to_owned();
    let provider = envelope
        .request_record()
        .execution
        .as_ref()
        .unwrap()
        .components
        .iter()
        .find(|c| c.role == cyder_domain::usage::v2::UsageComponentRole::Primary)
        .unwrap()
        .provider_id;
    let facts = SensitiveContentSummaryInputV1 {
        schema_version: 1,
        request_id: envelope.request_id().clone(),
        user_id: user.user_id(),
        provider_id: Some(provider),
        policy_revision: Some(5),
        catalog_version: 1,
        status: EvaluationStatus::Evaluated,
        candidates: 0,
        replacements: 0,
        mappings: 0,
        restorations: 0,
        failure_reason: None,
        rules: vec![],
    };
    let mut facts = facts;
    facts.candidates = 1;
    facts.rules = vec![cyder_domain::sensitive_content::RuleSummary {
        rule_id: cyder_domain::sensitive_content::RuleId::Preset(
            cyder_domain::sensitive_content::PresetId::PrivateKey,
        ),
        action: cyder_domain::sensitive_content::RuleAction::Replace,
        candidates: 1,
        replacements: 0,
    }];
    let summary = SensitiveContentSummaryV1::try_new(facts.clone()).unwrap();
    let prepared = PreparedSensitiveContentSummaryV1::try_new(&summary).unwrap();
    let plain = TerminalRequestInputV20 {
        graph,
        envelope,
        sensitive_content_summary: None,
    };
    let mut protected = plain.clone();
    protected.sensitive_content_summary = Some(prepared.clone());
    assert_eq!(
        protected.canonical_size_bytes() - plain.canonical_size_bytes(),
        prepared.canonical_size_bytes()
    );
    assert_eq!(protected.envelope.content_digest(), digest);
    let mut bad = protected.clone();
    bad.sensitive_content_summary.as_mut().unwrap().digest[0] ^= 1;
    assert!(matches!(
        TerminalStoreV20::persist(&database.runtime(), bad).await,
        Err(TerminalStoreV20Error::InvalidInput)
    ));
    for mismatch in [0, 1, 2] {
        let mut invalid = facts.clone();
        match mismatch {
            0 => invalid.user_id += 1,
            1 => {
                invalid.request_id = cyder_domain::request_evidence::RequestRecordId::parse(
                    "00000000-0000-0000-0000-000000002099",
                )
                .unwrap()
            }
            _ => invalid.provider_id = Some(provider + 1),
        }
        let mut input = protected.clone();
        input.sensitive_content_summary = Some(
            PreparedSensitiveContentSummaryV1::try_new(
                &SensitiveContentSummaryV1::try_new(invalid).unwrap(),
            )
            .unwrap(),
        );
        assert!(matches!(
            TerminalStoreV20::persist(&database.runtime(), input).await,
            Err(TerminalStoreV20Error::InvalidInput)
        ));
    }
    if present_first {
        let before = foundation::accounting::snapshot::finance(database);
        let reject = match database.backend() {
            DatabaseBackendKind::Sqlite => {
                "CREATE TRIGGER test_sensitive_summary_failure BEFORE INSERT ON request_sensitive_content_summary BEGIN SELECT RAISE(ABORT,'synthetic summary write failure'); END;"
            }
            DatabaseBackendKind::Postgres => {
                "CREATE FUNCTION test_sensitive_summary_failure() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN RAISE EXCEPTION 'synthetic summary write failure'; END $$; CREATE TRIGGER test_sensitive_summary_failure BEFORE INSERT ON request_sensitive_content_summary FOR EACH ROW EXECUTE FUNCTION test_sensitive_summary_failure();"
            }
        };
        database.execute_batch(reject).await.unwrap();
        assert!(matches!(
            TerminalStoreV20::persist(&database.runtime(), protected.clone()).await,
            Err(TerminalStoreV20Error::Persistence(_))
        ));
        assert_eq!(
            foundation::accounting::snapshot::finance(database),
            before,
            "summary failure must roll back financial graph and ledger"
        );
        assert_eq!(
            rows(
                database,
                "SELECT CAST(COUNT(*) AS TEXT) AS value FROM request_record WHERE record_id=2002"
            ),
            ["0"]
        );
        assert!(
            SensitiveSummaryRepository::load_by_request_id(
                &database.runtime(),
                facts.request_id.as_str().to_owned()
            )
            .await
            .unwrap()
            .is_none()
        );
        assert_eq!(
            rows(
                database,
                "SELECT CAST(COUNT(*) AS TEXT) AS value FROM request_diagnostic_context WHERE request_record_id=2002"
            ),
            ["0"]
        );
        let drop = match database.backend() {
            DatabaseBackendKind::Sqlite => "DROP TRIGGER test_sensitive_summary_failure;",
            DatabaseBackendKind::Postgres => {
                "DROP TRIGGER test_sensitive_summary_failure ON request_sensitive_content_summary; DROP FUNCTION test_sensitive_summary_failure();"
            }
        };
        database.execute_batch(drop).await.unwrap();
    }
    let first = if present_first {
        protected.clone()
    } else {
        plain.clone()
    };
    assert_eq!(
        TerminalStoreV20::persist(&database.runtime(), first.clone())
            .await
            .unwrap(),
        TerminalPersistOutcomeV20::Inserted
    );
    let after = foundation::accounting::snapshot::finance(database);
    assert_eq!(
        TerminalStoreV20::persist(&database.runtime(), first.clone())
            .await
            .unwrap(),
        TerminalPersistOutcomeV20::Existing
    );
    let mut no_context = first.clone();
    no_context.graph.diagnostic_context = None;
    no_context.graph.channel.as_mut().unwrap().selection_reason = "INSTANCE_DEFAULT".into();
    assert!(matches!(
        TerminalStoreV20::persist(&database.runtime(), no_context).await,
        Err(TerminalStoreV20Error::IdempotencyConflict)
    ));
    assert_eq!(
        rows(
            database,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM request_diagnostic_context WHERE request_record_id=2002"
        ),
        ["1"]
    );
    let opposite = if present_first {
        plain
    } else {
        protected.clone()
    };
    assert!(matches!(
        TerminalStoreV20::persist(&database.runtime(), opposite).await,
        Err(TerminalStoreV20Error::IdempotencyConflict)
    ));
    let mut changed = facts.clone();
    changed.policy_revision = Some(6);
    let mut input = protected;
    input.sensitive_content_summary = Some(
        PreparedSensitiveContentSummaryV1::try_new(
            &SensitiveContentSummaryV1::try_new(changed).unwrap(),
        )
        .unwrap(),
    );
    assert!(matches!(
        TerminalStoreV20::persist(&database.runtime(), input).await,
        Err(TerminalStoreV20Error::IdempotencyConflict)
    ));
    assert_eq!(
        foundation::accounting::snapshot::finance(database),
        after,
        "idempotency conflicts must not debit again"
    );
    assert_eq!(
        SensitiveSummaryRepository::load_by_request_id(
            &database.runtime(),
            facts.request_id.as_str().to_owned()
        )
        .await
        .unwrap(),
        present_first.then_some(summary)
    );
    assert_eq!(old.envelope.content_digest(), historical_digest);
}

fn diagnostic_context(
    graph: &cyder_database::terminal_v19::TerminalRequestInputV19,
) -> cyder_database::model_diagnostics::PreparedRequestDiagnosticContextV1 {
    use cyder_domain::request_evidence::{DiagnosticApiSelectionProof, FrozenGenerationApiPolicy};
    use cyder_domain::{channel::*, enums::RequestOperation, model_diagnostics::*};
    let record = graph.envelope.request_record();
    let execution = record.execution.as_ref().unwrap();
    let primary = execution
        .components
        .iter()
        .find(|c| c.role == cyder_domain::usage::v2::UsageComponentRole::Primary)
        .unwrap();
    let channel = graph.channel.as_ref().unwrap();
    // This Source21 diagnostic fixture retains its original Rules6 identity.
    let identity = FrozenChannelApiIdentity::try_from(FrozenChannelApiIdentityInput {
        provider_id: primary.provider_id,
        provider_version_id: channel.provider_version_id,
        model_id: primary.model_id,
        model_version_id: primary.model_version_id,
        api: execution.actual_api,
        request_contract: execution.request_contract,
        rules_version: ChannelRulesVersion(6),
    })
    .unwrap();
    let selection = DiagnosticApiSelectionProof::capture(
        DiagnosticEntryKind::ModelAdvanced,
        DiagnosticCaseId::ConversationTextNonStreaming,
        identity,
        RequestOperation::Conversation,
        false,
        channel.provider_credential_id,
        true,
        true,
        true,
        true,
        FrozenGenerationApiPolicy::try_from(
            cyder_domain::request_evidence::FrozenGenerationApiPolicyInput {
                schema_version: 1,
                provider_id: primary.provider_id,
                provider_version_id: channel.provider_version_id,
                channel_type: execution.actual_api.channel_type,
                rules_version: ChannelRulesVersion(6),
                policy: GenerationApiPolicy::initial(execution.actual_api.channel_type),
            },
        )
        .unwrap(),
    )
    .unwrap();
    let context = DiagnosticRequestContext::try_new(DiagnosticRequestContextInput {
        schema_version: DIAGNOSTIC_REQUEST_CONTEXT_SCHEMA_VERSION,
        request_id: record.request_id.clone(),
        entry_kind: DiagnosticEntryKind::ModelAdvanced,
        case_id: DiagnosticCaseId::ConversationTextNonStreaming,
        template_version: DIAGNOSTIC_TEMPLATE_VERSION,
        step_ordinal: 1,
        selection,
    })
    .unwrap();
    cyder_database::model_diagnostics::PreparedRequestDiagnosticContextV1::try_new(
        &context,
        graph.persisted_at,
    )
    .unwrap()
}
