//! Owned, native saved facts for the phase-three production/Chrome read gate.
#![cfg(unix)]

use argon2::{
    Algorithm, Argon2, Params, Version,
    password_hash::{PasswordHasher, SaltString},
};
use cyder_api::{
    config::SecretEncryptionConfig,
    service::secret_encryption::{SecretDomain, SecretEncryptionService, SensitiveSecret},
};
use cyder_database::{
    terminal_v22 as old,
    terminal_v23::*,
    test_support::{phase2_terminal, phase3_preparation, phase3_terminal as fixture, source29},
    user_auth::{
        BootstrapAdminInput, CreateAuthenticatedUserInput, NewUserSession, UserAuthRepository,
    },
};
use cyder_domain::{
    cost::accounting::AccountingMode,
    credit::{AccountCurrency, ManagerAmountMicros},
    enums::{ActualResponseMode, RequestRecordStatus, ResponseVisibility, UpstreamOutcome},
    request_evidence::{
        TransformPhase, TransformReasonCode, TransformSemanticUnit, v22::TerminalStageV22, v23::*,
    },
};
use diesel::{
    Connection, RunQueryDsl, SqliteConnection,
    sql_types::{Binary, Integer, Text},
};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{fs, num::NonZeroU64, os::unix::fs::PermissionsExt, path::PathBuf};

const PASSWORD: &str = "Synthetic phase3 browser password 123";
fn verifier() -> String {
    Argon2::new(
        Algorithm::Argon2id,
        Version::V0x13,
        Params::new(65_536, 3, 4, Some(32)).unwrap(),
    )
    .hash_password(
        PASSWORD.as_bytes(),
        &SaltString::encode_b64(b"phase3-read-salt").unwrap(),
    )
    .unwrap()
    .to_string()
}
fn supplement() -> TransformEventV23 {
    TransformEventV23 {
        phase: TransformPhase::RequestEncode,
        semantic_object: TransformSemanticUnit::RequestEnvelope,
        action: TransformEventActionV23::Supplement,
        reason_code: TransformReasonCode::SyntheticAnthropicMaxTokens,
        impact: TransformEventImpactV23::Equivalent,
        occurrence_count: NonZeroU64::new(3).unwrap(),
        parameters: TransformSafeParametersV23 {
            default_max_tokens: Some(1024),
            ..Default::default()
        },
    }
}

#[tokio::test]
#[ignore = "explicit guarded disposable phase3 production-browser source"]
async fn write_phase3_browser_source() {
    let output = PathBuf::from(std::env::var("CYDER_PHASE2_BROWSER_SOURCE_PATH").unwrap());
    assert!(output.is_absolute() && output.starts_with(std::env::temp_dir()) && !output.exists());
    assert!(output.ancestors().any(|p| {
        p.file_name()
            .is_some_and(|n| n.to_string_lossy().starts_with("cyder-pre1-joint-console-"))
    }));
    assert_ne!(
        std::env::var("CYDER_PHASE2_BROWSER_CUTOVER").as_deref(),
        Ok("1")
    );
    let jwt_root = std::env::var("CYDER_PHASE2_BROWSER_JWT_ROOT").unwrap();
    assert!(jwt_root.len() >= 32);
    let now = chrono::Utc::now().timestamp_millis();
    let db = source29::empty_sqlite("phase3-browser-source29.sqlite").await;
    fixture::seed(&db, AccountingMode::CostOnly, true).await;

    // Persist genuine V22 through its frozen writer, then cross the real30 boundary.
    let original = phase2_terminal::input(9001, AccountingMode::CostOnly, None);
    let mut graph = original.terminal().input().clone();
    graph.artifacts.clear();
    graph.data.detail_json.downstream_http_status = Some(200);
    let historical_id = graph.record.request_id.as_str().to_owned();
    let original = old::TerminalRequestInputV22::new(
        cyder_domain::request_evidence::v22::TerminalRecordV22::try_new(graph).unwrap(),
        original.usage().clone(),
        original.pricing().cloned().map(Box::new),
        None,
        None,
    );
    old::TerminalStoreV22::persist(&db, original).await.unwrap();
    phase3_preparation::migrate_sqlite(
        &mut SqliteConnection::establish(db.database_url()).unwrap(),
        now,
        phase3_preparation::FailurePoint::None,
    )
    .unwrap();
    let mut samples = vec![
        json!({"name":"history22","request_id":historical_id,"request":"UNKNOWN","response":"UNKNOWN","format":22}),
    ];
    use TransformStatusV23 as S;
    for (index, (name, request, response, copies)) in [
        ("lossy_not_executed", S::Lossy, S::NotExecuted, 3),
        ("passthrough", S::Passthrough, S::Passthrough, 1),
        ("empty", S::Converted, S::Converted, 1),
        ("partial", S::Lossy, S::Converted, 1),
        ("missing", S::Converted, S::Lossy, 1),
        ("rejected", S::Rejected, S::NotExecuted, 1),
        ("many", S::Lossy, S::Converted, 1),
    ]
    .into_iter()
    .enumerate()
    {
        for copy in 0..copies {
            let record = 9100 + index as i64 * 10 + copy;
            let input = fixture::input(record, AccountingMode::CostOnly, None);
            let mut graph = input.terminal().input().clone();
            graph.artifacts.clear();
            graph.data.detail_json.downstream_http_status = Some(200);
            graph.record.request_source = if name == "partial" {
                RequestSourceV23::AdminDiagnostic
            } else {
                RequestSourceV23::Standard
            };
            graph.data.request_transform_status = request;
            graph.data.response_transform_status = response;
            let mut diagnostic = DiagnosticV23::default();
            if name == "partial" {
                diagnostic.request.events.push(supplement());
                diagnostic.request.unavailable_reason =
                    Some(DiagnosticUnavailableReasonV23::CollectionFailed);
            }
            if name == "many" {
                diagnostic.request.events.push(supplement());
                for n in 1..=130 {
                    diagnostic.request.events.push(TransformEventV23 {
                        phase: TransformPhase::RequestEncode,
                        semantic_object: TransformSemanticUnit::Text,
                        action: TransformEventActionV23::Drop,
                        reason_code: TransformReasonCode::UnsupportedContent,
                        impact: TransformEventImpactV23::SemanticLoss,
                        occurrence_count: NonZeroU64::new(1).unwrap(),
                        parameters: TransformSafeParametersV23 {
                            input_count: Some(n),
                            ..Default::default()
                        },
                    });
                }
            }
            graph.data.diagnostic_json = (name != "missing").then_some(diagnostic);
            if matches!(name, "lossy_not_executed" | "rejected") {
                graph.record.status = RequestRecordStatus::Error;
                graph.record.actual_response_mode = ActualResponseMode::NotFormed;
                graph.record.visibility = ResponseVisibility::NotVisible;
                graph.record.upstream_http_status = None;
                graph.record.upstream_outcome = if name == "rejected" {
                    UpstreamOutcome::NotDispatched
                } else {
                    UpstreamOutcome::Failed
                };
                if name == "rejected" {
                    graph.record.upstream_request_sent_after_ms = None;
                }
                graph.data.first_response_body_after_ms = None;
                graph.data.first_token_after_ms = None;
                if name == "rejected" {
                    graph.data.detail_json =
                        serde_json::from_value(json!({"terminal_stage":"PRE_DISPATCH"})).unwrap();
                } else {
                    graph.data.detail_json.terminal_stage = TerminalStageV22::Upstream;
                    graph.data.detail_json.downstream_http_status = None;
                    graph.data.detail_json.upstream_response_headers_after_ms = None;
                    graph.data.detail_json.upstream_first_body_chunk_after_ms = None;
                    graph.data.detail_json.max_upstream_response_idle_ms = None;
                }
            }
            let request_id = graph.record.request_id.as_str().to_owned();
            let value = if matches!(name, "lossy_not_executed" | "rejected") {
                fixture::rated_input(
                    graph,
                    if name == "rejected" {
                        Default::default()
                    } else {
                        input.usage().clone()
                    },
                    if name == "rejected" {
                        None
                    } else {
                        input.pricing().cloned()
                    },
                )
            } else {
                graph.data.detail_json.terminal_stage = TerminalStageV22::DownstreamDelivery;
                TerminalRequestInputV23::new(
                    TerminalRecordV23::try_new(graph).unwrap(),
                    input.usage().clone(),
                    input.pricing().cloned().map(Box::new),
                    None,
                )
            };
            TerminalStoreV23::persist(&db, value).await.unwrap();
            samples.push(json!({"name":name,"request_id":request_id,"request":request,"response":response,"format":23}));
        }
    }

    let hash = verifier();
    let mut accounts =
        vec![json!({"username":"native-terminal","role":"user","user_id":7,"password":PASSWORD})];
    for (username, role) in [("admin", "admin"), ("phase3_manager", "manager")] {
        let user_id = if role == "admin" {
            UserAuthRepository::bootstrap_admin(
                &db.runtime(),
                BootstrapAdminInput {
                    nickname: username.into(),
                    currency: AccountCurrency::Usd,
                    password_verifier: hash.clone(),
                    credential_epoch: uuid::Uuid::new_v4().to_string(),
                    now_ms: now,
                    session: NewUserSession {
                        refresh_jti: uuid::Uuid::new_v4().to_string(),
                        signing_key_id: "browser-fixture".into(),
                        idle_expires_at: now + 86400000,
                        absolute_expires_at: now + 172800000,
                    },
                },
            )
            .await
            .unwrap()
            .user_id
        } else {
            let user = UserAuthRepository::create_user(
                &db.runtime(),
                CreateAuthenticatedUserInput {
                    username: username.into(),
                    nickname: username.into(),
                    currency: AccountCurrency::Usd,
                    opening_balance: ManagerAmountMicros::try_new(0).unwrap(),
                    password_verifier: hash.clone(),
                    credential_epoch: uuid::Uuid::new_v4().to_string(),
                    now_ms: now,
                },
            )
            .await
            .unwrap();
            db.execute_batch(format!(
                "UPDATE users SET role='{role}',revision=revision+1,credential_revision=credential_revision+1,credential_epoch='{}' WHERE id={}",
                uuid::Uuid::new_v4(),
                user.user_id
            ))
            .await
            .unwrap();
            user.user_id
        };
        accounts
            .push(json!({"username":username,"role":role,"user_id":user_id,"password":PASSWORD}));
    }
    let mut connection = SqliteConnection::establish(db.database_url()).unwrap();
    diesel::sql_query("UPDATE users SET nickname='Record owner',password_verifier=$1,credential_revision=1,credential_epoch=$2,revision=revision+1 WHERE id=7").bind::<Text,_>(&hash).bind::<Text,_>(uuid::Uuid::new_v4().to_string()).execute(&mut connection).unwrap();
    db.execute_batch(format!("INSERT INTO user_admission_policy(user_id,revision,created_at,updated_at) VALUES(7,0,{now},{now});
        INSERT INTO provider_version(id,provider_id,is_enabled,credential_selection_mode,created_at,channel_type,config_structure_version,config_json) VALUES(4,1,FALSE,'QUEUE',{now},'OPENAI',2,'{{\"base_url_override\":\"http://127.0.0.1:9/v1\",\"use_proxy\":false,\"generation_api_policy\":{{\"default_api\":\"chat_completions\",\"disabled_apis\":[]}}}}');
        UPDATE provider SET current_version_id=4,revision=1,updated_at={now} WHERE id=1;")).await.unwrap();

    // The helper derives the same disposable key; no Secret field override is added.
    let key = format!("{:x}", Sha256::digest(jwt_root.as_bytes()));
    let config: SecretEncryptionConfig =
        serde_json::from_value(json!({"encryption_key":key})).unwrap();
    let secrets = SecretEncryptionService::from_config(&config);
    let plain = SensitiveSecret::new("synthetic-browser-upstream-never-dispatched".into());
    let encrypted = secrets
        .encrypt_current(SecretDomain::ProviderApiKey(3), &plain)
        .unwrap();
    let hmac = secrets.provider_secret_fingerprint(1, &plain).unwrap();
    diesel::sql_query("UPDATE provider_credential SET secret_ciphertext=$1,secret_nonce=$2,secret_format_version=$3,secret_key_fingerprint=$4,secret_hmac=$5 WHERE id=3")
        .bind::<Binary,_>(encrypted.ciphertext()).bind::<Binary,_>(encrypted.nonce().as_slice()).bind::<Integer,_>(encrypted.format_version()).bind::<Text,_>(encrypted.key_fingerprint().as_str()).bind::<Text,_>(hmac.as_str()).execute(&mut connection).unwrap();
    drop(connection);
    let fx = cyder_database::fx_rate::v2::FxRateRepositoryV2::control(&db)
        .await
        .unwrap();
    cyder_database::fx_rate::v2::FxRateRepositoryV2::toggle(
        &db,
        fx.pair(),
        false,
        now.max(fx.setting().updated_at()),
    )
    .await
    .unwrap();
    assert!(db.runtime().close_and_drain().await.completed);
    let mut connection = SqliteConnection::establish(db.database_url()).unwrap();
    diesel::sql_query("VACUUM INTO $1")
        .bind::<Text, _>(output.to_str().unwrap())
        .execute(&mut connection)
        .unwrap();
    fs::set_permissions(&output, fs::Permissions::from_mode(0o600)).unwrap();
    let metadata = output.with_extension("records.json");
    fs::write(
        &metadata,
        serde_json::to_vec(&json!({"accounts":accounts,"samples":samples})).unwrap(),
    )
    .unwrap();
    fs::set_permissions(metadata, fs::Permissions::from_mode(0o600)).unwrap();
}
