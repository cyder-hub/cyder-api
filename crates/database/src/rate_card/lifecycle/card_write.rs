use chrono::Utc;
use diesel::result::DatabaseErrorKind;

use super::*;
use crate::runtime::{DatabaseRuntime, DatabaseWorkload, db_execute as async_db_execute};

impl RateCardLifecycleRepository {
    pub async fn create_empty(
        database: &DatabaseRuntime,
        input: CreateEmptyRateCardInput,
    ) -> Result<RateCardWriteReceipt, RateCardLifecycleError> {
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        use diesel_async::AsyncConnection;
                        conn.transaction(async move |conn| {
                            let card = RateCardRow {
                                id: input.rate_card_id,
                                name: input.metadata.name().to_string(),
                                name_key: input.metadata.name_key().to_string(),
                                description: input.metadata.description().map(str::to_string),
                                model_kind: input.model_kind,
                                currency_code: input.currency.as_str().to_string(),
                                state: "ACTIVE".to_string(),
                                revision: 0,
                                created_at: input.created_at,
                                updated_at: input.created_at,
                            };
                            let draft = RateCardVersionRow {
                                id: input.draft_version_id,
                                rate_card_id: input.rate_card_id,
                                version_number: 1,
                                state: "DRAFT".to_string(),
                                revision: 0,
                                effective_from: None,
                                created_at: input.created_at,
                                updated_at: input.created_at,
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
                                        operation: "create card",
                                        reason: "card insert did not affect one row",
                                    });
                                }
                                Err(source) if is_unique_violation(&source) => {
                                    return Err(RateCardLifecycleError::NameConflict);
                                }
                                Err(source) => return Err(db_error("insert card", source)),
                            }
                            diesel_async::RunQueryDsl::execute(
                                diesel::insert_into(rate_card_version::table)
                                    .values(RateCardVersionRowDb::to_db(&draft)),
                                &mut *conn,
                            )
                            .await
                            .map_err(|source| db_error("insert initial draft", source))?;
                            Ok(receipt(
                                input.rate_card_id,
                                0,
                                Some(input.draft_version_id),
                                Some(0),
                                None,
                            ))
                        })
                        .await
                    })
                })
            })
            .await
    }

    pub async fn update_metadata(
        database: &DatabaseRuntime,
        rate_card_id: i64,
        expected_card_revision: Revision,
        metadata: ValidatedCardMetadata,
    ) -> Result<RateCardWriteReceipt, RateCardLifecycleError> {
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        use diesel_async::AsyncConnection;
                        conn.transaction(async move |conn| {
                            let new_revision = next_revision(expected_card_revision.get())?;
                            let now = Utc::now().timestamp_millis().max(0);
                            let result = diesel_async::RunQueryDsl::execute(
                                diesel::update(
                                    rate_card::table
                                        .filter(rate_card::dsl::id.eq(rate_card_id))
                                        .filter(
                                            rate_card::dsl::revision
                                                .eq(expected_card_revision.get()),
                                        )
                                        .filter(rate_card::dsl::state.eq("ACTIVE")),
                                )
                                .set((
                                    rate_card::dsl::name.eq(metadata.name()),
                                    rate_card::dsl::name_key.eq(metadata.name_key()),
                                    rate_card::dsl::description.eq(metadata.description()),
                                    rate_card::dsl::revision.eq(new_revision),
                                    rate_card::dsl::updated_at.eq(now),
                                )),
                                &mut *conn,
                            )
                            .await;
                            let affected = match result {
                                Ok(affected) => affected,
                                Err(source) if is_unique_violation(&source) => {
                                    return Err(RateCardLifecycleError::NameConflict);
                                }
                                Err(source) => {
                                    return Err(db_error("update card metadata", source));
                                }
                            };
                            if affected != 1 {
                                let card = load_card_async!(conn, rate_card_id);
                                if card.revision != expected_card_revision.get() {
                                    return Err(RateCardLifecycleError::RateCardRevisionConflict {
                                        target: RateCardRevisionTarget::Card(rate_card_id),
                                        expected: expected_card_revision.get(),
                                    });
                                }
                                return Err(RateCardLifecycleError::StateConflict {
                                    operation: "update metadata",
                                    reason: "card is archived",
                                });
                            }
                            Ok(receipt(rate_card_id, new_revision, None, None, None))
                        })
                        .await
                    })
                })
            })
            .await
    }

    pub async fn set_archived(
        database: &DatabaseRuntime,
        rate_card_id: i64,
        expected_card_revision: Revision,
        archived: bool,
    ) -> Result<RateCardWriteReceipt, RateCardLifecycleError> {
        let operation = if archived { "archive" } else { "restore" };
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        use diesel_async::AsyncConnection;
                        conn.transaction(async move |conn| {
                            let now = Utc::now().timestamp_millis().max(0);
                            let (card, new_revision) = claim_card_revision_async!(
                                conn,
                                rate_card_id,
                                expected_card_revision,
                                now,
                                operation
                            );
                            let expected_state = if archived { "ACTIVE" } else { "ARCHIVED" };
                            if card.state != expected_state {
                                return Err(RateCardLifecycleError::StateConflict {
                                    operation,
                                    reason: if archived {
                                        "card is already archived"
                                    } else {
                                        "card is already active"
                                    },
                                });
                            }
                            if archived {
                                let has_draft = diesel_async::RunQueryDsl::first::<i64>(
                                    rate_card_version::table
                                        .filter(
                                            rate_card_version::dsl::rate_card_id.eq(rate_card_id),
                                        )
                                        .filter(rate_card_version::dsl::state.eq("DRAFT"))
                                        .select(rate_card_version::dsl::id),
                                    &mut *conn,
                                )
                                .await
                                .optional()
                                .map_err(|source| db_error("check draft before archive", source))?
                                .is_some();
                                if has_draft {
                                    return Err(RateCardLifecycleError::StateConflict {
                                        operation,
                                        reason: "card still has a draft",
                                    });
                                }
                            }
                            let affected = diesel_async::RunQueryDsl::execute(
                                diesel::update(
                                    rate_card::table
                                        .filter(rate_card::dsl::id.eq(rate_card_id))
                                        .filter(rate_card::dsl::revision.eq(new_revision))
                                        .filter(rate_card::dsl::state.eq(expected_state)),
                                )
                                .set(rate_card::dsl::state.eq(
                                    encode_card_state(if archived {
                                        CardState::Archived
                                    } else {
                                        CardState::Active
                                    }),
                                )),
                                &mut *conn,
                            )
                            .await
                            .map_err(|source| db_error(operation, source))?;
                            if affected != 1 {
                                return Err(RateCardLifecycleError::StateConflict {
                                    operation,
                                    reason: "card state changed unexpectedly while locked",
                                });
                            }
                            Ok(receipt(rate_card_id, new_revision, None, None, None))
                        })
                        .await
                    })
                })
            })
            .await
    }

    pub async fn replace_draft(
        database: &DatabaseRuntime,
        rate_card_id: i64,
        expected_draft_revision: Revision,
        candidate: RateCardConfigCandidate,
    ) -> Result<RateCardWriteReceipt, RateCardLifecycleError> {
        let id_generator = std::sync::Arc::clone(database.id_generator());
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        use diesel_async::AsyncConnection;
                        conn.transaction(async move |conn| {
                            let card = lock_card_async!(
                                conn,
                                rate_card_id,
                                "lock card for draft replacement"
                            );
                            if card.state != "ACTIVE" {
                                return Err(RateCardLifecycleError::StateConflict {
                                    operation: "replace draft",
                                    reason: "card is archived",
                                });
                            }
                            let new_revision = next_revision(expected_draft_revision.get())?;
                            let now = Utc::now().timestamp_millis().max(0);
                            let affected = diesel_async::RunQueryDsl::execute(
                                diesel::update(
                                    rate_card_version::table
                                        .filter(
                                            rate_card_version::dsl::rate_card_id.eq(rate_card_id),
                                        )
                                        .filter(
                                            rate_card_version::dsl::revision
                                                .eq(expected_draft_revision.get()),
                                        )
                                        .filter(rate_card_version::dsl::state.eq("DRAFT")),
                                )
                                .set((
                                    rate_card_version::dsl::effective_from
                                        .eq(candidate.effective_from),
                                    rate_card_version::dsl::revision.eq(new_revision),
                                    rate_card_version::dsl::updated_at.eq(now),
                                )),
                                &mut *conn,
                            )
                            .await
                            .map_err(|source| db_error("condition draft replacement", source))?;
                            if affected != 1 {
                                let draft = load_draft_async!(conn, rate_card_id);
                                return Err(RateCardLifecycleError::RateCardRevisionConflict {
                                    target: RateCardRevisionTarget::Draft(draft.id),
                                    expected: expected_draft_revision.get(),
                                });
                            }
                            let draft = load_draft_async!(conn, rate_card_id);
                            let validated =
                                ValidatedDraftConfig::try_new(card.model_kind, candidate)?;
                            let candidate = validated.into_config();
                            diesel_async::RunQueryDsl::execute(
                                diesel::delete(
                                    rate_card_price_band::table
                                        .filter(rate_card_price_band::dsl::version_id.eq(draft.id)),
                                ),
                                &mut *conn,
                            )
                            .await
                            .map_err(|source| db_error("clear draft price bands", source))?;
                            diesel_async::RunQueryDsl::execute(
                                diesel::delete(
                                    rate_card_tou_window::table
                                        .filter(rate_card_tou_window::dsl::version_id.eq(draft.id)),
                                ),
                                &mut *conn,
                            )
                            .await
                            .map_err(|source| db_error("clear draft TOU windows", source))?;
                            insert_config_async!(conn, &id_generator, draft.id, &candidate, now);
                            Ok(receipt(
                                rate_card_id,
                                card.revision,
                                Some(draft.id),
                                Some(new_revision),
                                candidate.effective_from,
                            ))
                        })
                        .await
                    })
                })
            })
            .await
    }

    pub async fn create_draft_from_version(
        database: &DatabaseRuntime,
        rate_card_id: i64,
        source_version_id: i64,
        new_draft_version_id: i64,
        expected_card_revision: Revision,
    ) -> Result<RateCardWriteReceipt, RateCardLifecycleError> {
        let id_generator = std::sync::Arc::clone(database.id_generator());
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        use diesel_async::AsyncConnection;
                        conn.transaction(async move |conn| {
                            let now = Utc::now().timestamp_millis().max(0);
                            let (card, new_card_revision) = claim_card_revision_async!(
                                conn,
                                rate_card_id,
                                expected_card_revision,
                                now,
                                "condition draft creation"
                            );
                            if card.state != "ACTIVE" {
                                return Err(RateCardLifecycleError::StateConflict {
                                    operation: "create draft",
                                    reason: "card is archived",
                                });
                            }
                            let existing_draft = diesel_async::RunQueryDsl::first::<i64>(
                                rate_card_version::table
                                    .filter(rate_card_version::dsl::rate_card_id.eq(rate_card_id))
                                    .filter(rate_card_version::dsl::state.eq("DRAFT"))
                                    .select(rate_card_version::dsl::id),
                                &mut *conn,
                            )
                            .await
                            .optional()
                            .map_err(|source| db_error("check existing draft", source))?;
                            if existing_draft.is_some() {
                                return Err(RateCardLifecycleError::StateConflict {
                                    operation: "create draft",
                                    reason: "card already has a draft",
                                });
                            }
                            let source = load_version_async!(conn, source_version_id);
                            if source.rate_card_id != rate_card_id {
                                return Err(RateCardLifecycleError::NotFound(
                                    RateCardMissingTarget::Version(source_version_id),
                                ));
                            }
                            if !matches!(source.state.as_str(), "PUBLISHED" | "CANCELLED") {
                                return Err(RateCardLifecycleError::StateConflict {
                                    operation: "create draft",
                                    reason: "source version is not immutable history",
                                });
                            }
                            let config = load_config_async!(conn, source);
                            let config = ValidatedDraftConfig::try_new(card.model_kind, config)?
                                .into_config();
                            let max_version_number =
                                diesel_async::RunQueryDsl::first::<Option<i64>>(
                                    rate_card_version::table
                                        .filter(
                                            rate_card_version::dsl::rate_card_id.eq(rate_card_id),
                                        )
                                        .select(diesel::dsl::max(
                                            rate_card_version::dsl::version_number,
                                        )),
                                    &mut *conn,
                                )
                                .await
                                .map_err(|source| db_error("load maximum version number", source))?
                                .unwrap_or(0);
                            let revision_sequence = new_card_revision.checked_add(1).ok_or(
                                RateCardLifecycleError::StateConflict {
                                    operation: "create draft",
                                    reason: "version number exhausted",
                                },
                            )?;
                            let next_persisted = max_version_number.checked_add(1).ok_or(
                                RateCardLifecycleError::StateConflict {
                                    operation: "create draft",
                                    reason: "version number exhausted",
                                },
                            )?;
                            let version_number = revision_sequence.max(next_persisted);
                            let draft = RateCardVersionRow {
                                id: new_draft_version_id,
                                rate_card_id,
                                version_number,
                                state: "DRAFT".to_string(),
                                revision: 0,
                                effective_from: config.effective_from,
                                created_at: now,
                                updated_at: now,
                            };
                            let insert = diesel_async::RunQueryDsl::execute(
                                diesel::insert_into(rate_card_version::table)
                                    .values(RateCardVersionRowDb::to_db(&draft)),
                                &mut *conn,
                            )
                            .await;
                            match insert {
                                Ok(1) => {}
                                Ok(_) => {
                                    return Err(RateCardLifecycleError::StateConflict {
                                        operation: "create draft",
                                        reason: "draft insert did not affect one row",
                                    });
                                }
                                Err(source) if is_unique_violation(&source) => {
                                    return Err(RateCardLifecycleError::StateConflict {
                                        operation: "create draft",
                                        reason: "card already has a draft or version number",
                                    });
                                }
                                Err(source) => {
                                    return Err(db_error("insert draft", source));
                                }
                            }
                            insert_config_async!(
                                conn,
                                &id_generator,
                                new_draft_version_id,
                                &config,
                                now
                            );
                            Ok(receipt(
                                rate_card_id,
                                new_card_revision,
                                Some(new_draft_version_id),
                                Some(0),
                                config.effective_from,
                            ))
                        })
                        .await
                    })
                })
            })
            .await
    }

    pub async fn discard_draft(
        database: &DatabaseRuntime,
        rate_card_id: i64,
        expected_card_revision: Revision,
        expected_draft_revision: Revision,
    ) -> Result<RateCardWriteReceipt, RateCardLifecycleError> {
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        use diesel_async::AsyncConnection;
                        conn.transaction(async move |conn| {
                            let now = Utc::now().timestamp_millis().max(0);
                            let (card, new_card_revision) = claim_card_revision_async!(
                                conn,
                                rate_card_id,
                                expected_card_revision,
                                now,
                                "condition draft discard"
                            );
                            if card.state != "ACTIVE" {
                                return Err(RateCardLifecycleError::StateConflict {
                                    operation: "discard draft",
                                    reason: "card is archived",
                                });
                            }
                            let draft = load_draft_async!(conn, rate_card_id);
                            ensure_draft_revision(&draft, expected_draft_revision)?;
                            let deleted = diesel_async::RunQueryDsl::execute(
                                diesel::delete(
                                    rate_card_version::table
                                        .filter(rate_card_version::dsl::id.eq(draft.id))
                                        .filter(rate_card_version::dsl::revision.eq(draft.revision))
                                        .filter(rate_card_version::dsl::state.eq("DRAFT")),
                                ),
                                &mut *conn,
                            )
                            .await
                            .map_err(|source| db_error("delete draft", source))?;
                            if deleted != 1 {
                                return Err(RateCardLifecycleError::RateCardRevisionConflict {
                                    target: RateCardRevisionTarget::Draft(draft.id),
                                    expected: draft.revision,
                                });
                            }
                            Ok(receipt(
                                rate_card_id,
                                new_card_revision,
                                Some(draft.id),
                                None,
                                None,
                            ))
                        })
                        .await
                    })
                })
            })
            .await
    }

    pub async fn publish_draft(
        database: &DatabaseRuntime,
        rate_card_id: i64,
        expected_card_revision: Revision,
        expected_draft_revision: Revision,
    ) -> Result<RateCardWriteReceipt, RateCardLifecycleError> {
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        use diesel_async::AsyncConnection;
                        conn.transaction(async move |conn| {
                            let now = Utc::now().timestamp_millis().max(0);
                            let (card, new_card_revision) = claim_card_revision_async!(
                                conn,
                                rate_card_id,
                                expected_card_revision,
                                now,
                                "condition draft publish"
                            );
                            if card.state != "ACTIVE" {
                                return Err(RateCardLifecycleError::StateConflict {
                                    operation: "publish draft",
                                    reason: "card is archived",
                                });
                            }
                            let draft = load_draft_async!(conn, rate_card_id);
                            ensure_draft_revision(&draft, expected_draft_revision)?;
                            let mut config = load_config_async!(conn, draft);
                            let effective_from = match config.effective_from {
                                None => now,
                                Some(effective_from) if effective_from > now => effective_from,
                                Some(_) => {
                                    return Err(RateCardLifecycleError::StateConflict {
                                        operation: "publish draft",
                                        reason: "explicit effective time is not in the future",
                                    });
                                }
                            };
                            config.effective_from = Some(effective_from);
                            ValidatedPublishedConfig::try_new(card.model_kind, config)?;
                            let duplicate = diesel_async::RunQueryDsl::first::<i64>(
                                rate_card_version::table
                                    .filter(rate_card_version::dsl::rate_card_id.eq(rate_card_id))
                                    .filter(rate_card_version::dsl::state.eq("PUBLISHED"))
                                    .filter(
                                        rate_card_version::dsl::effective_from.eq(effective_from),
                                    )
                                    .select(rate_card_version::dsl::id),
                                &mut *conn,
                            )
                            .await
                            .optional()
                            .map_err(|source| db_error("check effective time", source))?;
                            if duplicate.is_some() {
                                return Err(RateCardLifecycleError::TimelineConflict);
                            }
                            let new_version_revision = next_revision(draft.revision)?;
                            let result = diesel_async::RunQueryDsl::execute(
                                diesel::update(
                                    rate_card_version::table
                                        .filter(rate_card_version::dsl::id.eq(draft.id))
                                        .filter(rate_card_version::dsl::revision.eq(draft.revision))
                                        .filter(rate_card_version::dsl::state.eq("DRAFT")),
                                )
                                .set((
                                    rate_card_version::dsl::state.eq("PUBLISHED"),
                                    rate_card_version::dsl::revision.eq(new_version_revision),
                                    rate_card_version::dsl::effective_from.eq(effective_from),
                                    rate_card_version::dsl::updated_at.eq(now),
                                )),
                                &mut *conn,
                            )
                            .await;
                            let affected = match result {
                                Ok(affected) => affected,
                                Err(source) if is_unique_violation(&source) => {
                                    return Err(RateCardLifecycleError::TimelineConflict);
                                }
                                Err(source) => {
                                    return Err(db_error("publish draft", source));
                                }
                            };
                            if affected != 1 {
                                return Err(RateCardLifecycleError::RateCardRevisionConflict {
                                    target: RateCardRevisionTarget::Draft(draft.id),
                                    expected: draft.revision,
                                });
                            }
                            Ok(receipt(
                                rate_card_id,
                                new_card_revision,
                                Some(draft.id),
                                Some(new_version_revision),
                                Some(effective_from),
                            ))
                        })
                        .await
                    })
                })
            })
            .await
    }

    pub async fn cancel_future_version(
        database: &DatabaseRuntime,
        rate_card_id: i64,
        version_id: i64,
        expected_card_revision: Revision,
    ) -> Result<RateCardWriteReceipt, RateCardLifecycleError> {
        Self::cancel_future_version_at(
            database,
            rate_card_id,
            version_id,
            expected_card_revision,
            Utc::now().timestamp_millis().max(0),
        )
        .await
    }

    pub(super) async fn cancel_future_version_at(
        database: &DatabaseRuntime,
        rate_card_id: i64,
        version_id: i64,
        expected_card_revision: Revision,
        now: i64,
    ) -> Result<RateCardWriteReceipt, RateCardLifecycleError> {
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        use diesel_async::AsyncConnection;
                        conn.transaction(async move |conn| {
                            let (_card, new_card_revision) = claim_card_revision_async!(
                                conn,
                                rate_card_id,
                                expected_card_revision,
                                now,
                                "condition version cancel"
                            );
                            let version = load_version_async!(conn, version_id);
                            if version.rate_card_id != rate_card_id {
                                return Err(RateCardLifecycleError::NotFound(
                                    RateCardMissingTarget::Version(version_id),
                                ));
                            }
                            if version.state != "PUBLISHED" {
                                return Err(RateCardLifecycleError::StateConflict {
                                    operation: "cancel version",
                                    reason: "version is not published",
                                });
                            }
                            if !version.effective_from.is_some_and(|at| at > now) {
                                return Err(RateCardLifecycleError::StateConflict {
                                    operation: "cancel version",
                                    reason: "version is already effective",
                                });
                            }
                            let new_version_revision = next_revision(version.revision)?;
                            let affected = diesel_async::RunQueryDsl::execute(
                                diesel::update(
                                    rate_card_version::table
                                        .filter(rate_card_version::dsl::id.eq(version_id))
                                        .filter(
                                            rate_card_version::dsl::revision.eq(version.revision),
                                        )
                                        .filter(rate_card_version::dsl::state.eq("PUBLISHED"))
                                        .filter(rate_card_version::dsl::effective_from.gt(now)),
                                )
                                .set((
                                    rate_card_version::dsl::state.eq("CANCELLED"),
                                    rate_card_version::dsl::revision.eq(new_version_revision),
                                    rate_card_version::dsl::updated_at.eq(now),
                                )),
                                &mut *conn,
                            )
                            .await
                            .map_err(|source| db_error("cancel future version", source))?;
                            if affected != 1 {
                                return Err(RateCardLifecycleError::StateConflict {
                                    operation: "cancel version",
                                    reason: "version became effective or changed concurrently",
                                });
                            }
                            Ok(receipt(
                                rate_card_id,
                                new_card_revision,
                                Some(version_id),
                                Some(new_version_revision),
                                version.effective_from,
                            ))
                        })
                        .await
                    })
                })
            })
            .await
    }

    pub async fn copy_version_to_new_card(
        database: &DatabaseRuntime,
        input: CopyRateCardInput,
    ) -> Result<RateCardWriteReceipt, RateCardLifecycleError> {
        let id_generator = std::sync::Arc::clone(database.id_generator());
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        use diesel_async::AsyncConnection;
                        conn.transaction(async move |conn| {
                            if let Some(expected) = input.expected_source_draft_revision {
                                let locked = diesel_async::RunQueryDsl::execute(
                                    diesel::update(
                                        rate_card_version::table
                                            .filter(
                                                rate_card_version::dsl::id
                                                    .eq(input.source_version_id),
                                            )
                                            .filter(
                                                rate_card_version::dsl::revision.eq(expected.get()),
                                            )
                                            .filter(rate_card_version::dsl::state.eq("DRAFT")),
                                    )
                                    .set(rate_card_version::dsl::revision.eq(expected.get())),
                                    &mut *conn,
                                )
                                .await
                                .map_err(|source| db_error("lock source draft", source))?;
                                if locked != 1 {
                                    let source =
                                        load_version_async!(conn, input.source_version_id);
                                    if source.state == "DRAFT" {
                                        return Err(
                                            RateCardLifecycleError::RateCardRevisionConflict {
                                                target: RateCardRevisionTarget::Draft(source.id),
                                                expected: expected.get(),
                                            },
                                        );
                                    }
                                    return Err(RateCardLifecycleError::StateConflict {
                                        operation: "copy version",
                                        reason: "immutable source does not accept a draft revision",
                                    });
                                }
                            }
                            let source_version =
                                load_version_async!(conn, input.source_version_id);
                            let source_card =
                                load_card_async!(conn, source_version.rate_card_id);
                            match source_version.state.as_str() {
                                "DRAFT" => {
                                    input.expected_source_draft_revision.ok_or(
                                        RateCardLifecycleError::StateConflict {
                                            operation: "copy version",
                                            reason: "source draft revision is required",
                                        },
                                    )?;
                                }
                                "PUBLISHED" | "CANCELLED" => {
                                    if input.expected_source_draft_revision.is_some() {
                                        return Err(RateCardLifecycleError::StateConflict {
                                            operation: "copy version",
                                            reason: "immutable source does not accept a draft revision",
                                        });
                                    }
                                }
                                _ => {
                                    return Err(RateCardLifecycleError::StateConflict {
                                        operation: "copy version",
                                        reason: "source version state is invalid",
                                    });
                                }
                            }
                            let mut config = load_config_async!(conn, source_version);
                            config.effective_from = None;
                            let config = ValidatedDraftConfig::try_new(
                                source_card.model_kind,
                                config,
                            )?
                            .into_config();
                            let now = Utc::now().timestamp_millis().max(0);
                            let card = RateCardRow {
                                id: input.target_rate_card_id,
                                name: input.metadata.name().to_string(),
                                name_key: input.metadata.name_key().to_string(),
                                description: input.metadata.description().map(str::to_string),
                                model_kind: source_card.model_kind,
                                currency_code: source_card.currency_code,
                                state: "ACTIVE".to_string(),
                                revision: 0,
                                created_at: now,
                                updated_at: now,
                            };
                            let draft = RateCardVersionRow {
                                id: input.target_draft_version_id,
                                rate_card_id: input.target_rate_card_id,
                                version_number: 1,
                                state: "DRAFT".to_string(),
                                revision: 0,
                                effective_from: None,
                                created_at: now,
                                updated_at: now,
                            };
                            let insert = diesel_async::RunQueryDsl::execute(
                                diesel::insert_into(rate_card::table)
                                    .values(RateCardRowDb::to_db(&card)),
                                &mut *conn,
                            )
                            .await;
                            match insert {
                                Ok(1) => {}
                                Ok(_) => {
                                    return Err(RateCardLifecycleError::StateConflict {
                                        operation: "copy version",
                                        reason: "target card insert did not affect one row",
                                    });
                                }
                                Err(source) if is_unique_violation(&source) => {
                                    return Err(RateCardLifecycleError::NameConflict);
                                }
                                Err(source) => {
                                    return Err(db_error("insert copied card", source));
                                }
                            }
                            diesel_async::RunQueryDsl::execute(
                                diesel::insert_into(rate_card_version::table)
                                    .values(RateCardVersionRowDb::to_db(&draft)),
                                &mut *conn,
                            )
                            .await
                            .map_err(|source| db_error("insert copied draft", source))?;
                            insert_config_async!(
                                conn,
                                &id_generator,
                                input.target_draft_version_id,
                                &config,
                                now
                            );
                            Ok(receipt(
                                input.target_rate_card_id,
                                0,
                                Some(input.target_draft_version_id),
                                Some(0),
                                None,
                            ))
                        })
                        .await
                    })
                })
            })
            .await
    }

    pub async fn delete_never_published_card(
        database: &DatabaseRuntime,
        rate_card_id: i64,
        expected_card_revision: Revision,
    ) -> Result<RateCardWriteReceipt, RateCardLifecycleError> {
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        use diesel_async::AsyncConnection;
                        conn.transaction(async move |conn| {
                            let card = lock_card_revision_async!(
                                conn,
                                rate_card_id,
                                expected_card_revision,
                                "lock card for delete"
                            );
                            let history_count = diesel_async::RunQueryDsl::get_result::<i64>(
                                rate_card_version::table
                                    .filter(rate_card_version::dsl::rate_card_id.eq(rate_card_id))
                                    .filter(rate_card_version::dsl::state.ne("DRAFT"))
                                    .count(),
                                &mut *conn,
                            )
                            .await
                            .map_err(|source| db_error("check card history", source))?;
                            if history_count != 0 {
                                return Err(RateCardLifecycleError::StateConflict {
                                    operation: "delete card",
                                    reason: "card has published or cancelled history",
                                });
                            }
                            let binding_count = diesel_async::RunQueryDsl::get_result::<i64>(
                                model_rate_card_binding::table
                                    .filter(
                                        model_rate_card_binding::dsl::rate_card_id.eq(rate_card_id),
                                    )
                                    .count(),
                                &mut *conn,
                            )
                            .await
                            .map_err(|source| db_error("check card bindings", source))?;
                            if binding_count != 0 {
                                return Err(RateCardLifecycleError::StateConflict {
                                    operation: "delete card",
                                    reason: "card is bound to a model",
                                });
                            }
                            let deleted = diesel_async::RunQueryDsl::execute(
                                diesel::delete(
                                    rate_card::table
                                        .filter(rate_card::dsl::id.eq(rate_card_id))
                                        .filter(
                                            rate_card::dsl::revision
                                                .eq(expected_card_revision.get()),
                                        ),
                                ),
                                &mut *conn,
                            )
                            .await;
                            let deleted = match deleted {
                                Ok(deleted) => deleted,
                                Err(diesel::result::Error::DatabaseError(
                                    DatabaseErrorKind::ForeignKeyViolation,
                                    _,
                                )) => {
                                    return Err(RateCardLifecycleError::StateConflict {
                                        operation: "delete card",
                                        reason: "card acquired a dependent record concurrently",
                                    });
                                }
                                Err(source) => return Err(db_error("delete card", source)),
                            };
                            if deleted != 1 {
                                return Err(RateCardLifecycleError::RateCardRevisionConflict {
                                    target: RateCardRevisionTarget::Card(rate_card_id),
                                    expected: expected_card_revision.get(),
                                });
                            }
                            Ok(receipt(rate_card_id, card.revision, None, None, None))
                        })
                        .await
                    })
                })
            })
            .await
    }
}
