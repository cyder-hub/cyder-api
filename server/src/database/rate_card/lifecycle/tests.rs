use super::*;
use crate::{
    database::{
        TestDatabase,
        rate_card::{CreateEmptyRateCardInput, RateCardRepository},
        runtime::{DatabaseWorkload, db_execute as async_db_execute},
    },
    domain::cost::rate_card::{
        CurrencyCode, PriceBandCandidate, PriceItemCandidate, TouWindowCandidate,
        validate_card_metadata,
    },
    schema::enum_def::ModelKind,
};
use chrono::Utc;

const POSTGRES_URL_ENV: &str = "CYDER_TEST_POSTGRES_URL";
const POSTGRES_DATABASE: &str = "cyder_r73_migration_test";
const POSTGRES_USER: &str = "postgres";

fn revision(value: i64) -> Revision {
    Revision::new(value).unwrap()
}

fn config(effective_from: Option<i64>, amount_picos: i64) -> RateCardConfigCandidate {
    RateCardConfigCandidate {
        effective_from,
        base: Some(PriceBandCandidate {
            min_total_input_tokens: 0,
            items: vec![PriceItemCandidate {
                meter: UsageMeter::TokenUncachedInput,
                amount_picos,
                pricing_quantity: 1_000,
                charge_trigger: None,
            }],
        }),
        tiers: vec![PriceBandCandidate {
            min_total_input_tokens: 10_000,
            items: vec![PriceItemCandidate {
                meter: UsageMeter::TokenUncachedInput,
                amount_picos: amount_picos / 2,
                pricing_quantity: 1_000,
                charge_trigger: None,
            }],
        }],
        tou_windows: vec![TouWindowCandidate {
            weekday: 1,
            start_minute: 60,
            end_minute: 120,
            multiplier_ppm: 2_000_000,
        }],
    }
}

fn empty_input(card_id: i64, draft_id: i64, name: &str) -> CreateEmptyRateCardInput {
    empty_input_for_kind(card_id, draft_id, name, ModelKind::Embedding)
}

fn empty_input_for_kind(
    card_id: i64,
    draft_id: i64,
    name: &str,
    model_kind: ModelKind,
) -> CreateEmptyRateCardInput {
    CreateEmptyRateCardInput {
        rate_card_id: card_id,
        draft_version_id: draft_id,
        metadata: validate_card_metadata(name, Some(format!("{name} description"))).unwrap(),
        model_kind,
        currency: CurrencyCode::parse("USD").unwrap(),
        created_at: 1,
    }
}

fn chat_config(effective_from: Option<i64>, amount_picos: i64) -> RateCardConfigCandidate {
    RateCardConfigCandidate {
        effective_from,
        base: Some(PriceBandCandidate {
            min_total_input_tokens: 0,
            items: vec![
                PriceItemCandidate {
                    meter: UsageMeter::TokenUncachedInput,
                    amount_picos,
                    pricing_quantity: 1_000_000,
                    charge_trigger: None,
                },
                PriceItemCandidate {
                    meter: UsageMeter::TokenOutput,
                    amount_picos: amount_picos * 2,
                    pricing_quantity: 1_000_000,
                    charge_trigger: None,
                },
            ],
        }),
        tiers: Vec::new(),
        tou_windows: Vec::new(),
    }
}

async fn create_card(database: &TestDatabase, card_id: i64, draft_id: i64, name: &str) {
    RateCardLifecycleRepository::create_empty(
        database.runtime().as_ref(),
        empty_input(card_id, draft_id, name),
    )
    .await
    .unwrap();
}

async fn create_card_for_kind(
    database: &TestDatabase,
    card_id: i64,
    draft_id: i64,
    name: &str,
    model_kind: ModelKind,
) {
    RateCardLifecycleRepository::create_empty(
        database.runtime().as_ref(),
        empty_input_for_kind(card_id, draft_id, name, model_kind),
    )
    .await
    .unwrap();
}

async fn create_published_card_for_race(
    database: &TestDatabase,
    card_id: i64,
    draft_id: i64,
    name: &str,
    effective_from: Option<i64>,
) {
    create_card(database, card_id, draft_id, name).await;
    RateCardLifecycleRepository::replace_draft(
        database.runtime().as_ref(),
        card_id,
        revision(0),
        config(effective_from, 100),
    )
    .await
    .unwrap();
    RateCardLifecycleRepository::publish_draft(
        database.runtime().as_ref(),
        card_id,
        revision(0),
        revision(1),
    )
    .await
    .unwrap();
}

async fn load(
    database: &TestDatabase,
    card_id: i64,
) -> crate::database::rate_card::RateCardAggregate {
    RateCardRepository::load(database.runtime().as_ref(), card_id)
        .await
        .unwrap()
        .unwrap()
}

async fn insert_binding_fixture(
    database: &TestDatabase,
    provider_id: i64,
    model_id: i64,
    card_id: i64,
) {
    let statements = vec![
        format!(
            "INSERT INTO provider (
                id, provider_key, name, provider_api_key_mode,
                is_enabled, created_at, updated_at
             ) VALUES (
                {provider_id}, 'provider-{provider_id}', 'Provider {provider_id}',
                'QUEUE', TRUE, 1, 1
             )"
        ),
        format!(
            "INSERT INTO model (
                id, provider_id, model_name, real_model_name, model_kind,
                source_selection_mode, is_enabled, created_at, updated_at
             ) VALUES (
                {model_id}, {provider_id}, 'model-{model_id}', 'real-{model_id}',
                'EMBEDDING', 'INHERIT_ALL', TRUE, 1, 1
             )"
        ),
        format!(
            "INSERT INTO model_rate_card_binding VALUES (
                {model_id}, {card_id}, 0, 1, 1
             )"
        ),
    ];
    database
        .runtime()
        .run_db(DatabaseWorkload::Foreground, move |connection| {
            Box::pin(async move {
                async_db_execute!(connection as conn, {
                    for statement in statements {
                        diesel_async::RunQueryDsl::execute(
                            diesel::sql_query(statement),
                            &mut **conn,
                        )
                        .await
                        .map_err(crate::database::error::PersistenceError::from)?;
                    }
                    Ok(())
                })
            })
        })
        .await
        .unwrap();
}

async fn insert_model_fixture(
    database: &TestDatabase,
    provider_id: i64,
    model_id: i64,
    model_kind: ModelKind,
) {
    let model_kind = match model_kind {
        ModelKind::Chat => "CHAT",
        ModelKind::Embedding => "EMBEDDING",
        ModelKind::Rerank => "RERANK",
    };
    let statements = vec![
        format!(
            "INSERT INTO provider (
                    id, provider_key, name, provider_api_key_mode,
                    is_enabled, created_at, updated_at
                 ) VALUES (
                    {provider_id}, 'provider-{provider_id}', 'Provider {provider_id}',
                    'QUEUE', TRUE, 1, 1
                 )"
        ),
        format!(
            "INSERT INTO model (
                    id, provider_id, model_name, real_model_name, model_kind,
                    source_selection_mode, is_enabled, created_at, updated_at
                 ) VALUES (
                    {model_id}, {provider_id}, 'model-{model_id}', 'real-{model_id}',
                    '{model_kind}', 'INHERIT_ALL', TRUE, 1, 1
                 )"
        ),
    ];
    database
        .runtime()
        .run_db(DatabaseWorkload::Foreground, move |connection| {
            Box::pin(async move {
                async_db_execute!(connection as conn, {
                    for statement in statements {
                        diesel_async::RunQueryDsl::execute(
                            diesel::sql_query(statement),
                            &mut **conn,
                        )
                        .await
                        .map_err(crate::database::error::PersistenceError::from)?;
                    }
                    Ok(())
                })
            })
        })
        .await
        .unwrap();
}

async fn binding(
    database: &TestDatabase,
    model_id: i64,
) -> Option<crate::database::rate_card::PersistedModelRateCardBinding> {
    RateCardRepository::load_bindings_for_models(database.runtime().as_ref(), &[model_id])
        .await
        .unwrap()
        .remove(&model_id)
}

async fn assert_primary_lifecycle(database: &TestDatabase, id_base: i64) {
    let runtime = database.runtime();
    let card_id = id_base + 1;
    let version_1 = id_base + 101;
    let version_2 = id_base + 102;
    let version_3 = id_base + 103;
    let version_4 = id_base + 104;
    create_card(database, card_id, version_1, "Lifecycle").await;

    let archive_error =
        RateCardLifecycleRepository::set_archived(runtime.as_ref(), card_id, revision(0), true)
            .await
            .unwrap_err();
    assert!(matches!(
        archive_error,
        RateCardLifecycleError::StateConflict {
            operation: "archive",
            reason: "card still has a draft"
        }
    ));

    let mut invalid = config(None, 100);
    invalid.base.as_mut().unwrap().items[0].amount_picos = -1;
    assert!(matches!(
            RateCardLifecycleRepository::replace_draft(
                runtime.as_ref(),
                card_id,
                revision(0),
                invalid,
            )
            .await,
            Err(RateCardLifecycleError::Validation(_))
        ));
    let untouched = load(database, card_id).await;
    assert_eq!(untouched.card.revision.get(), 0);
    assert_eq!(untouched.draft().unwrap().revision.get(), 0);
    assert!(untouched.draft().unwrap().bands.is_empty());

    let replaced = RateCardLifecycleRepository::replace_draft(
        runtime.as_ref(),
        card_id,
        revision(0),
        config(None, 100),
    )
    .await
    .unwrap();
    assert_eq!(replaced.card_revision, 0);
    assert_eq!(replaced.version_revision, Some(1));
    let stale = RateCardLifecycleRepository::replace_draft(
        runtime.as_ref(),
        card_id,
        revision(0),
        config(None, 999),
    )
    .await
    .unwrap_err();
    assert!(matches!(
        stale,
        RateCardLifecycleError::RateCardRevisionConflict {
            target: RateCardRevisionTarget::Draft(id),
            expected: 0,
        } if id == version_1
    ));
    let after_stale = load(database, card_id).await;
    assert_eq!(after_stale.draft().unwrap().revision.get(), 1);
    assert_eq!(
        after_stale.draft().unwrap().bands[0].items[0].amount_picos,
        100
    );

    let before_publish = Utc::now().timestamp_millis();
    let published = RateCardLifecycleRepository::publish_draft(
        runtime.as_ref(),
        card_id,
        revision(0),
        revision(1),
    )
    .await
    .unwrap();
    let after_publish = Utc::now().timestamp_millis();
    assert_eq!(published.card_revision, 1);
    assert_eq!(published.version_revision, Some(2));
    assert!((before_publish..=after_publish).contains(&published.effective_from.unwrap()));
    assert!(matches!(
        RateCardLifecycleRepository::cancel_future_version(
            runtime.as_ref(),
            card_id,
            version_1,
            revision(1),
        )
        .await,
        Err(RateCardLifecycleError::StateConflict {
            operation: "cancel version",
            reason: "version is already effective",
        })
    ));

    let created = RateCardLifecycleRepository::create_draft_from_version(
        runtime.as_ref(),
        card_id,
        version_1,
        version_2,
        revision(1),
    )
    .await
    .unwrap();
    assert_eq!(created.card_revision, 2);
    let aggregate = load(database, card_id).await;
    let draft = aggregate.draft().unwrap();
    assert_eq!(draft.id, version_2);
    assert_eq!(draft.version_number.get(), 3);
    assert_eq!(draft.effective_from, published.effective_from);
    assert!(matches!(
        RateCardLifecycleRepository::publish_draft(
            runtime.as_ref(),
            card_id,
            revision(2),
            revision(0),
        )
        .await,
        Err(RateCardLifecycleError::StateConflict {
            operation: "publish draft",
            reason: "explicit effective time is not in the future",
        })
    ));

    let future = Utc::now().timestamp_millis() + 600_000;
    RateCardLifecycleRepository::replace_draft(
        runtime.as_ref(),
        card_id,
        revision(0),
        config(Some(future), 200),
    )
    .await
    .unwrap();
    RateCardLifecycleRepository::publish_draft(runtime.as_ref(), card_id, revision(2), revision(1))
        .await
        .unwrap();
    let created = RateCardLifecycleRepository::create_draft_from_version(
        runtime.as_ref(),
        card_id,
        version_2,
        version_3,
        revision(3),
    )
    .await
    .unwrap();
    assert_eq!(created.card_revision, 4);
    assert_eq!(
        load(database, card_id)
            .await
            .draft()
            .unwrap()
            .version_number
            .get(),
        5
    );
    assert!(matches!(
        RateCardLifecycleRepository::publish_draft(
            runtime.as_ref(),
            card_id,
            revision(4),
            revision(0),
        )
        .await,
        Err(RateCardLifecycleError::TimelineConflict)
    ));
    let after_duplicate = load(database, card_id).await;
    assert_eq!(after_duplicate.card.revision.get(), 4);
    assert_eq!(after_duplicate.draft().unwrap().revision.get(), 0);

    RateCardLifecycleRepository::discard_draft(runtime.as_ref(), card_id, revision(4), revision(0))
        .await
        .unwrap();
    RateCardLifecycleRepository::cancel_future_version(
        runtime.as_ref(),
        card_id,
        version_2,
        revision(5),
    )
    .await
    .unwrap();
    let reused = RateCardLifecycleRepository::create_draft_from_version(
        runtime.as_ref(),
        card_id,
        version_2,
        version_4,
        revision(6),
    )
    .await
    .unwrap();
    assert_eq!(reused.card_revision, 7);
    let reused_draft = load(database, card_id).await;
    assert_eq!(reused_draft.draft().unwrap().version_number.get(), 8);
    assert_eq!(reused_draft.draft().unwrap().effective_from, Some(future));
    RateCardLifecycleRepository::publish_draft(runtime.as_ref(), card_id, revision(7), revision(0))
        .await
        .unwrap();

    let archived =
        RateCardLifecycleRepository::set_archived(runtime.as_ref(), card_id, revision(8), true)
            .await
            .unwrap();
    assert_eq!(archived.card_revision, 9);
    assert_eq!(
        load(database, card_id).await.card.state,
        CardState::Archived
    );
    assert!(matches!(
        RateCardLifecycleRepository::update_metadata(
            runtime.as_ref(),
            card_id,
            revision(9),
            validate_card_metadata("Archived rename", None).unwrap(),
        )
        .await,
        Err(RateCardLifecycleError::StateConflict {
            operation: "update metadata",
            reason: "card is archived",
        })
    ));
    RateCardLifecycleRepository::cancel_future_version(
        runtime.as_ref(),
        card_id,
        version_4,
        revision(9),
    )
    .await
    .unwrap();
    RateCardLifecycleRepository::set_archived(runtime.as_ref(), card_id, revision(10), false)
        .await
        .unwrap();
    assert_eq!(load(database, card_id).await.card.state, CardState::Active);
    assert!(matches!(
        RateCardLifecycleRepository::delete_never_published_card(
            runtime.as_ref(),
            card_id,
            revision(11),
        )
        .await,
        Err(RateCardLifecycleError::StateConflict {
            operation: "delete card",
            reason: "card has published or cancelled history",
        })
    ));
}

async fn assert_copy_and_delete(database: &TestDatabase, id_base: i64) {
    let runtime = database.runtime();
    let source_card_id = id_base + 1;
    let source_draft_id = id_base + 101;
    create_card(database, source_card_id, source_draft_id, "Copy source").await;
    RateCardLifecycleRepository::replace_draft(
        runtime.as_ref(),
        source_card_id,
        revision(0),
        config(Some(Utc::now().timestamp_millis() + 600_000), 700),
    )
    .await
    .unwrap();
    let source_before = load(database, source_card_id).await;
    assert!(matches!(
        RateCardLifecycleRepository::copy_version_to_new_card(
            runtime.as_ref(),
            CopyRateCardInput {
                source_version_id: source_draft_id,
                expected_source_draft_revision: Some(revision(0)),
                target_rate_card_id: id_base + 2,
                target_draft_version_id: id_base + 102,
                metadata: validate_card_metadata("Stale target", None).unwrap(),
            },
        )
        .await,
        Err(RateCardLifecycleError::RateCardRevisionConflict {
            target: RateCardRevisionTarget::Draft(id),
            expected: 0,
        }) if id == source_draft_id
    ));
    assert!(
        RateCardRepository::load(runtime.as_ref(), id_base + 2)
            .await
            .unwrap()
            .is_none()
    );
    RateCardLifecycleRepository::copy_version_to_new_card(
        runtime.as_ref(),
        CopyRateCardInput {
            source_version_id: source_draft_id,
            expected_source_draft_revision: Some(revision(1)),
            target_rate_card_id: id_base + 3,
            target_draft_version_id: id_base + 103,
            metadata: validate_card_metadata("Copied target", Some("fresh".into())).unwrap(),
        },
    )
    .await
    .unwrap();
    assert_eq!(load(database, source_card_id).await, source_before);
    let copied = load(database, id_base + 3).await;
    assert_eq!(copied.card.name, "Copied target");
    assert_eq!(copied.card.description.as_deref(), Some("fresh"));
    assert_eq!(copied.card.model_kind, ModelKind::Embedding);
    assert_eq!(copied.card.currency.as_str(), "USD");
    let copied_draft = copied.draft().unwrap();
    assert_eq!(copied_draft.version_number.get(), 1);
    assert_eq!(copied_draft.revision.get(), 0);
    assert_eq!(copied_draft.effective_from, None);
    assert_eq!(copied_draft.bands[0].items[0].amount_picos, 700);

    RateCardLifecycleRepository::publish_draft(
        runtime.as_ref(),
        source_card_id,
        revision(0),
        revision(1),
    )
    .await
    .unwrap();
    RateCardLifecycleRepository::copy_version_to_new_card(
        runtime.as_ref(),
        CopyRateCardInput {
            source_version_id: source_draft_id,
            expected_source_draft_revision: None,
            target_rate_card_id: id_base + 5,
            target_draft_version_id: id_base + 105,
            metadata: validate_card_metadata("Published copy", None).unwrap(),
        },
    )
    .await
    .unwrap();
    assert!(matches!(
        RateCardLifecycleRepository::copy_version_to_new_card(
            runtime.as_ref(),
            CopyRateCardInput {
                source_version_id: source_draft_id,
                expected_source_draft_revision: Some(revision(2)),
                target_rate_card_id: id_base + 6,
                target_draft_version_id: id_base + 106,
                metadata: validate_card_metadata("Bad immutable copy", None).unwrap(),
            },
        )
        .await,
        Err(RateCardLifecycleError::StateConflict {
            operation: "copy version",
            reason: "immutable source does not accept a draft revision",
        })
    ));
    RateCardLifecycleRepository::cancel_future_version(
        runtime.as_ref(),
        source_card_id,
        source_draft_id,
        revision(1),
    )
    .await
    .unwrap();
    RateCardLifecycleRepository::copy_version_to_new_card(
        runtime.as_ref(),
        CopyRateCardInput {
            source_version_id: source_draft_id,
            expected_source_draft_revision: None,
            target_rate_card_id: id_base + 7,
            target_draft_version_id: id_base + 107,
            metadata: validate_card_metadata("Cancelled copy", None).unwrap(),
        },
    )
    .await
    .unwrap();
    assert!(matches!(
        RateCardLifecycleRepository::update_metadata(
            runtime.as_ref(),
            source_card_id,
            revision(2),
            validate_card_metadata("Copied target", None).unwrap(),
        )
        .await,
        Err(RateCardLifecycleError::NameConflict)
    ));
    assert_eq!(load(database, source_card_id).await.card.revision.get(), 2);

    let delete_card_id = id_base + 4;
    create_card(database, delete_card_id, id_base + 104, "Delete me").await;
    RateCardLifecycleRepository::delete_never_published_card(
        runtime.as_ref(),
        delete_card_id,
        revision(0),
    )
    .await
    .unwrap();
    assert!(
        RateCardRepository::load(runtime.as_ref(), delete_card_id)
            .await
            .unwrap()
            .is_none()
    );

    let bound_card_id = id_base + 8;
    create_card(database, bound_card_id, id_base + 108, "Bound draft").await;
    insert_binding_fixture(database, id_base + 208, id_base + 308, bound_card_id).await;
    let bound_delete = RateCardLifecycleRepository::delete_never_published_card(
        runtime.as_ref(),
        bound_card_id,
        revision(0),
    )
    .await;
    assert!(
        matches!(
            bound_delete,
            Err(RateCardLifecycleError::StateConflict {
                operation: "delete card",
                reason: "card is bound to a model",
            })
        ),
        "unexpected bound delete result: {bound_delete:?}"
    );
    assert!(
        RateCardRepository::load(runtime.as_ref(), bound_card_id)
            .await
            .unwrap()
            .is_some()
    );
}

async fn assert_model_rate_card_binding_atomic_contract(database: &TestDatabase, id_base: i64) {
    let runtime = database.runtime();
    let current_card = id_base + 1;
    let future_card = id_base + 2;
    let archived_card = id_base + 3;
    let chat_card = id_base + 4;
    for (card_id, draft_id, name, kind, effective_from) in [
        (
            current_card,
            id_base + 101,
            "Binding current",
            ModelKind::Embedding,
            None,
        ),
        (
            future_card,
            id_base + 102,
            "Binding future",
            ModelKind::Embedding,
            Some(Utc::now().timestamp_millis() + 600_000),
        ),
        (
            archived_card,
            id_base + 103,
            "Binding archived",
            ModelKind::Embedding,
            None,
        ),
        (
            chat_card,
            id_base + 104,
            "Binding chat",
            ModelKind::Chat,
            None,
        ),
    ] {
        create_card_for_kind(database, card_id, draft_id, name, kind).await;
        let candidate = if kind == ModelKind::Chat {
            chat_config(effective_from, 100)
        } else {
            config(effective_from, 100)
        };
        RateCardLifecycleRepository::replace_draft(
            runtime.as_ref(),
            card_id,
            revision(0),
            candidate,
        )
        .await
        .unwrap();
        RateCardLifecycleRepository::publish_draft(
            runtime.as_ref(),
            card_id,
            revision(0),
            revision(1),
        )
        .await
        .unwrap();
    }
    RateCardLifecycleRepository::set_archived(runtime.as_ref(), archived_card, revision(1), true)
        .await
        .unwrap();

    let model_id = id_base + 201;
    insert_model_fixture(database, id_base + 301, model_id, ModelKind::Embedding).await;
    let bound = RateCardLifecycleRepository::set_model_binding(
        runtime.as_ref(),
        SetModelRateCardBindingInput {
            model_id,
            rate_card_id: current_card,
            expected_binding: BindingExpectation::Unbound,
            allow_no_effective_version: false,
        },
    )
    .await
    .unwrap();
    assert_eq!(bound.previous_rate_card_id, None);
    assert_eq!(bound.binding_revision, Some(0));
    assert!(bound.binding_changed);
    assert!(!bound.no_effective_version_warning);

    let same = RateCardLifecycleRepository::set_model_binding(
        runtime.as_ref(),
        SetModelRateCardBindingInput {
            model_id,
            rate_card_id: current_card,
            expected_binding: BindingExpectation::Bound {
                revision: revision(0),
            },
            allow_no_effective_version: false,
        },
    )
    .await
    .unwrap();
    assert!(!same.binding_changed);
    assert_eq!(same.binding_revision, Some(0));

    assert!(matches!(
        RateCardLifecycleRepository::set_model_binding(
            runtime.as_ref(),
            SetModelRateCardBindingInput {
                model_id,
                rate_card_id: future_card,
                expected_binding: BindingExpectation::Unbound,
                allow_no_effective_version: false,
            },
        )
        .await,
        Err(RateCardLifecycleError::BindingConflict { .. })
    ));
    assert!(matches!(
        RateCardLifecycleRepository::set_model_binding(
            runtime.as_ref(),
            SetModelRateCardBindingInput {
                model_id,
                rate_card_id: future_card,
                expected_binding: BindingExpectation::Bound {
                    revision: revision(0),
                },
                allow_no_effective_version: false,
            },
        )
        .await,
        Err(RateCardLifecycleError::NoEffectiveVersion { rate_card_id })
            if rate_card_id == future_card
    ));
    assert_eq!(
        binding(database, model_id).await.unwrap().rate_card_id,
        current_card
    );

    let switched = RateCardLifecycleRepository::set_model_binding(
        runtime.as_ref(),
        SetModelRateCardBindingInput {
            model_id,
            rate_card_id: future_card,
            expected_binding: BindingExpectation::Bound {
                revision: revision(0),
            },
            allow_no_effective_version: true,
        },
    )
    .await
    .unwrap();
    assert_eq!(switched.previous_rate_card_id, Some(current_card));
    assert_eq!(switched.binding_revision, Some(1));
    assert!(switched.no_effective_version_warning);
    assert!(matches!(
        RateCardLifecycleRepository::unbind_model(
            runtime.as_ref(),
            UnbindModelRateCardInput {
                model_id,
                expected_binding: BindingExpectation::Bound {
                    revision: revision(0),
                },
            },
        )
        .await,
        Err(RateCardLifecycleError::BindingConflict { .. })
    ));
    assert_eq!(binding(database, model_id).await.unwrap().revision.get(), 1);
    let unbound = RateCardLifecycleRepository::unbind_model(
        runtime.as_ref(),
        UnbindModelRateCardInput {
            model_id,
            expected_binding: BindingExpectation::Bound {
                revision: revision(1),
            },
        },
    )
    .await
    .unwrap();
    assert!(unbound.binding_changed);
    assert!(binding(database, model_id).await.is_none());
    assert!(
        !RateCardLifecycleRepository::unbind_model(
            runtime.as_ref(),
            UnbindModelRateCardInput {
                model_id,
                expected_binding: BindingExpectation::Unbound,
            },
        )
        .await
        .unwrap()
        .binding_changed
    );

    assert!(matches!(
        RateCardLifecycleRepository::set_model_binding(
            runtime.as_ref(),
            SetModelRateCardBindingInput {
                model_id,
                rate_card_id: chat_card,
                expected_binding: BindingExpectation::Unbound,
                allow_no_effective_version: false,
            },
        )
        .await,
        Err(RateCardLifecycleError::ModelKindMismatch { .. })
    ));
    assert!(matches!(
        RateCardLifecycleRepository::set_model_binding(
            runtime.as_ref(),
            SetModelRateCardBindingInput {
                model_id,
                rate_card_id: archived_card,
                expected_binding: BindingExpectation::Unbound,
                allow_no_effective_version: false,
            },
        )
        .await,
        Err(RateCardLifecycleError::StateConflict {
            operation: "bind Model",
            reason: "Rate Card is archived",
        })
    ));
    assert!(matches!(
        RateCardLifecycleRepository::set_model_binding(
            runtime.as_ref(),
            SetModelRateCardBindingInput {
                model_id: i64::MAX,
                rate_card_id: current_card,
                expected_binding: BindingExpectation::Unbound,
                allow_no_effective_version: false,
            },
        )
        .await,
        Err(RateCardLifecycleError::NotFound(RateCardMissingTarget::Model(id)))
            if id == i64::MAX
    ));

    let chat_model_id = id_base + 202;
    insert_model_fixture(database, id_base + 302, chat_model_id, ModelKind::Chat).await;
    let quick_card = id_base + 10;
    let quick_version = id_base + 110;
    let quick = RateCardLifecycleRepository::quick_create_published_and_bind(
        runtime.as_ref(),
        QuickCreatePublishedRateCardAndBindInput {
            model_id: chat_model_id,
            expected_binding: BindingExpectation::Unbound,
            rate_card_id: quick_card,
            version_id: quick_version,
            metadata: validate_card_metadata("Quick atomic", None).unwrap(),
            currency: CurrencyCode::parse("USD").unwrap(),
            config: chat_config(None, 123),
        },
    )
    .await
    .unwrap();
    assert_eq!(quick.binding_revision, Some(0));
    let quick_aggregate = load(database, quick_card).await;
    assert_eq!(quick_aggregate.card.revision.get(), 1);
    let quick_published = &quick_aggregate.versions[0];
    assert_eq!(
        quick_published.state,
        crate::domain::cost::rate_card::VersionState::Published
    );
    assert_eq!(quick_published.revision.get(), 1);
    assert!(quick_published.effective_from.unwrap() <= Utc::now().timestamp_millis());

    let invalid_quick_card = id_base + 11;
    assert!(matches!(
        RateCardLifecycleRepository::quick_create_published_and_bind(
            runtime.as_ref(),
            QuickCreatePublishedRateCardAndBindInput {
                model_id: chat_model_id,
                expected_binding: BindingExpectation::Bound {
                    revision: revision(0),
                },
                rate_card_id: invalid_quick_card,
                version_id: id_base + 111,
                metadata: validate_card_metadata("Invalid quick atomic", None).unwrap(),
                currency: CurrencyCode::parse("USD").unwrap(),
                config: chat_config(None, -1),
            },
        )
        .await,
        Err(RateCardLifecycleError::Validation(_))
    ));
    assert!(
        RateCardRepository::load(runtime.as_ref(), invalid_quick_card)
            .await
            .unwrap()
            .is_none()
    );
    assert_eq!(
        binding(database, chat_model_id).await.unwrap().rate_card_id,
        quick_card
    );

    let stale_quick_card = id_base + 12;
    assert!(matches!(
        RateCardLifecycleRepository::quick_create_published_and_bind(
            runtime.as_ref(),
            QuickCreatePublishedRateCardAndBindInput {
                model_id: chat_model_id,
                expected_binding: BindingExpectation::Unbound,
                rate_card_id: stale_quick_card,
                version_id: id_base + 112,
                metadata: validate_card_metadata("Stale quick atomic", None).unwrap(),
                currency: CurrencyCode::parse("USD").unwrap(),
                config: chat_config(None, 100),
            },
        )
        .await,
        Err(RateCardLifecycleError::BindingConflict { .. })
    ));
    assert!(
        RateCardRepository::load(runtime.as_ref(), stale_quick_card)
            .await
            .unwrap()
            .is_none()
    );
    assert!(matches!(
        RateCardLifecycleRepository::quick_create_published_and_bind(
            runtime.as_ref(),
            QuickCreatePublishedRateCardAndBindInput {
                model_id,
                expected_binding: BindingExpectation::Unbound,
                rate_card_id: id_base + 13,
                version_id: id_base + 113,
                metadata: validate_card_metadata("Wrong quick kind", None).unwrap(),
                currency: CurrencyCode::parse("USD").unwrap(),
                config: chat_config(None, 100),
            },
        )
        .await,
        Err(RateCardLifecycleError::StateConflict {
            operation: "quick create and bind",
            reason: "quick create only supports CHAT Models",
        })
    ));

    let publish_card = id_base + 20;
    let publish_draft = id_base + 120;
    create_card_for_kind(
        database,
        publish_card,
        publish_draft,
        "Publish bind atomic",
        ModelKind::Chat,
    )
    .await;
    RateCardLifecycleRepository::replace_draft(
        runtime.as_ref(),
        publish_card,
        revision(0),
        chat_config(Some(Utc::now().timestamp_millis() + 600_000), 444),
    )
    .await
    .unwrap();
    let before_publish = Utc::now().timestamp_millis();
    let published = RateCardLifecycleRepository::publish_draft_and_bind(
        runtime.as_ref(),
        PublishDraftAndBindInput {
            model_id: chat_model_id,
            rate_card_id: publish_card,
            expected_card_revision: revision(0),
            expected_draft_revision: revision(1),
            expected_binding: BindingExpectation::Bound {
                revision: revision(0),
            },
        },
    )
    .await
    .unwrap();
    let after_publish = Utc::now().timestamp_millis();
    assert_eq!(published.previous_rate_card_id, Some(quick_card));
    assert_eq!(published.binding_revision, Some(1));
    assert!(
        (before_publish..=after_publish)
            .contains(&published.card_receipt.unwrap().effective_from.unwrap())
    );
    assert_eq!(
        binding(database, chat_model_id).await.unwrap().rate_card_id,
        publish_card
    );

    let invalid_publish_card = id_base + 21;
    create_card_for_kind(
        database,
        invalid_publish_card,
        id_base + 121,
        "Invalid publish bind",
        ModelKind::Chat,
    )
    .await;
    assert!(matches!(
        RateCardLifecycleRepository::publish_draft_and_bind(
            runtime.as_ref(),
            PublishDraftAndBindInput {
                model_id: chat_model_id,
                rate_card_id: invalid_publish_card,
                expected_card_revision: revision(0),
                expected_draft_revision: revision(0),
                expected_binding: BindingExpectation::Bound {
                    revision: revision(1),
                },
            },
        )
        .await,
        Err(RateCardLifecycleError::Validation(_))
    ));
    assert_eq!(
        load(database, invalid_publish_card)
            .await
            .card
            .revision
            .get(),
        0
    );
    assert_eq!(
        binding(database, chat_model_id).await.unwrap().rate_card_id,
        publish_card
    );

    let stale_publish_card = id_base + 22;
    create_card_for_kind(
        database,
        stale_publish_card,
        id_base + 122,
        "Stale publish bind",
        ModelKind::Chat,
    )
    .await;
    RateCardLifecycleRepository::replace_draft(
        runtime.as_ref(),
        stale_publish_card,
        revision(0),
        chat_config(None, 555),
    )
    .await
    .unwrap();
    assert!(matches!(
        RateCardLifecycleRepository::publish_draft_and_bind(
            runtime.as_ref(),
            PublishDraftAndBindInput {
                model_id: chat_model_id,
                rate_card_id: stale_publish_card,
                expected_card_revision: revision(0),
                expected_draft_revision: revision(0),
                expected_binding: BindingExpectation::Bound {
                    revision: revision(1),
                },
            },
        )
        .await,
        Err(RateCardLifecycleError::RateCardRevisionConflict {
            target: RateCardRevisionTarget::Draft(id),
            expected: 0,
        }) if id == id_base + 122
    ));
    let after_stale_publish = load(database, stale_publish_card).await;
    assert_eq!(after_stale_publish.card.revision.get(), 0);
    assert_eq!(after_stale_publish.draft().unwrap().revision.get(), 1);
    assert_eq!(
        binding(database, chat_model_id).await.unwrap().rate_card_id,
        publish_card
    );

    let concurrent_model_id = id_base + 203;
    insert_model_fixture(
        database,
        id_base + 303,
        concurrent_model_id,
        ModelKind::Embedding,
    )
    .await;
    let first = RateCardLifecycleRepository::set_model_binding(
        runtime.as_ref(),
        SetModelRateCardBindingInput {
            model_id: concurrent_model_id,
            rate_card_id: current_card,
            expected_binding: BindingExpectation::Unbound,
            allow_no_effective_version: false,
        },
    );
    let second = RateCardLifecycleRepository::set_model_binding(
        runtime.as_ref(),
        SetModelRateCardBindingInput {
            model_id: concurrent_model_id,
            rate_card_id: id_base + 23,
            expected_binding: BindingExpectation::Unbound,
            allow_no_effective_version: false,
        },
    );
    create_card(database, id_base + 23, id_base + 123, "Concurrent binding").await;
    RateCardLifecycleRepository::replace_draft(
        runtime.as_ref(),
        id_base + 23,
        revision(0),
        config(None, 100),
    )
    .await
    .unwrap();
    RateCardLifecycleRepository::publish_draft(
        runtime.as_ref(),
        id_base + 23,
        revision(0),
        revision(1),
    )
    .await
    .unwrap();
    let (first, second) = tokio::join!(first, second);
    let results = [first, second];
    assert_eq!(results.iter().filter(|result| result.is_ok()).count(), 1);
    assert_eq!(
        results
            .iter()
            .filter(|result| matches!(
                result,
                Err(RateCardLifecycleError::BindingConflict { model_id, .. })
                    if *model_id == concurrent_model_id
            ))
            .count(),
        1
    );
}

async fn assert_concurrent_revision_conflict(database: &TestDatabase, id_base: i64) {
    let runtime = database.runtime();
    let card_id = id_base + 1;
    create_card(database, card_id, id_base + 101, "Concurrent").await;
    let first = RateCardLifecycleRepository::update_metadata(
        runtime.as_ref(),
        card_id,
        revision(0),
        validate_card_metadata("Concurrent first", None).unwrap(),
    );
    let second = RateCardLifecycleRepository::update_metadata(
        runtime.as_ref(),
        card_id,
        revision(0),
        validate_card_metadata("Concurrent second", None).unwrap(),
    );
    let (first, second) = tokio::join!(first, second);
    let results = [first, second];
    assert_eq!(results.iter().filter(|result| result.is_ok()).count(), 1);
    assert_eq!(
        results
            .iter()
            .filter(|result| matches!(
                result,
                Err(RateCardLifecycleError::RateCardRevisionConflict {
                    target: RateCardRevisionTarget::Card(id),
                    expected: 0,
                }) if *id == card_id
            ))
            .count(),
        1
    );
    assert_eq!(load(database, card_id).await.card.revision.get(), 1);

    let first = RateCardLifecycleRepository::replace_draft(
        runtime.as_ref(),
        card_id,
        revision(0),
        config(None, 111),
    );
    let second = RateCardLifecycleRepository::replace_draft(
        runtime.as_ref(),
        card_id,
        revision(0),
        config(None, 222),
    );
    let (first, second) = tokio::join!(first, second);
    let results = [first, second];
    assert_eq!(results.iter().filter(|result| result.is_ok()).count(), 1);
    assert_eq!(
        results
            .iter()
            .filter(|result| matches!(
                result,
                Err(RateCardLifecycleError::RateCardRevisionConflict {
                    target: RateCardRevisionTarget::Draft(id),
                    expected: 0,
                }) if *id == id_base + 101
            ))
            .count(),
        1
    );
    let aggregate = load(database, card_id).await;
    assert_eq!(aggregate.card.revision.get(), 1);
    assert_eq!(aggregate.draft().unwrap().revision.get(), 1);
    assert!(matches!(
        aggregate.draft().unwrap().bands[0].items[0].amount_picos,
        111 | 222
    ));
}

async fn assert_adversarial_interleaving_contract(database: &TestDatabase, id_base: i64) {
    let runtime = database.runtime();

    let draft_card = id_base + 1;
    let published_version = id_base + 101;
    create_published_card_for_race(
        database,
        draft_card,
        published_version,
        "Race double Draft",
        None,
    )
    .await;
    let first = RateCardLifecycleRepository::create_draft_from_version(
        runtime.as_ref(),
        draft_card,
        published_version,
        id_base + 102,
        revision(1),
    );
    let second = RateCardLifecycleRepository::create_draft_from_version(
        runtime.as_ref(),
        draft_card,
        published_version,
        id_base + 103,
        revision(1),
    );
    let (first, second) = tokio::join!(first, second);
    let results = [first, second];
    assert_eq!(results.iter().filter(|result| result.is_ok()).count(), 1);
    assert_eq!(
        results
            .iter()
            .filter(|result| matches!(
                result,
                Err(RateCardLifecycleError::RateCardRevisionConflict {
                    target: RateCardRevisionTarget::Card(id),
                    expected: 1,
                }) if *id == draft_card
            ))
            .count(),
        1
    );
    let aggregate = load(database, draft_card).await;
    assert_eq!(aggregate.card.revision.get(), 2);
    assert_eq!(
        aggregate
            .versions
            .iter()
            .filter(|version| version.state == crate::domain::cost::rate_card::VersionState::Draft)
            .count(),
        1
    );

    let publish_save_card = id_base + 2;
    let publish_save_draft = id_base + 201;
    create_card(
        database,
        publish_save_card,
        publish_save_draft,
        "Race publish save",
    )
    .await;
    RateCardLifecycleRepository::replace_draft(
        runtime.as_ref(),
        publish_save_card,
        revision(0),
        config(None, 100),
    )
    .await
    .unwrap();
    let publish = RateCardLifecycleRepository::publish_draft(
        runtime.as_ref(),
        publish_save_card,
        revision(0),
        revision(1),
    );
    let save = RateCardLifecycleRepository::replace_draft(
        runtime.as_ref(),
        publish_save_card,
        revision(1),
        config(None, 222),
    );
    let (publish, save) = tokio::join!(publish, save);
    assert_ne!(publish.is_ok(), save.is_ok());
    let aggregate = load(database, publish_save_card).await;
    if publish.is_ok() {
        assert!(aggregate.draft().is_none());
        assert_eq!(aggregate.card.revision.get(), 1);
    } else {
        assert_eq!(aggregate.draft().unwrap().revision.get(), 2);
        assert_eq!(aggregate.card.revision.get(), 0);
    }

    let cancel_card = id_base + 3;
    let cancel_version = id_base + 301;
    let boundary = Utc::now().timestamp_millis() + 600_000;
    create_published_card_for_race(
        database,
        cancel_card,
        cancel_version,
        "Race cancel boundary",
        Some(boundary),
    )
    .await;
    let before_boundary = RateCardLifecycleRepository::cancel_future_version_at(
        runtime.as_ref(),
        cancel_card,
        cancel_version,
        revision(1),
        boundary - 1,
    );
    let at_boundary = RateCardLifecycleRepository::cancel_future_version_at(
        runtime.as_ref(),
        cancel_card,
        cancel_version,
        revision(1),
        boundary,
    );
    let (before_boundary, at_boundary) = tokio::join!(before_boundary, at_boundary);
    assert!(before_boundary.is_ok());
    assert!(at_boundary.is_err());
    assert_eq!(
        load(database, cancel_card).await.versions[0].state,
        crate::domain::cost::rate_card::VersionState::Cancelled
    );

    let bound_card = id_base + 4;
    let switch_left = id_base + 5;
    let switch_right = id_base + 6;
    for (card_id, draft_id, name) in [
        (bound_card, id_base + 401, "Race bound"),
        (switch_left, id_base + 501, "Race switch left"),
        (switch_right, id_base + 601, "Race switch right"),
    ] {
        create_published_card_for_race(database, card_id, draft_id, name, None).await;
    }
    let switch_model = id_base + 701;
    insert_model_fixture(database, id_base + 700, switch_model, ModelKind::Embedding).await;
    RateCardLifecycleRepository::set_model_binding(
        runtime.as_ref(),
        SetModelRateCardBindingInput {
            model_id: switch_model,
            rate_card_id: bound_card,
            expected_binding: BindingExpectation::Unbound,
            allow_no_effective_version: false,
        },
    )
    .await
    .unwrap();
    let left = RateCardLifecycleRepository::set_model_binding(
        runtime.as_ref(),
        SetModelRateCardBindingInput {
            model_id: switch_model,
            rate_card_id: switch_left,
            expected_binding: BindingExpectation::Bound {
                revision: revision(0),
            },
            allow_no_effective_version: false,
        },
    );
    let right = RateCardLifecycleRepository::set_model_binding(
        runtime.as_ref(),
        SetModelRateCardBindingInput {
            model_id: switch_model,
            rate_card_id: switch_right,
            expected_binding: BindingExpectation::Bound {
                revision: revision(0),
            },
            allow_no_effective_version: false,
        },
    );
    let (left, right) = tokio::join!(left, right);
    let results = [left, right];
    assert_eq!(results.iter().filter(|result| result.is_ok()).count(), 1);
    assert_eq!(
        results
            .iter()
            .filter(|result| matches!(
                result,
                Err(RateCardLifecycleError::BindingConflict { model_id, .. })
                    if *model_id == switch_model
            ))
            .count(),
        1
    );
    let switched = binding(database, switch_model).await.unwrap();
    assert_eq!(switched.revision.get(), 1);
    assert!(matches!(switched.rate_card_id, id if id == switch_left || id == switch_right));

    let archive_card = id_base + 7;
    create_published_card_for_race(
        database,
        archive_card,
        id_base + 801,
        "Race archive bind",
        None,
    )
    .await;
    let archive_model = id_base + 802;
    insert_model_fixture(database, id_base + 800, archive_model, ModelKind::Embedding).await;
    let archive = RateCardLifecycleRepository::set_archived(
        runtime.as_ref(),
        archive_card,
        revision(1),
        true,
    );
    let bind_during_archive = RateCardLifecycleRepository::set_model_binding(
        runtime.as_ref(),
        SetModelRateCardBindingInput {
            model_id: archive_model,
            rate_card_id: archive_card,
            expected_binding: BindingExpectation::Unbound,
            allow_no_effective_version: false,
        },
    );
    let (archive, bind_during_archive) = tokio::join!(archive, bind_during_archive);
    assert!(archive.is_ok());
    assert!(
        bind_during_archive.is_ok()
            || matches!(
                bind_during_archive,
                Err(RateCardLifecycleError::StateConflict {
                    operation: "bind Model",
                    reason: "Rate Card is archived",
                })
            )
    );
    assert_eq!(
        load(database, archive_card).await.card.state,
        CardState::Archived
    );
    if let Some(binding) = binding(database, archive_model).await {
        assert_eq!(binding.rate_card_id, archive_card);
    }

    let delete_card = id_base + 8;
    create_card(database, delete_card, id_base + 901, "Race delete bind").await;
    let delete_model = id_base + 902;
    insert_model_fixture(database, id_base + 900, delete_model, ModelKind::Embedding).await;
    let delete = RateCardLifecycleRepository::delete_never_published_card(
        runtime.as_ref(),
        delete_card,
        revision(0),
    );
    let bind_during_delete = RateCardLifecycleRepository::set_model_binding(
        runtime.as_ref(),
        SetModelRateCardBindingInput {
            model_id: delete_model,
            rate_card_id: delete_card,
            expected_binding: BindingExpectation::Unbound,
            allow_no_effective_version: true,
        },
    );
    let (delete, bind_during_delete) = tokio::join!(delete, bind_during_delete);
    assert_ne!(delete.is_ok(), bind_during_delete.is_ok());
    let card_exists = RateCardRepository::load(runtime.as_ref(), delete_card)
        .await
        .unwrap()
        .is_some();
    let saved_binding = binding(database, delete_model).await;
    assert_eq!(card_exists, saved_binding.is_some());
    if let Some(saved_binding) = saved_binding {
        assert_eq!(saved_binding.rate_card_id, delete_card);
    }
}

#[tokio::test]
async fn sqlite_lifecycle_covers_state_time_timeline_and_version_gaps() {
    let database = TestDatabase::new_sqlite_default("rate-card-lifecycle.sqlite").await;
    assert_primary_lifecycle(&database, 30_000).await;
}

#[tokio::test]
async fn sqlite_copy_is_consistent_and_physical_delete_is_restricted() {
    let database = TestDatabase::new_sqlite_default("rate-card-copy-delete.sqlite").await;
    assert_copy_and_delete(&database, 40_000).await;
}

#[tokio::test]
async fn sqlite_concurrent_card_updates_have_one_typed_conflict() {
    let database = TestDatabase::new_sqlite_default("rate-card-concurrent.sqlite").await;
    assert_concurrent_revision_conflict(&database, 50_000).await;
}

#[tokio::test]
async fn sqlite_model_rate_card_binding_atomic_contract() {
    let database = TestDatabase::new_sqlite_default("model-rate-card-binding-atomic.sqlite").await;
    assert_model_rate_card_binding_atomic_contract(&database, 90_000).await;
}

#[tokio::test]
async fn sqlite_rate_card_adversarial_interleavings_are_serializable() {
    let database =
        TestDatabase::new_sqlite_default("rate-card-adversarial-interleavings.sqlite").await;
    assert_adversarial_interleaving_contract(&database, 120_000).await;
}

#[tokio::test]
#[ignore = "requires the destructive dedicated R7.3 PostgreSQL 17 database"]
async fn postgres_lifecycle_matches_sqlite_contract() {
    let database_url = std::env::var(POSTGRES_URL_ENV).unwrap_or_else(|_| {
        panic!("{POSTGRES_URL_ENV} must point to the dedicated R7.3 PostgreSQL 17 database")
    });
    let version = TestDatabase::reset_dedicated_postgres17_schema(
        &database_url,
        POSTGRES_DATABASE,
        POSTGRES_USER,
    );
    assert!(version.starts_with("170"));
    let database = TestDatabase::new_postgres(&database_url).await;
    assert_primary_lifecycle(&database, 60_000).await;
    assert_copy_and_delete(&database, 70_000).await;
    assert_concurrent_revision_conflict(&database, 80_000).await;
    assert_model_rate_card_binding_atomic_contract(&database, 100_000).await;
    assert_adversarial_interleaving_contract(&database, 140_000).await;
}
