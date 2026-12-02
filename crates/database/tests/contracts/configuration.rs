use super::{bootstrap::Fixture, identity::user};
use cyder_database::{
    StoredProviderSecretEnvelope, StoredSecretEnvelope,
    api_key::ApiKeyIssuance,
    catalog::CatalogRepository,
    provider::{
        BootstrapProviderInput, NewProviderCredential, ProviderApiKeyRepository,
        ProviderCredentialRepository, ProviderRepository, ProviderVersionedRepository,
        UpdateProviderCredentialMetadata,
    },
    startup::{
        DownstreamSecretRotation, ProviderSecretRotation, StartupSecretTransactionError,
        UserTotpSecretRotation, with_startup_secret_transaction,
    },
    user::{CreateUserKeyInput, UserKeyRepository},
    user_group::{GroupDraft, UserGroupRepository},
};
use cyder_domain::{
    channel::{ChannelConfig, ChannelCredentialForm, ChannelType, KnownApiRootConfig},
    enums::ProviderApiKeyMode,
    logical_model::capability::{
        CapabilityLogicalModelRoot, CapabilityLogicalModelVersion, VersionedCapabilityLogicalModel,
    },
    model::{
        CapabilityModelDraft, CapabilityModelRoot, CapabilityModelVersion, LogicalCapabilityPolicy,
        ModelCapability, ModelCapabilitySet, VersionedCapabilityModel,
    },
    provider::ProviderVersionDraft,
    user_group::{
        GroupAction, GroupModelRule, GroupRuleTarget, MembershipDelta, ModelAccessTarget,
        PhysicalModelIdentity, evaluate_user_model_access,
    },
};

fn secret(seed: u8) -> StoredSecretEnvelope {
    StoredSecretEnvelope::new(
        vec![seed; 32],
        vec![seed; 24],
        format!("{seed:02x}").repeat(32),
    )
}
fn provider(id: i64) -> BootstrapProviderInput {
    BootstrapProviderInput {
        provider_id: id,
        provider_key: format!("provider-{id}"),
        name: format!("Provider {id}"),
        channel_type: ChannelType::Openai,
        channel_config: ChannelConfig::Openai(KnownApiRootConfig::for_channel(ChannelType::Openai)),
        credential_form: ChannelCredentialForm::ApiKey,
        credential_selection_mode: ProviderApiKeyMode::Queue,
        credential_id: id + 1,
        credential_description: None,
        key_mask: "synthetic-mask".into(),
        encrypted_secret: secret(1),
        secret_hmac: "a".repeat(64),
    }
}
fn physical(
    provider_id: i64,
    id: i64,
    capabilities: Vec<ModelCapability>,
) -> VersionedCapabilityModel {
    VersionedCapabilityModel {
        root: CapabilityModelRoot {
            id,
            provider_id,
            current_version_id: id + 1,
            current_public_name: format!("model-{id}"),
            revision: 0,
            deleted_at: None,
            created_at: 1,
            updated_at: 1,
        },
        current: CapabilityModelVersion {
            id: id + 1,
            model_id: id,
            provider_id,
            public_name: format!("model-{id}"),
            upstream_model_name: "synthetic-upstream".into(),
            is_enabled: true,
            direct_access_enabled: false,
            capabilities: ModelCapabilitySet::try_from_vec(capabilities).unwrap(),
            default_image_tool_model_id: None,
            created_at: 1,
        },
    }
}
fn group(name: &str, action: GroupAction, rules: Vec<GroupModelRule>) -> GroupDraft {
    GroupDraft {
        name: name.into(),
        description: None,
        default_action: action,
        is_enabled: true,
        rules,
    }
}
macro_rules! both {
    ($sqlite:ident,$postgres:ident,$body:ident) => {
        #[tokio::test]
        async fn $sqlite() {
            $body(false).await;
        }
        #[tokio::test]
        #[ignore = "requires an owned loopback PostgreSQL test resource; run serially"]
        async fn $postgres() {
            $body(true).await;
        }
    };
}

both!(
    sqlite_provider_versions_keep_identity_and_root_only_renames,
    postgres_provider_versions_keep_identity_and_root_only_renames,
    provider_versions
);
async fn provider_versions(postgres: bool) {
    let mut fixture = Fixture::new(postgres);
    let db = fixture.runtime().await;
    ProviderRepository::bootstrap(&db, &provider(100))
        .await
        .unwrap();
    let prior = ProviderVersionedRepository::get(&db, 100).await.unwrap();
    let t = prior.root.updated_at + 1;
    let draft = ProviderVersionDraft {
        name: "Renamed".into(),
        is_enabled: true,
        credential_selection_mode: ProviderApiKeyMode::Queue,
        channel_type: ChannelType::Openai,
        channel_config: prior.current.channel_config.clone(),
    };
    ProviderVersionedRepository::update_provider(&db, 100, 0, 102, t, draft.clone())
        .await
        .unwrap();
    let renamed = ProviderVersionedRepository::get(&db, 100).await.unwrap();
    assert_eq!(renamed.root.provider_key, prior.root.provider_key);
    assert_eq!(renamed.current.id, prior.current.id);
    assert_eq!(
        ProviderVersionedRepository::list_versions(&db, 100)
            .await
            .unwrap()
            .len(),
        1
    );
    let mut changed = draft;
    changed.is_enabled = false;
    ProviderVersionedRepository::update_provider(&db, 100, 1, 103, t + 1, changed)
        .await
        .unwrap();
    let after = ProviderVersionedRepository::get(&db, 100).await.unwrap();
    assert_eq!(after.current.id, 103);
    assert_eq!(
        ProviderVersionedRepository::get_version(&db, 100, 100)
            .await
            .unwrap(),
        prior.current
    );
    assert_eq!(
        ProviderVersionedRepository::list_versions(&db, 100)
            .await
            .unwrap()
            .len(),
        2
    );
    let mut duplicate = provider(200);
    duplicate.name = "Renamed".into();
    assert!(
        ProviderRepository::bootstrap(&db, &duplicate)
            .await
            .is_err()
    );
    assert_eq!(
        fixture
            .db
            .text("SELECT CAST(count(*) AS TEXT) AS value FROM provider WHERE id=200"),
        "0"
    );
    assert_eq!(
        fixture.db.text(
            "SELECT CAST(count(*) AS TEXT) AS value FROM provider_credential WHERE provider_id=200"
        ),
        "0"
    );
}

both!(
    sqlite_provider_credentials_delete_secrets_but_keep_historical_identity,
    postgres_provider_credentials_delete_secrets_but_keep_historical_identity,
    provider_credentials
);
async fn provider_credentials(postgres: bool) {
    let mut fixture = Fixture::new(postgres);
    let db = fixture.runtime().await;
    let first = ProviderRepository::bootstrap(&db, &provider(100))
        .await
        .unwrap();
    let stored = ProviderApiKeyRepository::get_stored_by_id(&db, 100, 101)
        .await
        .unwrap();
    assert_eq!(stored.stored_secret().unwrap().secret(), &secret(1));
    let disabled = ProviderCredentialRepository::update(
        &db,
        100,
        101,
        &UpdateProviderCredentialMetadata {
            expected_revision: 1,
            description: Some("disabled".into()),
            is_enabled: false,
        },
    )
    .await
    .unwrap();
    assert_eq!(disabled.revision, 2);
    assert!(
        ProviderApiKeyRepository::list_selections_by_provider_id(&db, 100)
            .await
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        ProviderApiKeyRepository::get_stored_by_id(&db, 100, 101)
            .await
            .unwrap()
            .stored_secret()
            .unwrap()
            .secret(),
        &secret(1)
    );
    assert!(
        ProviderCredentialRepository::update(
            &db,
            100,
            101,
            &UpdateProviderCredentialMetadata {
                expected_revision: 1,
                description: None,
                is_enabled: true
            }
        )
        .await
        .is_err()
    );
    assert!(
        ProviderCredentialRepository::get(&db, 999, 101)
            .await
            .is_err()
    );
    ProviderCredentialRepository::delete(&db, 100, 101, 2)
        .await
        .unwrap();
    assert!(
        ProviderCredentialRepository::get(&db, 100, 101)
            .await
            .is_err()
    );
    let historical = ProviderCredentialRepository::get_historical(&db, 100, 101)
        .await
        .unwrap();
    assert_eq!(
        (historical.id, historical.provider_id, historical.key_mask),
        (
            first.created_credential.id,
            100,
            first.created_credential.key_mask
        )
    );
    assert_eq!(fixture.db.text("SELECT CAST(count(*) AS TEXT) AS value FROM provider_credential WHERE id=101 AND deleted_at IS NOT NULL AND NOT is_enabled AND secret_ciphertext IS NULL AND secret_nonce IS NULL AND secret_key_fingerprint IS NULL AND secret_hmac IS NULL"),"1");
    let mut duplicate = NewProviderCredential {
        id: 102,
        provider_id: 100,
        credential_form: ChannelCredentialForm::ApiKey,
        description: None,
        key_mask: "new credential".into(),
        encrypted_secret: secret(1),
        secret_hmac: "a".repeat(64),
        is_enabled: true,
        created_at: 1,
        updated_at: 1,
    };
    ProviderCredentialRepository::create(&db, &duplicate)
        .await
        .unwrap();
    duplicate.id = 103;
    ProviderCredentialRepository::create(&db, &duplicate)
        .await
        .unwrap();
    assert_eq!(
        ProviderCredentialRepository::list(&db, 100)
            .await
            .unwrap()
            .len(),
        2,
        "HMAC is not a unique credential identity"
    );
}

both!(
    sqlite_secret_rewrap_is_atomic_and_keeps_business_revisions,
    postgres_secret_rewrap_is_atomic_and_keeps_business_revisions,
    secret_rewrap
);
async fn secret_rewrap(postgres: bool) {
    let mut fixture = Fixture::new(postgres);
    let db = fixture.runtime().await;
    let id = user(&db, "rewrap").await;
    UserKeyRepository::issue(
        &db,
        CreateUserKeyInput {
            user_id: id,
            name: "Recoverable".into(),
            description: None,
            is_enabled: true,
            expires_at: None,
            created_at: 100,
        },
        &ApiKeyIssuance::new(1000, "synthetic-rewrap", Some(secret(1))),
    )
    .await
    .unwrap();
    ProviderRepository::bootstrap(&db, &provider(100))
        .await
        .unwrap();
    let ct = fixture.db.bytes(32);
    let nonce = fixture.db.bytes(24);
    fixture.db.execute(&format!("INSERT INTO user_totp VALUES({id},{ct},{nonce},'{}',10,100); UPDATE users SET is_enabled=FALSE,revision=1,credential_epoch='22222222-2222-4222-8222-222222222222' WHERE id={id}","01".repeat(32)));
    // The stored test bytes above are zero/0x61, so use the actual envelope as the CAS proof.
    let mut startup = fixture.startup();
    let totp = with_startup_secret_transaction::<_, ()>(&mut startup, |store| {
        let mut rows = store.load_user_totp_secrets_after(0, 64)?;
        assert_eq!(rows.len(), 1);
        let cyder_database::StoredSecretEnvelopeState::Complete(envelope) = rows.remove(0).secret
        else {
            panic!("complete TOTP")
        };
        Ok(envelope)
    })
    .unwrap();
    let fail = with_startup_secret_transaction::<(), ()>(&mut startup, |store| {
        assert_eq!(
            store.rotate_downstream_secret(DownstreamSecretRotation {
                id: 1000,
                expected: secret(1),
                replacement: secret(2)
            })?,
            1
        );
        assert_eq!(
            store.rotate_provider_secret(ProviderSecretRotation {
                id: 101,
                provider_id: 100,
                expected_revision: 1,
                expected: StoredProviderSecretEnvelope::new(secret(1), "a".repeat(64)),
                replacement: StoredProviderSecretEnvelope::new(secret(2), "b".repeat(64))
            })?,
            1
        );
        Err(StartupSecretTransactionError::Operation(()))
    });
    assert!(fail.is_err());
    assert_eq!(
        cyder_database::api_key::ApiKeyRepository::get_stored_secret(&db, 1000)
            .await
            .unwrap()
            .envelope,
        secret(1)
    );
    assert_eq!(
        ProviderApiKeyRepository::get_stored_by_id(&db, 100, 101)
            .await
            .unwrap()
            .secret_hmac,
        Some("a".repeat(64))
    );
    with_startup_secret_transaction::<_, ()>(&mut startup, |store| {
        assert_eq!(
            store.rotate_downstream_secret(DownstreamSecretRotation {
                id: 1000,
                expected: secret(1),
                replacement: secret(2)
            })?,
            1
        );
        assert_eq!(
            store.rotate_provider_secret(ProviderSecretRotation {
                id: 101,
                provider_id: 100,
                expected_revision: 1,
                expected: StoredProviderSecretEnvelope::new(secret(1), "a".repeat(64)),
                replacement: StoredProviderSecretEnvelope::new(secret(2), "b".repeat(64))
            })?,
            1
        );
        assert_eq!(
            store.rotate_user_totp_secret(UserTotpSecretRotation {
                user_id: id,
                expected: totp.clone(),
                expected_last_accepted_step: 10,
                expected_enabled_at: 100,
                replacement: secret(2)
            })?,
            1
        );
        assert_eq!(
            store.rotate_user_totp_secret(UserTotpSecretRotation {
                user_id: id,
                expected: totp.clone(),
                expected_last_accepted_step: 10,
                expected_enabled_at: 100,
                replacement: secret(3)
            })?,
            0
        );
        Ok(())
    })
    .unwrap();
    assert_eq!(
        UserKeyRepository::get_by_id(&db, 1000)
            .await
            .unwrap()
            .revision,
        0
    );
    let stored = ProviderApiKeyRepository::get_stored_by_id(&db, 100, 101)
        .await
        .unwrap();
    assert_eq!(stored.revision, 1);
    assert_eq!(stored.secret_hmac, Some("b".repeat(64)));
    assert_eq!(
        fixture.db.text(&format!(
            "SELECT CAST(last_accepted_step AS TEXT) AS value FROM user_totp WHERE user_id={id}"
        )),
        "10"
    );
    assert_eq!(
        fixture.db.text(&format!(
            "SELECT CAST(credential_revision AS TEXT) AS value FROM users WHERE id={id}"
        )),
        "1"
    );
}

both!(
    sqlite_models_seal_capabilities_and_retain_versions,
    postgres_models_seal_capabilities_and_retain_versions,
    model_versions
);
async fn model_versions(postgres: bool) {
    let mut fixture = Fixture::new(postgres);
    let db = fixture.runtime().await;
    ProviderRepository::bootstrap(&db, &provider(100))
        .await
        .unwrap();
    let model = physical(100, 200, vec![ModelCapability::Conversation]);
    CatalogRepository::insert_model(&db, model.clone())
        .await
        .unwrap();
    assert_eq!(CatalogRepository::get_model(&db, 200).await.unwrap(), model);
    let plan = model
        .plan_update(
            0,
            202,
            2,
            CapabilityModelDraft {
                public_name: "renamed".into(),
                upstream_model_name: "changed-upstream".into(),
                is_enabled: true,
                direct_access_enabled: false,
                capabilities: ModelCapabilitySet::try_from_vec(vec![]).unwrap(),
                default_image_tool_model_id: None,
            },
        )
        .unwrap();
    CatalogRepository::commit_model(&db, plan.clone(), 2)
        .await
        .unwrap();
    assert!(CatalogRepository::commit_model(&db, plan, 2).await.is_err());
    let versions = CatalogRepository::list_model_versions(&db, 200)
        .await
        .unwrap();
    assert_eq!(versions.len(), 2);
    assert_eq!(versions[0], model.current);
    assert!(versions[1].capabilities.is_empty());
    assert!(
        fixture
            .db
            .try_execute("INSERT INTO model_version_capability VALUES(202,'CONVERSATION')")
            .is_err(),
        "capabilities must precede the sealed version"
    );
    let target = CatalogRepository::get_model(&db, 200).await.unwrap();
    let logical = VersionedCapabilityLogicalModel {
        root: CapabilityLogicalModelRoot {
            id: 300,
            current_version_id: 301,
            current_public_name: "logical".into(),
            description: None,
            revision: 0,
            deleted_at: None,
            created_at: 2,
            updated_at: 2,
        },
        current: CapabilityLogicalModelVersion {
            id: 301,
            logical_model_id: 300,
            public_name: "logical".into(),
            target_model_id: 200,
            is_enabled: true,
            capability_policy: LogicalCapabilityPolicy::AllowOnly(
                ModelCapabilitySet::try_from_vec(vec![ModelCapability::ImageGeneration]).unwrap(),
            ),
            created_at: 2,
        },
    };
    CatalogRepository::insert_logical_model(&db, logical.clone(), &target)
        .await
        .unwrap();
    assert_eq!(
        CatalogRepository::get_logical_model(&db, 300)
            .await
            .unwrap(),
        logical
    );
    assert!(
        !CatalogRepository::delete_model(&db, 200, target.root.revision, 3)
            .await
            .is_ok()
    );
    assert!(
        ProviderRepository::delete_with_dependents(&db, 100)
            .await
            .is_err()
    );
}

both!(
    sqlite_groups_keep_deny_precedence_default_and_soft_deleted_memberships,
    postgres_groups_keep_deny_precedence_default_and_soft_deleted_memberships,
    groups
);
async fn groups(postgres: bool) {
    let mut fixture = Fixture::new(postgres);
    let db = fixture.runtime().await;
    let existing = user(&db, "existing").await;
    ProviderRepository::bootstrap(&db, &provider(100))
        .await
        .unwrap();
    CatalogRepository::insert_model(&db, physical(100, 200, vec![]))
        .await
        .unwrap();
    let now = chrono::Utc::now().timestamp_millis() + 100;
    let allow = UserGroupRepository::create(&db, group("Allow", GroupAction::Allow, vec![]), now)
        .await
        .unwrap();
    UserGroupRepository::set_default(&db, 0, Some(allow.state.id), now)
        .await
        .unwrap();
    assert!(
        UserGroupRepository::membership(&db, existing)
            .await
            .unwrap()
            .group_ids
            .is_empty()
    );
    let new = user(&db, "newmember").await;
    assert_eq!(
        UserGroupRepository::membership(&db, new)
            .await
            .unwrap()
            .group_ids,
        vec![allow.state.id]
    );
    let deny = UserGroupRepository::create(
        &db,
        group(
            "Explicit",
            GroupAction::Deny,
            vec![
                GroupModelRule {
                    effect: GroupAction::Allow,
                    target: GroupRuleTarget::Provider(100),
                },
                GroupModelRule {
                    effect: GroupAction::Allow,
                    target: GroupRuleTarget::Model(200),
                },
                GroupModelRule {
                    effect: GroupAction::Deny,
                    target: GroupRuleTarget::Model(200),
                },
            ],
        ),
        now + 1,
    )
    .await
    .unwrap();
    UserGroupRepository::patch_members(
        &db,
        new,
        MembershipDelta {
            add_group_ids: vec![deny.state.id, deny.state.id],
            remove_group_ids: vec![],
        },
        now + 2,
    )
    .await
    .unwrap();
    let options = UserGroupRepository::member_options(&db, 100, 0)
        .await
        .unwrap();
    assert_eq!(options.total, 2);
    let value = serde_json::to_value(&options.items[0]).unwrap();
    assert_eq!(
        value
            .as_object()
            .unwrap()
            .keys()
            .cloned()
            .collect::<std::collections::BTreeSet<_>>(),
        [
            "user_id",
            "username",
            "nickname",
            "is_enabled",
            "role",
            "group_ids"
        ]
        .map(String::from)
        .into_iter()
        .collect()
    );
    let snapshot = UserGroupRepository::load_snapshot(&db).await.unwrap();
    let access = evaluate_user_model_access(
        new,
        &snapshot.members,
        &snapshot.groups,
        ModelAccessTarget::Direct(PhysicalModelIdentity::try_new(100, 200).unwrap()),
    );
    assert!(!access.is_allowed());
    let mut disabled = group("Allow", GroupAction::Allow, vec![]);
    disabled.is_enabled = false;
    let commit = UserGroupRepository::update_committed(&db, allow.state.id, 0, disabled, now + 3)
        .await
        .unwrap();
    assert!(commit.default_cleared);
    UserGroupRepository::patch_members(
        &db,
        existing,
        MembershipDelta {
            add_group_ids: vec![allow.state.id],
            remove_group_ids: vec![],
        },
        now + 4,
    )
    .await
    .unwrap();
    UserGroupRepository::delete(&db, allow.state.id, 1, now + 5)
        .await
        .unwrap();
    assert_eq!(
        fixture.db.text(&format!(
            "SELECT CAST(count(*) AS TEXT) AS value FROM user_group_member WHERE group_id={}",
            allow.state.id
        )),
        "2"
    );
    UserGroupRepository::patch_members(
        &db,
        new,
        MembershipDelta {
            add_group_ids: vec![],
            remove_group_ids: vec![allow.state.id],
        },
        now + 6,
    )
    .await
    .unwrap();
    assert_eq!(
        UserGroupRepository::membership(&db, new)
            .await
            .unwrap()
            .group_ids,
        vec![deny.state.id]
    );
    let reused =
        UserGroupRepository::create(&db, group("Allow", GroupAction::Deny, vec![]), now + 7)
            .await
            .unwrap();
    assert_ne!(reused.state.id, allow.state.id);
    assert_eq!(fixture.db.text("SELECT value_json AS value FROM system_setting WHERE setting_key='user.default_group_id'"),"null");
}

#[path = "configuration/group_cases.rs"]
mod group_cases;

#[path = "configuration/provider_cases.rs"]
mod provider_cases;

#[path = "configuration/credential_cases.rs"]
mod credential_cases;

#[path = "configuration/model_cases.rs"]
mod model_cases;

#[path = "configuration/group_repository_cases.rs"]
mod group_repository_cases;

#[path = "configuration/model_management_cases.rs"]
mod model_management_cases;

#[path = "configuration/allowance_cases.rs"]
mod allowance_cases;
