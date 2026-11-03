//! Reuse the retained accounting/login/User transition graph for native builder tests.
#![allow(dead_code, unused_imports)]

#[path = "../user_foundation_baseline/mod.rs"]
#[allow(dead_code)]
pub mod baseline;
#[path = "../user_login_baseline/mod.rs"]
#[allow(dead_code)]
pub mod login;
#[path = "../user_foundation_transition/mod.rs"]
#[allow(dead_code)]
pub mod transition;

use cyder_database::{
    CandidateFailure, TestDatabase,
    catalog_v2::CatalogV2Repository,
    runtime::DatabaseBackendKind,
    source27_query_v2::QueryV2Repository,
    startup::StartupDatabaseConnection,
    terminal_v19::TerminalRequestInputV19,
    terminal_v20::{TerminalRequestInputV20, TerminalStoreV20},
};
use cyder_domain::{
    credit::AccountCurrency,
    request_evidence::{
        v19::{EvidenceEnvelopeV19, EvidenceEnvelopeV19Input},
        v20::{EvidenceEnvelopeV20, EvidenceEnvelopeV20Input},
    },
    user::UserIdentity,
};
use diesel::{Connection, connection::SimpleConnection};
use std::time::Duration;

use baseline::accounting::snapshot::rows;

const PG_DATABASE: &str = "cyder_pre1_self_statistics_test";
const NOW: i64 = 1_800_000_000_000;
const VERIFIER: &str = "$argon2id$v=19$m=65536,t=3,p=4$cjEwM2ZpeHR1cmUtc2FsdA$lFnBotgnJ4vdftDBfxBvNZ1SjhkVqx2wmVIA2rXAI00";

pub fn start(database: &TestDatabase) -> Result<(), String> {
    StartupDatabaseConnection::establish_facts_only27_with_currency_for_test(
        database.database_url(),
        Duration::from_secs(5),
        database.runtime().id_generator(),
        AccountCurrency::Usd,
    )
    .map(|_| ())
    .map_err(|error| error.to_string())
}

fn scalar(database: &TestDatabase, sql: &str) -> i64 {
    rows(database, sql)[0].parse().unwrap()
}

pub async fn install_21(
    database: &TestDatabase,
) -> (
    TerminalRequestInputV19,
    Vec<cyder_database::terminal_v18::TerminalRequestInputV18>,
) {
    let sources = baseline::seed(database).await;
    let graph = transition::v19::seed(database, &sources).await;
    assert!(transition::apply(database, false).unwrap());
    database
        .execute_batch(format!(
            "UPDATE manager_credential SET password_verifier='{VERIFIER}'"
        ))
        .await
        .unwrap();
    assert!(
        database
            .apply_candidate_user_login(AccountCurrency::Usd, NOW, CandidateFailure::None)
            .unwrap()
    );
    let assets = match database.backend() {
        DatabaseBackendKind::Sqlite => [
            (
                "20260929120000",
                include_str!(
                    "../../../migrations/sqlite_r102/2026-09-29-120000_user_console_phase2/up.sql"
                ),
            ),
            (
                "20260930120000",
                include_str!(
                    "../../../migrations/sqlite_r102/2026-09-30-120000_sensitive_content/up.sql"
                ),
            ),
            (
                "20261001120000",
                include_str!("../../../migrations/sqlite_r102/2026-10-01-120000_user_roles/up.sql"),
            ),
        ],
        DatabaseBackendKind::Postgres => [
            (
                "20260929120000",
                include_str!(
                    "../../../migrations/postgres_r102/2026-09-29-120000_user_console_phase2/up.sql"
                ),
            ),
            (
                "20260930120000",
                include_str!(
                    "../../../migrations/postgres_r102/2026-09-30-120000_sensitive_content/up.sql"
                ),
            ),
            (
                "20261001120000",
                include_str!(
                    "../../../migrations/postgres_r102/2026-10-01-120000_user_roles/up.sql"
                ),
            ),
        ],
    };
    let sql = assets
        .iter()
        .map(|(version, sql)| {
            format!("{sql}\nINSERT INTO __diesel_schema_migrations(version) VALUES('{version}');")
        })
        .collect::<Vec<_>>()
        .join("\n");
    match database.backend() {
        DatabaseBackendKind::Sqlite => {
            let mut conn = diesel::SqliteConnection::establish(database.database_url()).unwrap();
            conn.batch_execute(&format!("PRAGMA foreign_keys=OFF; PRAGMA legacy_alter_table=ON; BEGIN IMMEDIATE; {sql} COMMIT; PRAGMA legacy_alter_table=OFF; PRAGMA foreign_keys=ON;")).unwrap();
            assert_eq!(
                scalar(
                    database,
                    "SELECT CAST(COUNT(*) AS TEXT) AS value FROM pragma_foreign_key_check"
                ),
                0
            );
        }
        DatabaseBackendKind::Postgres => {
            let mut conn = diesel::PgConnection::establish(database.database_url()).unwrap();
            conn.batch_execute(&format!("BEGIN; {sql} COMMIT;"))
                .unwrap();
        }
    }
    assert_eq!(baseline::markers(database).len(), 21);
    assert_eq!(
        database.statistics_schema_epoch(),
        1,
        "the pinned historical boundary remains epoch 1 until migration 22"
    );
    (graph, sources)
}

pub fn native(graph: TerminalRequestInputV19, database: &TestDatabase) -> TerminalRequestInputV20 {
    let key_id = graph.envelope.request_record().api_key_id;
    let identity=rows(database, &format!("SELECT CAST(u.id AS TEXT)||':'||u.username AS value FROM users u JOIN api_key k ON k.user_id=u.id WHERE k.id={key_id}"))[0].clone();
    let (id, name) = identity.split_once(':').unwrap();
    let source = &graph.envelope;
    let envelope = EvidenceEnvelopeV20::try_new(EvidenceEnvelopeV20Input {
        user_identity: UserIdentity::try_new(id.parse::<i64>().unwrap(), name).unwrap(),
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
    TerminalRequestInputV20 {
        graph,
        envelope,
        sensitive_content_summary: None,
    }
}

pub fn diagnostic_context(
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
pub mod maximum;

pub mod oracle;
