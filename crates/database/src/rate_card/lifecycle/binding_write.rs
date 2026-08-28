use chrono::Utc;

use super::*;
use crate::runtime::{DatabaseRuntime, DatabaseWorkload, db_execute as async_db_execute};

impl RateCardLifecycleRepository {
    pub async fn set_model_binding(
        database: &DatabaseRuntime,
        input: SetModelRateCardBindingInput,
    ) -> Result<ModelRateCardBindingWriteReceipt, RateCardLifecycleError> {
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        use diesel_async::AsyncConnection;
                        conn.transaction(async move |conn| {
                            let now = Utc::now().timestamp_millis().max(0);
                            lock_model_binding_owner_async!(conn, input.model_id);
                            let model_kind = load_model_kind_async!(conn, input.model_id);
                            let current = load_binding_async!(conn, input.model_id);
                            ensure_binding_expectation(
                                input.model_id,
                                current.as_ref(),
                                input.expected_binding,
                            )?;
                            let card = lock_card_async!(
                                conn,
                                input.rate_card_id,
                                "lock Rate Card for binding"
                            );
                            if card.state != "ACTIVE" {
                                return Err(RateCardLifecycleError::StateConflict {
                                    operation: "bind Model",
                                    reason: "Rate Card is archived",
                                });
                            }
                            if card.model_kind != model_kind {
                                return Err(RateCardLifecycleError::ModelKindMismatch {
                                    model_id: input.model_id,
                                    rate_card_id: input.rate_card_id,
                                });
                            }
                            let no_effective_version = ensure_current_version_async!(
                                conn,
                                input.rate_card_id,
                                now,
                                input.allow_no_effective_version
                            );
                            let (previous_rate_card_id, binding_revision, binding_changed) =
                                write_binding_async!(
                                    conn,
                                    input.model_id,
                                    input.rate_card_id,
                                    current,
                                    input.expected_binding,
                                    now
                                );
                            Ok(ModelRateCardBindingWriteReceipt {
                                model_id: input.model_id,
                                previous_rate_card_id,
                                rate_card_id: Some(input.rate_card_id),
                                binding_revision,
                                binding_changed,
                                no_effective_version_warning: no_effective_version,
                                card_receipt: None,
                            })
                        })
                        .await
                    })
                })
            })
            .await
    }

    pub async fn unbind_model(
        database: &DatabaseRuntime,
        input: UnbindModelRateCardInput,
    ) -> Result<ModelRateCardBindingWriteReceipt, RateCardLifecycleError> {
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        use diesel_async::AsyncConnection;
                        conn.transaction(async move |conn| {
                            lock_model_binding_owner_async!(conn, input.model_id);
                            let _ = load_model_kind_async!(conn, input.model_id);
                            let current = load_binding_async!(conn, input.model_id);
                            ensure_binding_expectation(
                                input.model_id,
                                current.as_ref(),
                                input.expected_binding,
                            )?;
                            let previous_rate_card_id =
                                current.as_ref().map(|(_, card_id, _)| *card_id);
                            let binding_changed = if let Some((_, _, current_revision)) = current {
                                let deleted = diesel_async::RunQueryDsl::execute(
                                    diesel::delete(
                                        model_rate_card_binding::table
                                            .filter(
                                                model_rate_card_binding::dsl::model_id
                                                    .eq(input.model_id),
                                            )
                                            .filter(
                                                model_rate_card_binding::dsl::revision
                                                    .eq(current_revision),
                                            ),
                                    ),
                                    &mut *conn,
                                )
                                .await
                                .map_err(|source| db_error("unbind Model", source))?;
                                if deleted != 1 {
                                    return Err(RateCardLifecycleError::BindingConflict {
                                        model_id: input.model_id,
                                        expected: input.expected_binding,
                                    });
                                }
                                true
                            } else {
                                false
                            };
                            Ok(ModelRateCardBindingWriteReceipt {
                                model_id: input.model_id,
                                previous_rate_card_id,
                                rate_card_id: None,
                                binding_revision: None,
                                binding_changed,
                                no_effective_version_warning: false,
                                card_receipt: None,
                            })
                        })
                        .await
                    })
                })
            })
            .await
    }

    pub async fn quick_create_published_and_bind(
        database: &DatabaseRuntime,
        input: QuickCreatePublishedRateCardAndBindInput,
    ) -> Result<ModelRateCardBindingWriteReceipt, RateCardLifecycleError> {
        let id_generator = std::sync::Arc::clone(database.id_generator());
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        use diesel_async::AsyncConnection;
                        conn.transaction(async move |conn| {
                            let now = Utc::now().timestamp_millis().max(0);
                            lock_model_binding_owner_async!(conn, input.model_id);
                            let model_kind = load_model_kind_async!(conn, input.model_id);
                            if model_kind != cyder_domain::enums::ModelKind::Chat {
                                return Err(RateCardLifecycleError::StateConflict {
                                    operation: "quick create and bind",
                                    reason: "quick create only supports CHAT Models",
                                });
                            }
                            let current = load_binding_async!(conn, input.model_id);
                            ensure_binding_expectation(
                                input.model_id,
                                current.as_ref(),
                                input.expected_binding,
                            )?;
                            let mut config = input.config;
                            config.effective_from = Some(now);
                            let config =
                                ValidatedPublishedConfig::try_new(model_kind, config)?.into_config();
                            let card = RateCardRow {
                                id: input.rate_card_id,
                                name: input.metadata.name().to_string(),
                                name_key: input.metadata.name_key().to_string(),
                                description: input.metadata.description().map(str::to_string),
                                model_kind,
                                currency_code: input.currency.as_str().to_string(),
                                state: "ACTIVE".to_string(),
                                revision: 1,
                                created_at: now,
                                updated_at: now,
                            };
                            let version = RateCardVersionRow {
                                id: input.version_id,
                                rate_card_id: input.rate_card_id,
                                version_number: 1,
                                state: "PUBLISHED".to_string(),
                                revision: 1,
                                effective_from: Some(now),
                                created_at: now,
                                updated_at: now,
                            };
                            let inserted = diesel_async::RunQueryDsl::execute(
                                diesel::insert_into(rate_card::table)
                                    .values(RateCardRowDb::to_db(&card)),
                                &mut *conn,
                            )
                            .await;
                            match inserted {
                                Ok(1) => {}
                                Ok(_) => {
                                    return Err(RateCardLifecycleError::StateConflict {
                                        operation: "quick create and bind",
                                        reason: "card insert did not affect one row",
                                    });
                                }
                                Err(source) if is_unique_violation(&source) => {
                                    return Err(RateCardLifecycleError::NameConflict);
                                }
                                Err(source) => {
                                    return Err(db_error("insert quick Rate Card", source));
                                }
                            }
                            diesel_async::RunQueryDsl::execute(
                                diesel::insert_into(rate_card_version::table)
                                    .values(RateCardVersionRowDb::to_db(&version)),
                                &mut *conn,
                            )
                            .await
                            .map_err(|source| db_error("insert quick Published Version", source))?;
                            insert_config_async!(
                                conn,
                                &id_generator,
                                input.version_id,
                                &config,
                                now
                            );
                            let (previous_rate_card_id, binding_revision, binding_changed) =
                                write_binding_async!(
                                    conn,
                                    input.model_id,
                                    input.rate_card_id,
                                    current,
                                    input.expected_binding,
                                    now
                                );
                            Ok(ModelRateCardBindingWriteReceipt {
                                model_id: input.model_id,
                                previous_rate_card_id,
                                rate_card_id: Some(input.rate_card_id),
                                binding_revision,
                                binding_changed,
                                no_effective_version_warning: false,
                                card_receipt: Some(receipt(
                                    input.rate_card_id,
                                    1,
                                    Some(input.version_id),
                                    Some(1),
                                    Some(now),
                                )),
                            })
                        })
                        .await
                    })
                })
            })
            .await
    }

    pub async fn publish_draft_and_bind(
        database: &DatabaseRuntime,
        input: PublishDraftAndBindInput,
    ) -> Result<ModelRateCardBindingWriteReceipt, RateCardLifecycleError> {
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        use diesel_async::AsyncConnection;
                        conn.transaction(async move |conn| {
                            let now = Utc::now().timestamp_millis().max(0);
                            lock_model_binding_owner_async!(conn, input.model_id);
                            let model_kind = load_model_kind_async!(conn, input.model_id);
                            let current = load_binding_async!(conn, input.model_id);
                            ensure_binding_expectation(
                                input.model_id,
                                current.as_ref(),
                                input.expected_binding,
                            )?;
                            let (card, new_card_revision) = claim_card_revision_async!(
                                conn,
                                input.rate_card_id,
                                input.expected_card_revision,
                                now,
                                "condition atomic publish and bind"
                            );
                            if card.state != "ACTIVE" {
                                return Err(RateCardLifecycleError::StateConflict {
                                    operation: "publish and bind",
                                    reason: "Rate Card is archived",
                                });
                            }
                            if card.model_kind != model_kind {
                                return Err(RateCardLifecycleError::ModelKindMismatch {
                                    model_id: input.model_id,
                                    rate_card_id: input.rate_card_id,
                                });
                            }
                            let draft = load_draft_async!(conn, input.rate_card_id);
                            ensure_draft_revision(&draft, input.expected_draft_revision)?;
                            let mut config = load_config_async!(conn, draft);
                            config.effective_from = Some(now);
                            ValidatedPublishedConfig::try_new(card.model_kind, config)?;
                            let new_version_revision = next_revision(draft.revision)?;
                            let updated = diesel_async::RunQueryDsl::execute(
                                diesel::update(
                                    rate_card_version::table
                                        .filter(rate_card_version::dsl::id.eq(draft.id))
                                        .filter(
                                            rate_card_version::dsl::revision.eq(draft.revision),
                                        )
                                        .filter(rate_card_version::dsl::state.eq("DRAFT")),
                                )
                                .set((
                                    rate_card_version::dsl::state.eq("PUBLISHED"),
                                    rate_card_version::dsl::revision.eq(new_version_revision),
                                    rate_card_version::dsl::effective_from.eq(now),
                                    rate_card_version::dsl::updated_at.eq(now),
                                )),
                                &mut *conn,
                            )
                            .await;
                            let updated = match updated {
                                Ok(updated) => updated,
                                Err(source) if is_unique_violation(&source) => {
                                    return Err(RateCardLifecycleError::TimelineConflict);
                                }
                                Err(source) => {
                                    return Err(db_error("publish Draft for binding", source));
                                }
                            };
                            if updated != 1 {
                                return Err(RateCardLifecycleError::RateCardRevisionConflict {
                                    target: RateCardRevisionTarget::Draft(draft.id),
                                    expected: draft.revision,
                                });
                            }
                            let (previous_rate_card_id, binding_revision, binding_changed) =
                                write_binding_async!(
                                    conn,
                                    input.model_id,
                                    input.rate_card_id,
                                    current,
                                    input.expected_binding,
                                    now
                                );
                            Ok(ModelRateCardBindingWriteReceipt {
                                model_id: input.model_id,
                                previous_rate_card_id,
                                rate_card_id: Some(input.rate_card_id),
                                binding_revision,
                                binding_changed,
                                no_effective_version_warning: false,
                                card_receipt: Some(receipt(
                                    input.rate_card_id,
                                    new_card_revision,
                                    Some(draft.id),
                                    Some(new_version_revision),
                                    Some(now),
                                )),
                            })
                        })
                        .await
                    })
                })
            })
            .await
    }
}
