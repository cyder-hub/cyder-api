use super::*;

macro_rules! retire_active_rules {
    ($conn:expr, $variant_id:expr, $now:expr, $context:expr) => {{
        let query = diesel::update(
            request_patch_rule::table
                .filter(request_patch_rule::dsl::variant_id.eq($variant_id))
                .filter(request_patch_rule::dsl::deleted_at.is_null()),
        )
        .set(request_patch_rule::dsl::deleted_at.eq(Some($now)));
        diesel_async::RunQueryDsl::execute(query, &mut *$conn)
            .await
            .map_err(|error| database_error($context, error))?;
    }};
}

macro_rules! retire_variant {
    ($conn:expr, $variant_id:expr, $now:expr, $context:expr) => {{
        let query = diesel::update(request_patch_variant::table.find($variant_id)).set((
            request_patch_variant::dsl::deleted_at.eq(Some($now)),
            request_patch_variant::dsl::enabled.eq(false),
            request_patch_variant::dsl::expose_in_models.eq(false),
            request_patch_variant::dsl::updated_at.eq($now),
        ));
        diesel_async::RunQueryDsl::execute(query, &mut *$conn)
            .await
            .map_err(|error| database_error($context, error))?;
        retire_active_rules!($conn, $variant_id, $now, $context);
    }};
}

impl RequestPatchVariantRepository {
    pub async fn create(
        database: &DatabaseRuntime,
        input: &RequestPatchVariantInput,
    ) -> RequestPatchMutationResult<RequestPatchVariantAggregate> {
        let variant_id = database.id_generator().generate_id();
        Self::create_with_confirmation(
            database,
            variant_id,
            input,
            RequestPatchMutationConfirmation::Direct,
        )
        .await
    }

    pub async fn preview_create_public_names(
        database: &DatabaseRuntime,
        input: &RequestPatchVariantInput,
    ) -> RequestPatchMutationResult<RequestPatchPublicNameMutationPreview> {
        let input = input.clone();
        let variant_id = database.id_generator().generate_id();
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    logical_public_name_transaction!(
                        connection as conn,
                        load_public_names,
                        caller_models,
                        {
                            let before = load_public_names!();
                            validate_owner_async!(conn, input.source_id, input.model_id)?;
                            let (suffix, normalized_rules) =
                                normalize_variant_input(&input).map_err(PersistenceError::from)?;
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
                            mutation_preview(
                                RequestPatchPublicNameMutationOperation::Create,
                                build_patch_variant_impact(
                                    &before,
                                    RequestPatchPublicNameMutationOperation::Create,
                                    variant_id,
                                    input.source_id,
                                    input.model_id,
                                    suffix,
                                    input.enabled,
                                )?,
                            )
                        }
                    )
                })
            })
            .await
    }

    pub async fn apply_create(
        database: &DatabaseRuntime,
        variant_id: i64,
        input: &RequestPatchVariantInput,
        contract_version: u16,
        state_fingerprint: LogicalPublicNameImpactFingerprint,
    ) -> RequestPatchMutationResult<RequestPatchVariantAggregate> {
        Self::create_with_confirmation(
            database,
            variant_id,
            input,
            RequestPatchMutationConfirmation::Confirmed {
                contract_version,
                state_fingerprint,
            },
        )
        .await
    }

    async fn create_with_confirmation(
        database: &DatabaseRuntime,
        variant_id: i64,
        input: &RequestPatchVariantInput,
        confirmation: RequestPatchMutationConfirmation,
    ) -> RequestPatchMutationResult<RequestPatchVariantAggregate> {
        let input = input.clone();
        let id_generator = std::sync::Arc::clone(database.id_generator());
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    logical_public_name_transaction!(
                        connection as conn,
                        load_public_names,
                        caller_models,
                        {
                            let public_names_before = load_public_names!();
                            validate_owner_async!(conn, input.source_id, input.model_id)?;
                            let (suffix, normalized_rules) =
                                normalize_variant_input(&input).map_err(PersistenceError::from)?;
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
                            let impact = build_patch_variant_impact(
                                &public_names_before,
                                RequestPatchPublicNameMutationOperation::Create,
                                variant_id,
                                input.source_id,
                                input.model_id,
                                suffix.clone(),
                                input.enabled,
                            )?;
                            let preview = mutation_preview(
                                RequestPatchPublicNameMutationOperation::Create,
                                impact,
                            )?;
                            authorize_public_name_mutation(&preview, variant_id, confirmation)?;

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
                            let public_names_after = load_public_names!();
                            validate_projected_final_state(&preview.impact, &public_names_after)?;
                            let snapshot = load_variant_snapshot_async!(conn, variant_id, false)?;
                            Ok(RequestPatchVariantAggregate {
                                variant: snapshot.variant,
                                rules: snapshot.rules,
                            })
                        }
                    )
                })
            })
            .await
    }

    pub async fn preview_replace_public_names(
        database: &DatabaseRuntime,
        variant_id: i64,
        input: &RequestPatchVariantInput,
    ) -> RequestPatchMutationResult<RequestPatchPublicNameMutationPreview> {
        let input = input.clone();
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    logical_public_name_transaction!(
                        connection as conn,
                        load_public_names,
                        caller_models,
                        {
                            let before = load_public_names!();
                            let current = load_variant_snapshot_async!(conn, variant_id, false)?;
                            ensure_variant_owner(&current.variant, &input)?;
                            validate_owner_async!(conn, input.source_id, input.model_id)?;
                            let (suffix, normalized_rules) =
                                normalize_variant_input_for_replace(&input)
                                    .map_err(PersistenceError::from)?;
                            validate_model_suffix_inheritance_async!(
                                conn,
                                input,
                                &suffix,
                                &normalized_rules
                            )?;
                            let deletes_empty_base =
                                suffix.is_none() && normalized_rules.is_empty();
                            let operation = if deletes_empty_base {
                                RequestPatchPublicNameMutationOperation::Delete
                            } else {
                                RequestPatchPublicNameMutationOperation::Replace
                            };
                            mutation_preview(
                                operation,
                                build_patch_variant_impact(
                                    &before,
                                    operation,
                                    variant_id,
                                    input.source_id,
                                    input.model_id,
                                    suffix,
                                    input.enabled,
                                )?,
                            )
                        }
                    )
                })
            })
            .await
    }

    pub async fn replace(
        database: &DatabaseRuntime,
        variant_id: i64,
        input: &RequestPatchVariantInput,
    ) -> RequestPatchMutationResult<RequestPatchVariantAggregate> {
        Self::replace_with_confirmation(
            database,
            variant_id,
            input,
            RequestPatchMutationConfirmation::Direct,
        )
        .await
    }

    pub async fn apply_replace(
        database: &DatabaseRuntime,
        variant_id: i64,
        input: &RequestPatchVariantInput,
        contract_version: u16,
        state_fingerprint: LogicalPublicNameImpactFingerprint,
    ) -> RequestPatchMutationResult<RequestPatchVariantAggregate> {
        Self::replace_with_confirmation(
            database,
            variant_id,
            input,
            RequestPatchMutationConfirmation::Confirmed {
                contract_version,
                state_fingerprint,
            },
        )
        .await
    }

    async fn replace_with_confirmation(
        database: &DatabaseRuntime,
        variant_id: i64,
        input: &RequestPatchVariantInput,
        confirmation: RequestPatchMutationConfirmation,
    ) -> RequestPatchMutationResult<RequestPatchVariantAggregate> {
        let input = input.clone();
        let id_generator = std::sync::Arc::clone(database.id_generator());
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    logical_public_name_transaction!(
                        connection as conn,
                        load_public_names,
                        caller_models,
                        {
                            let public_names_before = load_public_names!();
                            let current = load_variant_snapshot_async!(conn, variant_id, false)?;
                            ensure_variant_owner(&current.variant, &input)?;
                            validate_owner_async!(conn, input.source_id, input.model_id)?;
                            let (suffix, normalized_rules) =
                                normalize_variant_input_for_replace(&input)
                                    .map_err(PersistenceError::from)?;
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
                                created_at: current.variant.created_at,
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
                            let operation = if deletes_empty_base {
                                RequestPatchPublicNameMutationOperation::Delete
                            } else {
                                RequestPatchPublicNameMutationOperation::Replace
                            };
                            let preview = mutation_preview(
                                operation,
                                build_patch_variant_impact(
                                    &public_names_before,
                                    operation,
                                    variant_id,
                                    input.source_id,
                                    input.model_id,
                                    suffix.clone(),
                                    input.enabled,
                                )?,
                            )?;
                            authorize_public_name_mutation(&preview, variant_id, confirmation)?;

                            let now = Utc::now().timestamp_millis();
                            if deletes_empty_base {
                                retire_variant!(conn, variant_id, now, "empty base Variant");
                                let public_names_after = load_public_names!();
                                validate_projected_final_state(
                                    &preview.impact,
                                    &public_names_after,
                                )?;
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
                            retire_active_rules!(conn, variant_id, now, "old request patch Rules");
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
                            let public_names_after = load_public_names!();
                            validate_projected_final_state(&preview.impact, &public_names_after)?;
                            let snapshot = load_variant_snapshot_async!(conn, variant_id, false)?;
                            Ok(RequestPatchVariantAggregate {
                                variant: snapshot.variant,
                                rules: snapshot.rules,
                            })
                        }
                    )
                })
            })
            .await
    }

    pub async fn preview_delete_public_names(
        database: &DatabaseRuntime,
        variant_id: i64,
    ) -> RequestPatchMutationResult<RequestPatchPublicNameMutationPreview> {
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    logical_public_name_transaction!(
                        connection as conn,
                        load_public_names,
                        caller_models,
                        {
                            let before = load_public_names!();
                            let current = load_variant_snapshot_async!(conn, variant_id, false)?;
                            mutation_preview(
                                RequestPatchPublicNameMutationOperation::Delete,
                                build_patch_variant_impact(
                                    &before,
                                    RequestPatchPublicNameMutationOperation::Delete,
                                    variant_id,
                                    current.variant.source_id,
                                    current.variant.model_id,
                                    current.variant.suffix,
                                    false,
                                )?,
                            )
                        }
                    )
                })
            })
            .await
    }

    pub async fn soft_delete(
        database: &DatabaseRuntime,
        variant_id: i64,
    ) -> RequestPatchMutationResult<RequestPatchVariantAggregate> {
        Self::soft_delete_with_confirmation(
            database,
            variant_id,
            RequestPatchMutationConfirmation::Direct,
        )
        .await
    }

    pub async fn apply_soft_delete(
        database: &DatabaseRuntime,
        variant_id: i64,
        contract_version: u16,
        state_fingerprint: LogicalPublicNameImpactFingerprint,
    ) -> RequestPatchMutationResult<RequestPatchVariantAggregate> {
        Self::soft_delete_with_confirmation(
            database,
            variant_id,
            RequestPatchMutationConfirmation::Confirmed {
                contract_version,
                state_fingerprint,
            },
        )
        .await
    }

    async fn soft_delete_with_confirmation(
        database: &DatabaseRuntime,
        variant_id: i64,
        confirmation: RequestPatchMutationConfirmation,
    ) -> RequestPatchMutationResult<RequestPatchVariantAggregate> {
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    logical_public_name_transaction!(
                        connection as conn,
                        load_public_names,
                        caller_models,
                        {
                            let public_names_before = load_public_names!();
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
                            let preview = mutation_preview(
                                RequestPatchPublicNameMutationOperation::Delete,
                                build_patch_variant_impact(
                                    &public_names_before,
                                    RequestPatchPublicNameMutationOperation::Delete,
                                    variant_id,
                                    current.variant.source_id,
                                    current.variant.model_id,
                                    current.variant.suffix.clone(),
                                    false,
                                )?,
                            )?;
                            authorize_public_name_mutation(&preview, variant_id, confirmation)?;

                            let now = Utc::now().timestamp_millis();
                            retire_variant!(conn, variant_id, now, "request patch Variant");
                            let public_names_after = load_public_names!();
                            validate_projected_final_state(&preview.impact, &public_names_after)?;
                            let mut deleted = current.variant;
                            deleted.deleted_at = Some(now);
                            deleted.enabled = false;
                            deleted.expose_in_models = false;
                            deleted.updated_at = now;
                            Ok(RequestPatchVariantAggregate {
                                variant: deleted,
                                rules: current.rules,
                            })
                        }
                    )
                })
            })
            .await
    }
}

fn ensure_variant_owner(
    current: &RequestPatchVariant,
    input: &RequestPatchVariantInput,
) -> Result<(), PersistenceError> {
    if current.source_id == input.source_id && current.model_id == input.model_id {
        Ok(())
    } else {
        Err(PersistenceError::ParamInvalid(Some(
            "request patch Variant owner cannot change".to_string(),
        )))
    }
}
