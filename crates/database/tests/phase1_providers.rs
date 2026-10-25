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
async fn provider_log_failure_and_config_transaction_are_independent(db: TestDatabase) {
    let runtime = db.runtime();
    let id = runtime.id_generator().generate_id();
    Providers::create(&runtime, &input(id, "logging-independent", "Original"))
        .await
        .unwrap();
    let pg = db.database_url().starts_with("postgres");
    db.execute_batch(if pg {
        "CREATE FUNCTION phase3_provider_log_fault() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN RAISE EXCEPTION 'synthetic log failure'; END $$; CREATE TRIGGER phase3_provider_log_fault BEFORE INSERT ON operation_audit FOR EACH ROW EXECUTE FUNCTION phase3_provider_log_fault();"
    } else {"CREATE TRIGGER phase3_provider_log_fault BEFORE INSERT ON operation_audit BEGIN SELECT RAISE(ABORT,'synthetic log failure'); END;"}).await.unwrap();
    let before = Versions::get(&runtime, id).await.unwrap();
    assert_eq!(
        Versions::update_provider(
            &runtime,
            id,
            0,
            0,
            NOW + 1,
            draft("Original", ProviderApiKeyMode::Queue)
        )
        .await
        .unwrap(),
        VersionedWriteOutcome::Noop
    );
    assert_eq!(Versions::get(&runtime, id).await.unwrap(), before);
    db.execute_batch(if pg {
        "CREATE FUNCTION phase3_provider_version_fault() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN RAISE EXCEPTION 'synthetic version failure'; END $$; CREATE TRIGGER phase3_provider_version_fault BEFORE INSERT ON provider_version FOR EACH ROW EXECUTE FUNCTION phase3_provider_version_fault();"
    } else {"CREATE TRIGGER phase3_provider_version_fault BEFORE INSERT ON provider_version BEGIN SELECT RAISE(ABORT,'synthetic version failure'); END;"}).await.unwrap();
    let version_id = runtime.id_generator().generate_id();
    assert!(
        Versions::update_provider(
            &runtime,
            id,
            0,
            version_id,
            NOW + 1,
            draft("Changed", ProviderApiKeyMode::Random)
        )
        .await
        .is_err()
    );
    assert_eq!(Versions::get(&runtime, id).await.unwrap(), before);
    assert_eq!(
        Versions::list_versions(&runtime, id).await.unwrap().len(),
        1
    );
    db.execute_batch(if pg {"DROP TRIGGER phase3_provider_version_fault ON provider_version; DROP FUNCTION phase3_provider_version_fault();"} else {"DROP TRIGGER phase3_provider_version_fault;"}).await.unwrap();
    Versions::update_provider(
        &runtime,
        id,
        0,
        version_id,
        NOW + 1,
        draft("Changed", ProviderApiKeyMode::Random),
    )
    .await
    .unwrap();
    let saved = Versions::get(&runtime, id).await.unwrap();
    assert_eq!(saved.root.name, "Changed");
    assert_eq!(saved.root.revision, 1);
    assert_eq!(
        saved.current.credential_selection_mode,
        ProviderApiKeyMode::Random
    );
    assert_eq!(
        Versions::list_versions(&runtime, id).await.unwrap().len(),
        2
    );
    assert!(fixture::rows(&db, "SELECT CAST(id AS TEXT) AS value FROM operation_audit").is_empty());
    assert!(
        Versions::update_provider(
            &runtime,
            id,
            0,
            runtime.id_generator().generate_id(),
            NOW + 2,
            draft("Stale", ProviderApiKeyMode::Queue)
        )
        .await
        .is_err()
    );
    assert_eq!(Versions::get(&runtime, id).await.unwrap(), saved);
    runtime.close_and_drain().await;
}
macro_rules! paired {
    ($sqlite:ident,$postgres:ident,$case:ident) => {
        #[tokio::test]
        async fn $sqlite() {
            $case(TestDatabase::new_sqlite_default(concat!(stringify!($sqlite), ".sqlite")).await)
                .await;
        }
        #[tokio::test]
        #[ignore = "requires dedicated loopback PostgreSQL17 cyder_database_refactor_phase1_test"]
        async fn $postgres() {
            let url = std::env::var("CYDER_TEST_POSTGRES_URL").unwrap();
            TestDatabase::reset_dedicated_postgres17_schema(
                &url,
                "cyder_database_refactor_phase1_test",
                "postgres",
            );
            $case(TestDatabase::new_postgres(&url).await).await;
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
    sqlite_provider_log_failure_preserves_config_transaction,
    postgres17_provider_log_failure_preserves_config_transaction,
    provider_log_failure_and_config_transaction_are_independent
);
