use super::*;

impl RequestPatchVariantRepository {
    pub async fn preview(
        database: &DatabaseRuntime,
        input: &RequestPatchVariantInput,
        exclude_variant_id: Option<i64>,
    ) -> DbResult<RequestPatchVariantPreview> {
        let input = input.clone();
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        use diesel_async::AsyncConnection;
                        conn.transaction(async move |conn| {
                            validate_owner_async!(conn, input.source_id, input.model_id)?;
                            if let Some(variant_id) = exclude_variant_id {
                                let query = request_patch_variant::table
                                    .filter(request_patch_variant::dsl::id.eq(variant_id))
                                    .filter(request_patch_variant::dsl::deleted_at.is_null())
                                    .select((
                                        request_patch_variant::dsl::source_id,
                                        request_patch_variant::dsl::model_id,
                                    ));
                                let owner = diesel_async::RunQueryDsl::first::<(
                                    i64,
                                    Option<i64>,
                                )>(query, &mut *conn)
                                .await
                                .optional()
                                .map_err(|error| {
                                    database_error(
                                        "failed to load request patch Variant preview owner",
                                        error,
                                    )
                                })?
                                .ok_or_else(|| {
                                    PersistenceError::NotFound(Some(format!(
                                        "request patch Variant {variant_id} not found"
                                    )))
                                })?;
                                if owner != (input.source_id, input.model_id) {
                                    return Err(PersistenceError::ParamInvalid(Some(
                                        "request patch Variant preview owner cannot change"
                                            .to_string(),
                                    )));
                                }
                            }
                            for rule in &input.rules {
                                let normalized_target =
                                    normalize_target(rule.placement, &rule.target)?;
                                validate_reserved_target(rule.placement, &normalized_target)?;
                            }
                            let (suffix, normalized_rules) = if exclude_variant_id.is_some() {
                                normalize_variant_input_for_replace(&input)?
                            } else {
                                normalize_variant_input(&input)?
                            };
                            validate_model_suffix_inheritance_async!(
                                conn,
                                input,
                                &suffix,
                                &normalized_rules
                            )?;
                            let candidate = RequestPatchVariant {
                                id: exclude_variant_id.unwrap_or_default(),
                                source_id: input.source_id,
                                model_id: input.model_id,
                                suffix: suffix.clone(),
                                enabled: input.enabled,
                                expose_in_models: input.expose_in_models,
                                deleted_at: None,
                                created_at: 0,
                                updated_at: 0,
                            };
                            let existing = load_existing_variants_async!(
                                conn,
                                input.source_id,
                                exclude_variant_id
                            )?;
                            let duplicate_identity =
                                duplicate_variant_identity(&candidate, &existing);
                            let conflicts = collect_cross_layer_conflicts(
                                &candidate,
                                &normalized_rules,
                                &existing,
                            );
                            let query = upstream_source::table
                                .filter(upstream_source::dsl::id.eq(input.source_id))
                                .select(upstream_source::dsl::provider_id);
                            let provider_id = diesel_async::RunQueryDsl::first::<i64>(
                                query,
                                &mut *conn,
                            )
                            .await
                            .map_err(|error| {
                                database_error(
                                    "failed to load Source provider for Variant preview",
                                    error,
                                )
                            })?;
                            let affected_model_count = if input.model_id.is_some() {
                                1
                            } else {
                                let query = model::table
                                    .filter(model::dsl::provider_id.eq(provider_id))
                                    .filter(model::dsl::deleted_at.is_null())
                                    .select(model::dsl::id)
                                    .count();
                                diesel_async::RunQueryDsl::get_result::<i64>(query, &mut *conn)
                                    .await
                                    .map_err(|error| {
                                        database_error("failed to count affected Models", error)
                                    })? as usize
                            };
                            let failure_reason = if duplicate_identity {
                                Some(
                                    "an active request patch Variant already has this owner and suffix"
                                        .to_string(),
                                )
                            } else if !conflicts.is_empty() {
                                Some(
                                    "BODY targets have an ancestor/descendant conflict".to_string(),
                                )
                            } else {
                                None
                            };
                            Ok(RequestPatchVariantPreview {
                                suffix,
                                rule_count: normalized_rules.len(),
                                conflicts,
                                affected_model_count,
                                valid: failure_reason.is_none(),
                                failure_reason,
                            })
                        })
                        .await
                    })
                })
            })
            .await
    }
}
