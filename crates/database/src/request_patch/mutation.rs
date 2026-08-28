use super::*;

impl RequestPatchVariantRepository {
    pub async fn create(
        database: &DatabaseRuntime,
        input: &RequestPatchVariantInput,
    ) -> DbResult<RequestPatchVariantAggregate> {
        let input = input.clone();
        let id_generator = std::sync::Arc::clone(database.id_generator());
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        use diesel_async::AsyncConnection;
                        conn.transaction(async move |conn| {
                            validate_owner_async!(conn, input.source_id, input.model_id)?;
                            let variant_id = id_generator.generate_id();
                            let (suffix, normalized_rules) = normalize_variant_input(&input)?;
                            validate_model_suffix_inheritance_async!(
                                conn,
                                input,
                                &suffix,
                                &normalized_rules
                            )?;
                            let candidate = RequestPatchVariant {
                                id: variant_id,
                                source_id: input.source_id,
                                model_id: input.model_id,
                                suffix: suffix.clone(),
                                enabled: input.enabled,
                                expose_in_models: input.expose_in_models,
                                deleted_at: None,
                                created_at: 0,
                                updated_at: 0,
                            };
                            let existing =
                                load_existing_variants_async!(conn, input.source_id, None::<i64>)?;
                            validate_cross_layer_conflicts(
                                &candidate,
                                &normalized_rules,
                                &existing,
                            )?;
                            if candidate.model_id.is_none() {
                                let mut post_state = existing.clone();
                                post_state.push(candidate_snapshot(&candidate, &normalized_rules));
                                validate_source_post_state_async!(
                                    conn,
                                    input.source_id,
                                    &post_state,
                                    false
                                )?;
                            }
                            let now = Utc::now().timestamp_millis();
                            let new_variant = NewRequestPatchVariant {
                                id: variant_id,
                                source_id: input.source_id,
                                model_id: input.model_id,
                                suffix,
                                enabled: input.enabled,
                                expose_in_models: input.expose_in_models,
                                created_at: now,
                                updated_at: now,
                            };
                            let query = diesel::insert_into(request_patch_variant::table)
                                .values(NewRequestPatchVariantDb::to_db(&new_variant));
                            diesel_async::RunQueryDsl::execute(query, &mut *conn)
                                .await
                                .map_err(|error| {
                                    map_write_error("failed to create request patch Variant", error)
                                })?;
                            for row in build_insert_rules(
                                &id_generator,
                                variant_id,
                                &normalized_rules,
                                now,
                            ) {
                                let query = diesel::insert_into(request_patch_rule::table)
                                    .values(NewRequestPatchRuleDb::to_db(&row));
                                diesel_async::RunQueryDsl::execute(query, &mut *conn)
                                    .await
                                    .map_err(|error| {
                                        map_write_error(
                                            "failed to create request patch Rules",
                                            error,
                                        )
                                    })?;
                            }
                            let snapshot = load_variant_snapshot_async!(conn, variant_id, false)?;
                            Ok(RequestPatchVariantAggregate {
                                variant: snapshot.variant,
                                rules: snapshot.rules,
                            })
                        })
                        .await
                    })
                })
            })
            .await
    }
    pub async fn replace(
        database: &DatabaseRuntime,
        variant_id: i64,
        input: &RequestPatchVariantInput,
    ) -> DbResult<RequestPatchVariantAggregate> {
        let input = input.clone();
        let id_generator = std::sync::Arc::clone(database.id_generator());
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        use diesel_async::AsyncConnection;
                        conn.transaction(async move |conn| {
                            let query = request_patch_variant::table
                                .filter(request_patch_variant::dsl::id.eq(variant_id))
                                .filter(request_patch_variant::dsl::deleted_at.is_null())
                                .select(RequestPatchVariantDb::as_select());
                            let current =
                                diesel_async::RunQueryDsl::first::<RequestPatchVariantDb>(
                                    query, &mut *conn,
                                )
                                .await
                                .map(RequestPatchVariantDb::from_db)
                                .map_err(|error| match error {
                                    diesel::result::Error::NotFound => {
                                        PersistenceError::NotFound(Some(format!(
                                            "request patch Variant {variant_id} not found"
                                        )))
                                    }
                                    other => database_error(
                                        "failed to load request patch Variant",
                                        other,
                                    ),
                                })?;
                            if current.source_id != input.source_id
                                || current.model_id != input.model_id
                            {
                                return Err(PersistenceError::ParamInvalid(Some(
                                    "request patch Variant owner cannot change".to_string(),
                                )));
                            }
                            validate_owner_async!(conn, input.source_id, input.model_id)?;
                            let (suffix, normalized_rules) =
                                normalize_variant_input_for_replace(&input)?;
                            validate_model_suffix_inheritance_async!(
                                conn,
                                input,
                                &suffix,
                                &normalized_rules
                            )?;
                            let candidate = RequestPatchVariant {
                                id: variant_id,
                                source_id: input.source_id,
                                model_id: input.model_id,
                                suffix: suffix.clone(),
                                enabled: input.enabled,
                                expose_in_models: input.expose_in_models,
                                deleted_at: None,
                                created_at: current.created_at,
                                updated_at: 0,
                            };
                            let existing = load_existing_variants_async!(
                                conn,
                                input.source_id,
                                Some(variant_id)
                            )?;
                            validate_cross_layer_conflicts(
                                &candidate,
                                &normalized_rules,
                                &existing,
                            )?;
                            let deletes_empty_base =
                                suffix.is_none() && normalized_rules.is_empty();
                            if candidate.model_id.is_none() {
                                let mut post_state = existing.clone();
                                if !deletes_empty_base {
                                    post_state
                                        .push(candidate_snapshot(&candidate, &normalized_rules));
                                }
                                validate_source_post_state_async!(
                                    conn,
                                    input.source_id,
                                    &post_state,
                                    false
                                )?;
                            }
                            let now = Utc::now().timestamp_millis();
                            if deletes_empty_base {
                                let query =
                                    diesel::update(request_patch_variant::table.find(variant_id))
                                        .set((
                                            request_patch_variant::dsl::deleted_at.eq(Some(now)),
                                            request_patch_variant::dsl::enabled.eq(false),
                                            request_patch_variant::dsl::expose_in_models.eq(false),
                                            request_patch_variant::dsl::updated_at.eq(now),
                                        ));
                                diesel_async::RunQueryDsl::execute(query, &mut *conn)
                                    .await
                                    .map_err(|error| {
                                        database_error("failed to delete empty base Variant", error)
                                    })?;
                                let query = diesel::update(
                                    request_patch_rule::table
                                        .filter(request_patch_rule::dsl::variant_id.eq(variant_id))
                                        .filter(request_patch_rule::dsl::deleted_at.is_null()),
                                )
                                .set(request_patch_rule::dsl::deleted_at.eq(Some(now)));
                                diesel_async::RunQueryDsl::execute(query, &mut *conn)
                                    .await
                                    .map_err(|error| {
                                        database_error(
                                            "failed to retire empty base Variant Rules",
                                            error,
                                        )
                                    })?;
                                let snapshot =
                                    load_variant_snapshot_async!(conn, variant_id, true)?;
                                return Ok(RequestPatchVariantAggregate {
                                    variant: snapshot.variant,
                                    rules: snapshot.rules,
                                });
                            }
                            let query = diesel::update(
                                request_patch_variant::table.find(variant_id),
                            )
                            .set((
                                request_patch_variant::dsl::suffix.eq(suffix),
                                request_patch_variant::dsl::enabled.eq(input.enabled),
                                request_patch_variant::dsl::expose_in_models
                                    .eq(input.expose_in_models),
                                request_patch_variant::dsl::updated_at.eq(now),
                            ));
                            diesel_async::RunQueryDsl::execute(query, &mut *conn)
                                .await
                                .map_err(|error| {
                                    map_write_error(
                                        "failed to replace request patch Variant",
                                        error,
                                    )
                                })?;
                            let query = diesel::update(
                                request_patch_rule::table
                                    .filter(request_patch_rule::dsl::variant_id.eq(variant_id))
                                    .filter(request_patch_rule::dsl::deleted_at.is_null()),
                            )
                            .set(request_patch_rule::dsl::deleted_at.eq(Some(now)));
                            diesel_async::RunQueryDsl::execute(query, &mut *conn)
                                .await
                                .map_err(|error| {
                                    database_error(
                                        "failed to retire old request patch Rules",
                                        error,
                                    )
                                })?;
                            for row in build_insert_rules(
                                &id_generator,
                                variant_id,
                                &normalized_rules,
                                now,
                            ) {
                                let query = diesel::insert_into(request_patch_rule::table)
                                    .values(NewRequestPatchRuleDb::to_db(&row));
                                diesel_async::RunQueryDsl::execute(query, &mut *conn)
                                    .await
                                    .map_err(|error| {
                                        map_write_error(
                                            "failed to replace request patch Rules",
                                            error,
                                        )
                                    })?;
                            }
                            let snapshot = load_variant_snapshot_async!(conn, variant_id, false)?;
                            Ok(RequestPatchVariantAggregate {
                                variant: snapshot.variant,
                                rules: snapshot.rules,
                            })
                        })
                        .await
                    })
                })
            })
            .await
    }
    pub async fn soft_delete(
        database: &DatabaseRuntime,
        variant_id: i64,
    ) -> DbResult<RequestPatchVariantAggregate> {
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        use diesel_async::AsyncConnection;
                        conn.transaction(async move |conn| {
                            let current = load_variant_snapshot_async!(conn, variant_id, false)?;
                            if current.variant.model_id.is_none() {
                                let post_state = load_existing_variants_async!(
                                    conn,
                                    current.variant.source_id,
                                    Some(variant_id)
                                )?;
                                validate_source_post_state_async!(
                                    conn,
                                    current.variant.source_id,
                                    &post_state,
                                    false
                                )?;
                            }
                            let now = Utc::now().timestamp_millis();
                            let query = diesel::update(
                                request_patch_variant::table.find(variant_id),
                            )
                            .set((
                                request_patch_variant::dsl::deleted_at.eq(Some(now)),
                                request_patch_variant::dsl::enabled.eq(false),
                                request_patch_variant::dsl::expose_in_models.eq(false),
                                request_patch_variant::dsl::updated_at.eq(now),
                            ));
                            diesel_async::RunQueryDsl::execute(query, &mut *conn)
                                .await
                                .map_err(|error| {
                                    database_error("failed to delete request patch Variant", error)
                                })?;
                            let query = diesel::update(
                                request_patch_rule::table
                                    .filter(request_patch_rule::dsl::variant_id.eq(variant_id))
                                    .filter(request_patch_rule::dsl::deleted_at.is_null()),
                            )
                            .set(request_patch_rule::dsl::deleted_at.eq(Some(now)));
                            diesel_async::RunQueryDsl::execute(query, &mut *conn)
                                .await
                                .map_err(|error| {
                                    database_error("failed to delete request patch Rules", error)
                                })?;
                            let mut deleted = current.variant;
                            deleted.deleted_at = Some(now);
                            deleted.enabled = false;
                            deleted.expose_in_models = false;
                            deleted.updated_at = now;
                            Ok(RequestPatchVariantAggregate {
                                variant: deleted,
                                rules: current.rules,
                            })
                        })
                        .await
                    })
                })
            })
            .await
    }
}
