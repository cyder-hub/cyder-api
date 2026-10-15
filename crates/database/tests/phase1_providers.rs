#[path = "fixtures/database_refactor_phase1/mod.rs"]
mod fixture;
use cyder_database::{
    TestDatabase,
    provider::{
        NewProvider, ProviderRepository as Providers, ProviderVersionedRepository as Versions,
        ProviderVersionedRepositoryError, VersionedWriteOutcome,
    },
};
use cyder_domain::{
    channel::{CHANNEL_CONFIG_STRUCTURE_VERSION, ChannelConfig, ChannelType, KnownApiRootConfig},
    enums::ProviderApiKeyMode,
    provider::ProviderVersionDraft,
};
const NOW: i64 = 1_700_000_000_000;
fn input(id: i64, key: &str, name: &str) -> NewProvider {
    NewProvider {
        id,
        provider_key: key.into(),
        name: name.into(),
        is_enabled: true,
        created_at: NOW,
        updated_at: NOW,
        credential_selection_mode: ProviderApiKeyMode::Queue,
        channel_type: ChannelType::Openai,
        config_structure_version: CHANNEL_CONFIG_STRUCTURE_VERSION,
        channel_config: ChannelConfig::Openai(KnownApiRootConfig::default()),
    }
}
fn draft(name: &str, mode: ProviderApiKeyMode) -> ProviderVersionDraft {
    ProviderVersionDraft {
        name: name.into(),
        is_enabled: true,
        credential_selection_mode: mode,
        channel_type: ChannelType::Openai,
        config_structure_version: CHANNEL_CONFIG_STRUCTURE_VERSION,
        channel_config: ChannelConfig::Openai(KnownApiRootConfig::default()),
    }
}
async fn rename_configuration_and_history(db: TestDatabase) {
    let runtime = db.runtime();
    let id = runtime.id_generator().generate_id();
    Providers::create(&runtime, &input(id, "stable-key", "Original"))
        .await
        .unwrap();
    let original = Versions::get_version(&runtime, id, id).await.unwrap();
    let original_json = fixture::rows(
        &db,
        &format!("SELECT config_json AS value FROM provider_version WHERE id={id}"),
    );
    assert_eq!(
        Versions::update_provider(
            &runtime,
            id,
            0,
            0,
            NOW + 1,
            draft("Renamed", ProviderApiKeyMode::Queue)
        )
        .await
        .unwrap(),
        VersionedWriteOutcome::Updated {
            root_id: id,
            revision: 1
        }
    );
    let renamed = Versions::get(&runtime, id).await.unwrap();
    assert_eq!(renamed.root.name, "Renamed");
    assert_eq!(renamed.root.provider_key, "stable-key");
    assert_eq!(renamed.current, original);
    assert_eq!(
        Versions::list_versions(&runtime, id).await.unwrap().len(),
        1
    );
    assert_eq!(
        Providers::get_by_key(&runtime, "stable-key")
            .await
            .unwrap()
            .unwrap()
            .name,
        "Renamed"
    );
    let new_id = runtime.id_generator().generate_id();
    assert!(
        matches!(Versions::update_provider(&runtime,id,1,new_id,NOW+2,draft("Renamed again",ProviderApiKeyMode::Random)).await.unwrap(),
        VersionedWriteOutcome::Appended { version_id, revision: 2, .. } if version_id==new_id)
    );
    assert_eq!(
        Versions::get_version(&runtime, id, id).await.unwrap(),
        original
    );
    assert_eq!(
        fixture::rows(
            &db,
            &format!("SELECT config_json AS value FROM provider_version WHERE id={id}")
        ),
        original_json
    );
    assert_eq!(
        Versions::list_versions(&runtime, id)
            .await
            .unwrap()
            .iter()
            .map(|v| v.id)
            .collect::<Vec<_>>(),
        [new_id, id]
    );
    let before = Versions::get(&runtime, id).await.unwrap();
    assert_eq!(
        Versions::update_provider(
            &runtime,
            id,
            2,
            0,
            NOW + 3,
            draft("Renamed again", ProviderApiKeyMode::Random)
        )
        .await
        .unwrap(),
        VersionedWriteOutcome::Noop
    );
    assert_eq!(Versions::get(&runtime, id).await.unwrap(), before);
    let dto = serde_json::to_value(Providers::get_by_id(&runtime, id).await.unwrap()).unwrap();
    assert_eq!(dto["name"], "Renamed again");
    assert!(dto.get("balance_query_config").is_none());
    runtime.close_and_drain().await;
}
async fn concurrent_cas_uniqueness_and_deletion(db: TestDatabase) {
    let runtime = db.runtime();
    let a = runtime.id_generator().generate_id();
    let b = runtime.id_generator().generate_id();
    Providers::create(&runtime, &input(a, "key-a", "A"))
        .await
        .unwrap();
    Providers::create(&runtime, &input(b, "key-b", "B"))
        .await
        .unwrap();
    let duplicate_name = Versions::update_provider(
        &runtime,
        b,
        0,
        0,
        NOW + 1,
        draft("A", ProviderApiKeyMode::Queue),
    )
    .await
    .unwrap_err();
    assert!(
        matches!(duplicate_name,
            ProviderVersionedRepositoryError::Persistence(cyder_database::error::PersistenceError::DatabaseDup(Some(ref message)))
            if message == "Provider name already exists"
        ),
        "duplicate names are a bounded operator conflict, not a fatal database failure"
    );
    assert_eq!(Versions::get(&runtime, b).await.unwrap().root.revision, 0);
    assert!(
        Providers::create(
            &runtime,
            &input(runtime.id_generator().generate_id(), "key-a", "C")
        )
        .await
        .is_err()
    );
    assert!(
        db.execute_batch(format!(
            "UPDATE provider SET current_version_id={b} WHERE id={a}"
        ))
        .await
        .is_err(),
        "owned current pointer has a composite FK"
    );
    let first = runtime.id_generator().generate_id();
    let second = runtime.id_generator().generate_id();
    let (left, right) = tokio::join!(
        Versions::update_provider(
            &runtime,
            a,
            0,
            first,
            NOW + 1,
            draft("Left", ProviderApiKeyMode::Random)
        ),
        Versions::update_provider(
            &runtime,
            a,
            0,
            second,
            NOW + 1,
            draft("Right", ProviderApiKeyMode::Random)
        )
    );
    assert_eq!(usize::from(left.is_ok()) + usize::from(right.is_ok()), 1);
    assert!(
        matches!(
            left,
            Err(ProviderVersionedRepositoryError::RevisionConflict)
        ) || matches!(
            right,
            Err(ProviderVersionedRepositoryError::RevisionConflict)
        )
    );
    assert_eq!(Versions::list_versions(&runtime, a).await.unwrap().len(), 2);
    assert!(Versions::get_version(&runtime, a, b).await.is_err());
    assert_eq!(Providers::delete(&runtime, b).await.unwrap(), 1);
    assert!(Versions::get(&runtime, b).await.is_err());
    assert_eq!(
        Versions::get_version(&runtime, b, b).await.unwrap().id,
        b,
        "logical deletion retains real historical configurations"
    );
    Providers::create(
        &runtime,
        &input(runtime.id_generator().generate_id(), "key-c", "B"),
    )
    .await
    .unwrap();
    assert!(
        Providers::create(
            &runtime,
            &input(runtime.id_generator().generate_id(), "key-c", "D")
        )
        .await
        .is_err(),
        "active routing key remains independently unique"
    );
    let replacement = runtime.id_generator().generate_id();
    Providers::create(&runtime, &input(replacement, "key-b", "D"))
        .await
        .unwrap();
    assert_eq!(
        Providers::get_by_key(&runtime, "key-b")
            .await
            .unwrap()
            .unwrap()
            .id,
        replacement
    );
    assert_eq!(
        Versions::get_version(&runtime, b, b)
            .await
            .unwrap()
            .provider_id,
        b,
        "reusing a deleted routing key does not rewrite historical ownership"
    );
    runtime.close_and_drain().await;
}
async fn noop_overflow_and_invalid_config(db: TestDatabase) {
    let runtime = db.runtime();
    let id = runtime.id_generator().generate_id();
    Providers::create(&runtime, &input(id, "maximum", "Maximum"))
        .await
        .unwrap();
    db.execute_batch(format!(
        "UPDATE provider SET revision={} WHERE id={id}",
        i64::MAX
    ))
    .await
    .unwrap();
    let before = Versions::get(&runtime, id).await.unwrap();
    assert_eq!(
        Versions::update_provider(
            &runtime,
            id,
            i64::MAX,
            0,
            NOW + 1,
            draft("Maximum", ProviderApiKeyMode::Queue)
        )
        .await
        .unwrap(),
        VersionedWriteOutcome::Noop
    );
    assert!(
        Versions::update_provider(
            &runtime,
            id,
            i64::MAX,
            0,
            NOW + 1,
            draft("Change", ProviderApiKeyMode::Queue)
        )
        .await
        .is_err()
    );
    assert_eq!(Versions::get(&runtime, id).await.unwrap(), before);
    let mut invalid = draft("Maximum", ProviderApiKeyMode::Queue);
    invalid.config_structure_version = 99;
    assert!(
        Versions::update_provider(&runtime, id, i64::MAX, 0, NOW + 1, invalid)
            .await
            .is_err()
    );
    assert_eq!(
        Versions::list_versions(&runtime, id).await.unwrap().len(),
        1
    );
    assert!(Providers::list_summary(&runtime).await.unwrap()[0].balance_query_available == false);
    runtime.close_and_drain().await;
}
async fn provider_audit_and_config_commit_atomically(db: TestDatabase) {
    use cyder_database::operation_audit::DatabaseMutationAudit;
    use cyder_domain::operation_audit::*;
    let runtime = db.runtime();
    let id = runtime.id_generator().generate_id();
    Providers::create(&runtime, &input(id, "audited", "Original"))
        .await
        .unwrap();
    let audit = |operation_id: i64, revision: i64, name_changed: bool, config_changed: bool| {
        DatabaseMutationAudit::new(
            AuditedOperation::new(
                OperationId::new(operation_id).unwrap(),
                OperationActor::from_verified_identity(
                    cyder_domain::user::UserIdentity::try_new(91, "synthetic_manager").unwrap(),
                    cyder_domain::user::UserRole::Manager,
                )
                .unwrap(),
                OperationKind::ProviderUpdate,
                OperationTarget::Provider { id },
                AuditSummary::ProviderConfig {
                    is_enabled: Some(true),
                    channel: Some(ChannelType::Openai),
                    credential_changed: false,
                    name_changed,
                    config_changed,
                },
                NOW + 1,
                Some(revision),
                OperationLinks::default(),
            )
            .unwrap(),
        )
        .unwrap()
    };
    let before = Versions::get(&runtime, id).await.unwrap();
    let fault = match db.backend() {
        cyder_database::runtime::DatabaseBackendKind::Sqlite => {
            "CREATE TRIGGER phase1_provider_audit_fault BEFORE INSERT ON operation_audit_stage BEGIN SELECT RAISE(ABORT,'synthetic audit failure'); END;"
        }
        cyder_database::runtime::DatabaseBackendKind::Postgres => {
            "CREATE FUNCTION phase1_provider_audit_fault_fn() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN RAISE EXCEPTION 'synthetic audit failure'; END $$; CREATE TRIGGER phase1_provider_audit_fault BEFORE INSERT ON operation_audit_stage FOR EACH ROW EXECUTE FUNCTION phase1_provider_audit_fault_fn();"
        }
    };
    db.execute_batch(fault).await.unwrap();
    let version_id = runtime.id_generator().generate_id();
    assert!(
        Versions::update_provider_audited(
            &runtime,
            id,
            0,
            version_id,
            NOW + 1,
            draft("Changed", ProviderApiKeyMode::Random),
            audit(901, 1, true, true)
        )
        .await
        .is_err()
    );
    assert_eq!(Versions::get(&runtime, id).await.unwrap(), before);
    assert_eq!(
        Versions::list_versions(&runtime, id).await.unwrap().len(),
        1
    );
    assert!(fixture::rows(&db, "SELECT CAST(id AS TEXT) AS value FROM operation_audit").is_empty());
    let drop = match db.backend() {
        cyder_database::runtime::DatabaseBackendKind::Sqlite => {
            "DROP TRIGGER phase1_provider_audit_fault;"
        }
        cyder_database::runtime::DatabaseBackendKind::Postgres => {
            "DROP TRIGGER phase1_provider_audit_fault ON operation_audit_stage; DROP FUNCTION phase1_provider_audit_fault_fn();"
        }
    };
    db.execute_batch(drop).await.unwrap();
    assert!(
        Versions::update_provider_audited(
            &runtime,
            id,
            0,
            version_id,
            NOW + 1,
            draft("Changed", ProviderApiKeyMode::Random),
            audit(902, 1, false, true)
        )
        .await
        .is_err(),
        "summary must describe the actual name change"
    );
    assert_eq!(Versions::get(&runtime, id).await.unwrap(), before);
    assert_eq!(
        Versions::update_provider_audited(
            &runtime,
            id,
            0,
            0,
            NOW + 1,
            draft("Original", ProviderApiKeyMode::Queue),
            audit(903, 0, false, false)
        )
        .await
        .unwrap(),
        VersionedWriteOutcome::Noop
    );
    assert!(fixture::rows(&db, "SELECT CAST(id AS TEXT) AS value FROM operation_audit").is_empty());
    Versions::update_provider_audited(
        &runtime,
        id,
        0,
        version_id,
        NOW + 1,
        draft("Changed", ProviderApiKeyMode::Random),
        audit(904, 1, true, true),
    )
    .await
    .unwrap();
    let json = fixture::rows(
        &db,
        "SELECT root_payload AS value FROM operation_audit WHERE id=904",
    );
    let payload: serde_json::Value = serde_json::from_str(&json[0]).unwrap();
    let summary: AuditSummary = serde_json::from_value(payload["summary"].clone()).unwrap();
    assert!(matches!(
        summary,
        AuditSummary::ProviderConfig {
            name_changed: true,
            config_changed: true,
            ..
        }
    ));
    assert!(!json[0].contains("balance_config_changed"));
    runtime.close_and_drain().await;
}
macro_rules! paired {
    ($sqlite:ident,$postgres:ident,$case:ident) => {
        #[tokio::test]
        async fn $sqlite() {
            $case(
                TestDatabase::new_sqlite_phase1_for_test(
                    concat!(stringify!($sqlite), ".sqlite"),
                    NOW,
                )
                .await,
            )
            .await;
        }
        #[tokio::test]
        #[ignore = "requires dedicated loopback PostgreSQL17 cyder_database_refactor_phase1_test"]
        async fn $postgres() {
            let url = std::env::var("CYDER_TEST_POSTGRES_URL").unwrap();
            $case(TestDatabase::new_postgres_phase1_for_test(&url, NOW).await).await;
        }
    };
}
paired!(
    sqlite_provider_root_history,
    postgres17_provider_root_history,
    rename_configuration_and_history
);
paired!(
    sqlite_provider_cas_unique_delete,
    postgres17_provider_cas_unique_delete,
    concurrent_cas_uniqueness_and_deletion
);
paired!(
    sqlite_provider_noop_overflow,
    postgres17_provider_noop_overflow,
    noop_overflow_and_invalid_config
);

paired!(
    sqlite_provider_audit_atomic,
    postgres17_provider_audit_atomic,
    provider_audit_and_config_commit_atomically
);
