use cyder_domain::{canonical::ContentDigest, model_diagnostics::DiagnosticRequestContext};
use diesel::{
    QueryableByName,
    sql_types::{Binary, Text},
};
use thiserror::Error;

use crate::{
    error::PersistenceError,
    runtime::{DatabaseRuntime, DatabaseWorkload, db_execute as async_db_execute},
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PreparedRequestDiagnosticContextV1 {
    pub schema_version: i64,
    pub entry_kind: String,
    pub case_id: String,
    pub template_version: i64,
    pub step_ordinal: i64,
    pub provider_id: i64,
    pub provider_version_id: i64,
    pub model_id: i64,
    pub model_version_id: i64,
    pub channel_type: String,
    pub api_id: String,
    pub request_contract: String,
    pub operation: String,
    pub is_stream: bool,
    pub provider_credential_id: i64,
    pub credential_form: String,
    pub payload: String,
    pub digest: Vec<u8>,
    pub created_at: i64,
}

#[derive(Debug, Error)]
pub enum RequestDiagnosticContextRepositoryError {
    #[error(transparent)]
    Persistence(#[from] PersistenceError),
    #[error("request diagnostic context is invalid or inconsistent")]
    InvalidContext,
}

impl From<diesel::result::Error> for RequestDiagnosticContextRepositoryError {
    fn from(value: diesel::result::Error) -> Self {
        Self::Persistence(value.into())
    }
}

impl PreparedRequestDiagnosticContextV1 {
    pub fn try_new(
        context: &DiagnosticRequestContext,
        created_at: i64,
    ) -> Result<Self, RequestDiagnosticContextRepositoryError> {
        if created_at < 0 {
            return Err(RequestDiagnosticContextRepositoryError::InvalidContext);
        }
        let selection = context.selection();
        let identity = selection.identity();
        let credential_form = identity
            .rules_definition()
            .map_err(|_| RequestDiagnosticContextRepositoryError::InvalidContext)?
            .credential_form();
        Ok(Self {
            schema_version: i64::from(context.schema_version()),
            entry_kind: enum_text(&context.entry_kind())?,
            case_id: enum_text(&context.case_id())?,
            template_version: i64::from(context.template_version()),
            step_ordinal: i64::from(context.step_ordinal()),
            provider_id: identity.provider_id(),
            provider_version_id: identity.provider_version_id(),
            model_id: identity.model_id(),
            model_version_id: identity.model_version_id(),
            channel_type: enum_text(&identity.api().channel_type)?,
            api_id: identity.api().api_id.as_str().to_string(),
            request_contract: enum_text(&identity.request_contract())?,
            operation: enum_text(&selection.operation())?,
            is_stream: selection.is_stream(),
            provider_credential_id: selection.credential_id(),
            credential_form: enum_text(&credential_form)?,
            payload: context
                .canonical_payload()
                .map_err(|_| RequestDiagnosticContextRepositoryError::InvalidContext)?,
            digest: context
                .content_digest()
                .map_err(|_| RequestDiagnosticContextRepositoryError::InvalidContext)?
                .as_bytes()
                .to_vec(),
            created_at,
        })
    }

    pub fn canonical_size_bytes(&self) -> usize {
        self.payload.len()
    }
}

#[derive(QueryableByName)]
struct StoredContextRow {
    #[diesel(sql_type = Text)]
    context_payload: String,
    #[diesel(sql_type = Binary)]
    context_sha256: Vec<u8>,
}

pub struct RequestDiagnosticContextRepository;

impl RequestDiagnosticContextRepository {
    pub async fn load_by_request_id(
        database: &DatabaseRuntime,
        request_id: String,
    ) -> Result<Option<DiagnosticRequestContext>, RequestDiagnosticContextRepositoryError> {
        let row = database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, no_models, {
                        diesel_async::RunQueryDsl::get_result::<StoredContextRow>(
                            diesel::sql_query("SELECT d.context_payload,d.context_sha256 FROM request_diagnostic_context d JOIN request_record r ON r.record_id=d.request_record_id WHERE r.request_id=$1")
                                .bind::<Text, _>(&request_id),
                            &mut **conn,
                        )
                        .await
                        .optional()
                        .map_err(PersistenceError::from)
                        .map_err(RequestDiagnosticContextRepositoryError::from)
                    })
                })
            })
            .await?;
        row.map(|row| {
            let context = DiagnosticRequestContext::decode(&row.context_payload)
                .map_err(|_| RequestDiagnosticContextRepositoryError::InvalidContext)?;
            let stored = ContentDigest::try_from_slice(&row.context_sha256)
                .map_err(|_| RequestDiagnosticContextRepositoryError::InvalidContext)?;
            if context
                .content_digest()
                .map_err(|_| RequestDiagnosticContextRepositoryError::InvalidContext)?
                != stored
            {
                return Err(RequestDiagnosticContextRepositoryError::InvalidContext);
            }
            Ok(context)
        })
        .transpose()
    }
}

fn enum_text<T: serde::Serialize>(
    value: &T,
) -> Result<String, RequestDiagnosticContextRepositoryError> {
    match serde_json::to_value(value)
        .map_err(|_| RequestDiagnosticContextRepositoryError::InvalidContext)?
    {
        serde_json::Value::String(value) => Ok(value),
        _ => Err(RequestDiagnosticContextRepositoryError::InvalidContext),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        TestDatabase,
        runtime::DatabaseBackendKind,
        terminal_v17::{TerminalPersistOutcomeV17, TerminalRequestInputV17, TerminalStoreV17},
    };
    use cyder_domain::{
        channel::{
            ApiRequestContractId, CHANNEL_RULES_VERSION, ChannelApiId, ChannelApiIdentity,
            ChannelType, FrozenChannelApiIdentity, FrozenChannelApiIdentityInput,
            GenerationApiPolicy,
        },
        enums::{DownstreamProtocol, RequestOperation},
        model_diagnostics::{
            DIAGNOSTIC_REQUEST_CONTEXT_SCHEMA_VERSION, DIAGNOSTIC_TEMPLATE_VERSION,
            DiagnosticCaseId, DiagnosticEntryKind, DiagnosticRequestContextInput,
        },
        request_evidence::{
            DiagnosticApiSelectionProof, FrozenGenerationApiPolicy, RequestRecordId,
            v17::{
                EvidenceEnvelopeV17, EvidenceEnvelopeV17Input, EvidenceTerminalStageV17,
                EvidenceTerminalStatusV17, EvidenceTerminalV17, RequestRecordV17,
            },
        },
        usage::v2::RequestUsageFact,
    };

    fn context(request_id: &str, case_id: DiagnosticCaseId) -> DiagnosticRequestContext {
        let identity = FrozenChannelApiIdentity::try_new_current(FrozenChannelApiIdentityInput {
            provider_id: 1,
            provider_version_id: 2,
            model_id: 10,
            model_version_id: 11,
            api: ChannelApiIdentity {
                channel_type: ChannelType::Openai,
                api_id: ChannelApiId::ChatCompletions,
            },
            request_contract: ApiRequestContractId::ChatCompletions,
            rules_version: CHANNEL_RULES_VERSION,
        })
        .unwrap();
        let selection = DiagnosticApiSelectionProof::capture(
            DiagnosticEntryKind::ModelAdvanced,
            case_id,
            identity,
            RequestOperation::Conversation,
            false,
            3,
            true,
            true,
            true,
            true,
            FrozenGenerationApiPolicy::capture(
                1,
                2,
                ChannelType::Openai,
                GenerationApiPolicy::initial(ChannelType::Openai),
            )
            .unwrap(),
        )
        .unwrap();
        DiagnosticRequestContext::try_new(DiagnosticRequestContextInput {
            schema_version: DIAGNOSTIC_REQUEST_CONTEXT_SCHEMA_VERSION,
            request_id: RequestRecordId::parse(request_id).unwrap(),
            entry_kind: DiagnosticEntryKind::ModelAdvanced,
            case_id,
            template_version: DIAGNOSTIC_TEMPLATE_VERSION,
            step_ordinal: 1,
            selection,
        })
        .unwrap()
    }

    fn terminal_input(
        request_id: &str,
        record_id: i64,
        case_id: DiagnosticCaseId,
    ) -> TerminalRequestInputV17 {
        let record = RequestRecordV17::try_new(RequestRecordV17 {
            request_id: RequestRecordId::parse(request_id).unwrap(),
            api_key_id: 50,
            operation: RequestOperation::Conversation,
            downstream_protocol: DownstreamProtocol::Openai,
            execution: None,
            terminal: EvidenceTerminalV17 {
                status: EvidenceTerminalStatusV17::Rejected,
                stage: EvidenceTerminalStageV17::PreDispatch,
                downstream_formed: false,
            },
        })
        .unwrap();
        TerminalRequestInputV17 {
            record_id,
            api_key_version_id: 51,
            api_key_credential_id: 52,
            client_request_id: None,
            client_ip: None,
            logical_model_id: None,
            logical_model_version_id: None,
            requested_model_name: "model".into(),
            base_requested_model_name: Some("model".into()),
            resolved_patch_suffix: None,
            requested_model_namespace: "PHYSICAL".into(),
            requested_model_variant: "BASE".into(),
            visibility: "not_visible".into(),
            upstream_outcome: "NOT_DISPATCHED".into(),
            actual_response_mode: "NOT_FORMED".into(),
            error_code: Some("INVALID_REQUEST_ERROR".into()),
            received_at: 90,
            persisted_at: 110,
            total_duration_ms: 20,
            upstream_request_sent_after_ms: None,
            first_response_body_after_ms: None,
            first_token_after_ms: None,
            upstream_request_sent_at: None,
            upstream_response_headers_after_ms: None,
            upstream_first_body_chunk_after_ms: None,
            max_upstream_response_idle_ms: None,
            downstream_route_id: "diagnostic.internal".into(),
            upstream_http_status: None,
            downstream_http_status: Some(400),
            error_http_status: Some(400),
            timeout_phase: None,
            retry_after_seconds: None,
            error_summary: Some("pre-dispatch rejection".into()),
            error_summary_truncated: Some(false),
            error_summary_original_bytes: Some(22),
            channel: None,
            diagnostic_context: Some(
                PreparedRequestDiagnosticContextV1::try_new(&context(request_id, case_id), 110)
                    .unwrap(),
            ),
            billing_profiles: Vec::new(),
            envelope: EvidenceEnvelopeV17::try_new(EvidenceEnvelopeV17Input {
                request_record: record,
                usage_fact: RequestUsageFact::not_applicable(),
                rating_context: None,
                cost_fact: None,
                terminal_credit: None,
                diagnostics: Vec::new(),
                artifact_initial_manifests: Vec::new(),
            })
            .unwrap(),
        }
    }

    async fn seed(database: &TestDatabase) {
        let secret = match database.runtime().backend() {
            DatabaseBackendKind::Sqlite => "X'01',X'02'",
            DatabaseBackendKind::Postgres => "decode('01','hex'),decode('02','hex')",
        };
        database
            .execute_batch(format!(
                "BEGIN;
                 INSERT INTO provider(id,current_version_id,provider_key,current_name,revision,created_at,updated_at) VALUES(1,2,'diagnostic-provider','Diagnostic Provider',0,1,1);
                 INSERT INTO provider_version(id,provider_id,version_no,name,is_enabled,credential_selection_mode,created_at,channel_type,config_structure_version,config_json) VALUES(2,1,1,'Diagnostic Provider',TRUE,'QUEUE',1,'OPENAI',1,'{{}}');
                 INSERT INTO provider_credential(id,provider_id,credential_form,key_prefix,key_last4,secret_ciphertext,secret_nonce,secret_format_version,secret_key_fingerprint,secret_hmac,is_enabled,created_at,updated_at) VALUES(3,1,'API_KEY','sk-test','test',{secret},1,'fixture-fingerprint','fixture-hmac',TRUE,1,1);
                 INSERT INTO model(id,provider_id,current_version_id,current_public_name,revision,created_at,updated_at) VALUES(10,1,11,'model',0,1,1);
                 INSERT INTO model_version(id,model_id,provider_id,version_no,public_name,upstream_model_name,is_enabled,direct_access_enabled,created_at) VALUES(11,10,1,1,'model','upstream',TRUE,TRUE,1);
                 INSERT INTO model_version_capability(model_version_id,capability) VALUES(11,'CONVERSATION');
                 INSERT INTO api_key(id,current_version_id,current_name,revision,created_at,updated_at) VALUES(50,51,'diagnostic-key',0,1,1);
                 INSERT INTO api_key_version(id,api_key_id,version_no,name,is_enabled,default_action,created_at) VALUES(51,50,1,'diagnostic-key',TRUE,'ALLOW',1);
                 INSERT INTO api_key_credential(id,api_key_id,api_key_hash,key_prefix,key_last4,created_at) VALUES(52,50,'fixture-hash','cyde','last',1);
                 COMMIT;"
            ))
            .await
            .unwrap();
    }

    async fn exercise_context_contract(database: &TestDatabase) {
        seed(database).await;
        let request_id = "14000000-0000-4000-8000-000000000001";
        let input = terminal_input(
            request_id,
            1001,
            DiagnosticCaseId::ConversationTextNonStreaming,
        );
        assert_eq!(
            TerminalStoreV17::persist(database.runtime().as_ref(), input.clone())
                .await
                .unwrap(),
            TerminalPersistOutcomeV17::Inserted
        );
        assert_eq!(
            RequestDiagnosticContextRepository::load_by_request_id(
                database.runtime().as_ref(),
                request_id.into(),
            )
            .await
            .unwrap()
            .unwrap()
            .case_id(),
            DiagnosticCaseId::ConversationTextNonStreaming
        );
        assert_eq!(
            TerminalStoreV17::persist(database.runtime().as_ref(), input)
                .await
                .unwrap(),
            TerminalPersistOutcomeV17::Existing
        );
        assert!(matches!(
            TerminalStoreV17::persist(
                database.runtime().as_ref(),
                terminal_input(request_id, 1001, DiagnosticCaseId::ConversationReasoning,),
            )
            .await,
            Err(crate::terminal_v17::TerminalStoreV17Error::IdempotencyConflict)
        ));
        database
            .execute_batch("DELETE FROM request_record WHERE record_id=1001;")
            .await
            .unwrap();
        assert!(
            RequestDiagnosticContextRepository::load_by_request_id(
                database.runtime().as_ref(),
                request_id.into(),
            )
            .await
            .unwrap()
            .is_none()
        );
    }

    #[tokio::test]
    async fn sqlite_request_diagnostic_context_is_atomic_and_idempotent() {
        let database = TestDatabase::new_sqlite_source16_default("diagnostic-context.sqlite").await;
        exercise_context_contract(&database).await;
        exercise_template_upgrade_contract(&database).await;
    }

    async fn exercise_template_upgrade_contract(database: &TestDatabase) {
        let up = match database.runtime().backend() {
            DatabaseBackendKind::Sqlite => include_str!(
                "../../migrations/sqlite_r102/2026-09-23-100000_diagnostic_template_v2/up.sql"
            ),
            DatabaseBackendKind::Postgres => include_str!(
                "../../migrations/postgres_r102/2026-09-23-100000_diagnostic_template_v2/up.sql"
            ),
        };
        // Recreate the previous constraint in this isolated fixture, insert V1
        // evidence, then exercise the actual forward migration over that data.
        database
            .execute_batch(up.replace("template_version IN (1, 2)", "template_version = 1"))
            .await
            .unwrap();
        let request_id = "14000000-0000-4000-8000-000000000002";
        let mut historical: DiagnosticRequestContextInput = serde_json::from_str(
            &context(request_id, DiagnosticCaseId::ConversationTextNonStreaming)
                .canonical_payload()
                .unwrap(),
        )
        .unwrap();
        historical.template_version = 1;
        let historical = DiagnosticRequestContext::try_new(historical).unwrap();
        let mut old_input = terminal_input(
            request_id,
            1002,
            DiagnosticCaseId::ConversationTextNonStreaming,
        );
        old_input.diagnostic_context =
            Some(PreparedRequestDiagnosticContextV1::try_new(&historical, 110).unwrap());
        TerminalStoreV17::persist(database.runtime().as_ref(), old_input.clone())
            .await
            .unwrap();
        database.execute_batch(up).await.unwrap();
        assert_eq!(
            RequestDiagnosticContextRepository::load_by_request_id(
                database.runtime().as_ref(),
                request_id.into()
            )
            .await
            .unwrap()
            .unwrap(),
            historical
        );
        assert_eq!(
            TerminalStoreV17::persist(database.runtime().as_ref(), old_input)
                .await
                .unwrap(),
            TerminalPersistOutcomeV17::Existing
        );
        let new_id = "14000000-0000-4000-8000-000000000003";
        let mut v2_payload: DiagnosticRequestContextInput = serde_json::from_str(
            &context(new_id, DiagnosticCaseId::ConversationTextNonStreaming)
                .canonical_payload()
                .unwrap(),
        )
        .unwrap();
        v2_payload.template_version = 2;
        let v2_context = DiagnosticRequestContext::try_new(v2_payload).unwrap();
        let mut v2_input =
            terminal_input(new_id, 1003, DiagnosticCaseId::ConversationTextNonStreaming);
        v2_input.diagnostic_context =
            Some(PreparedRequestDiagnosticContextV1::try_new(&v2_context, 110).unwrap());
        TerminalStoreV17::persist(database.runtime().as_ref(), v2_input)
            .await
            .unwrap();
        assert_eq!(
            RequestDiagnosticContextRepository::load_by_request_id(
                database.runtime().as_ref(),
                new_id.into()
            )
            .await
            .unwrap()
            .unwrap()
            .template_version(),
            2
        );
        assert!(database.execute_batch("UPDATE request_diagnostic_context SET created_at=111 WHERE request_record_id=1002;").await.is_err());
    }

    #[tokio::test]
    #[ignore = "requires the dedicated PostgreSQL 17 CYDER_TEST_POSTGRES_URL database"]
    async fn postgres17_request_diagnostic_context_matches_sqlite_contract() {
        let database_url = std::env::var("CYDER_TEST_POSTGRES_URL").expect(
            "CYDER_TEST_POSTGRES_URL must target the dedicated PostgreSQL 17 test database",
        );
        TestDatabase::reset_dedicated_postgres17_schema(
            &database_url,
            "cyder_schema_test",
            "postgres",
        );
        let database = TestDatabase::new_postgres(&database_url).await;
        exercise_context_contract(&database).await;
        exercise_template_upgrade_contract(&database).await;
    }
}
