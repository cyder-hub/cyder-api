use super::*;

impl RequestPatchVariantRepository {
    #[cfg(any(test, feature = "test-support"))]
    pub async fn replace_rule_target_for_test(
        database: &DatabaseRuntime,
        rule_id: i64,
        target: String,
    ) -> DbResult<()> {
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        let query = diesel::update(request_patch_rule::table.find(rule_id))
                            .set(request_patch_rule::dsl::target.eq(target));
                        diesel_async::RunQueryDsl::execute(query, &mut **conn)
                            .await
                            .map(|_| ())
                            .map_err(|error| {
                                PersistenceError::DatabaseFatal(Some(format!(
                                    "failed to replace test request patch rule target {rule_id}: {error}"
                                )))
                            })
                    })
                })
            })
            .await
    }
    pub async fn list_by_source_ids(
        database: &DatabaseRuntime,
        source_ids: &[i64],
    ) -> DbResult<Vec<RequestPatchVariantAggregate>> {
        if source_ids.is_empty() {
            return Ok(Vec::new());
        }
        Self::list_by_ids(database, source_ids.to_vec(), Some(Vec::new()), false).await
    }
    pub async fn list_by_model_ids(
        database: &DatabaseRuntime,
        model_ids: &[i64],
    ) -> DbResult<Vec<RequestPatchVariantAggregate>> {
        if model_ids.is_empty() {
            return Ok(Vec::new());
        }
        Self::list_by_ids(database, Vec::new(), Some(model_ids.to_vec()), false).await
    }
    async fn list_by_ids(
        database: &DatabaseRuntime,
        source_ids: Vec<i64>,
        model_ids: Option<Vec<i64>>,
        include_deleted: bool,
    ) -> DbResult<Vec<RequestPatchVariantAggregate>> {
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        let mut query = request_patch_variant::table.into_boxed();
                        if !source_ids.is_empty() {
                            query = query
                                .filter(request_patch_variant::dsl::source_id.eq_any(&source_ids));
                        }
                        if let Some(model_ids) = model_ids.as_ref() {
                            if model_ids.is_empty() {
                                query =
                                    query.filter(request_patch_variant::dsl::model_id.is_null());
                            } else {
                                query = query
                                    .filter(request_patch_variant::dsl::model_id.eq_any(model_ids));
                            }
                        }
                        if !include_deleted {
                            query = query.filter(request_patch_variant::dsl::deleted_at.is_null());
                        }
                        let query = query
                            .order((
                                request_patch_variant::dsl::suffix.asc(),
                                request_patch_variant::dsl::id.asc(),
                            ))
                            .select(RequestPatchVariantDb::as_select());
                        let variants: Vec<RequestPatchVariant> = diesel_async::RunQueryDsl::load::<
                            RequestPatchVariantDb,
                        >(
                            query, &mut **conn
                        )
                        .await
                        .map_err(|error| {
                            database_error("failed to list request patch Variants", error)
                        })?
                        .into_iter()
                        .map(RequestPatchVariantDb::from_db)
                        .collect::<Vec<_>>();
                        if variants.is_empty() {
                            return Ok(Vec::new());
                        }

                        let variant_ids = variants
                            .iter()
                            .map(|variant| variant.id)
                            .collect::<Vec<_>>();
                        let query = request_patch_rule::table
                            .filter(request_patch_rule::dsl::variant_id.eq_any(&variant_ids))
                            .filter(request_patch_rule::dsl::deleted_at.is_null())
                            .order((
                                request_patch_rule::dsl::variant_id.asc(),
                                request_patch_rule::dsl::placement.asc(),
                                request_patch_rule::dsl::target.asc(),
                                request_patch_rule::dsl::created_at.asc(),
                                request_patch_rule::dsl::id.asc(),
                            ))
                            .select(RequestPatchRuleDb::as_select());
                        let rule_rows: Vec<RequestPatchRuleDb> =
                            diesel_async::RunQueryDsl::load(query, &mut **conn)
                                .await
                                .map_err(|error| {
                                    database_error("failed to load request patch Rules", error)
                                })?;
                        let mut rules_by_variant = std::collections::HashMap::new();
                        for row in rule_rows {
                            let rule = RequestPatchRuleDb::from_db(row);
                            rules_by_variant
                                .entry(rule.variant_id)
                                .or_insert_with(Vec::new)
                                .push(rule);
                        }

                        Ok(variants
                            .into_iter()
                            .map(|variant| {
                                let rules =
                                    rules_by_variant.remove(&variant.id).unwrap_or_default();
                                RequestPatchVariantAggregate { variant, rules }
                            })
                            .collect())
                    })
                })
            })
            .await
    }
    pub async fn get(
        database: &DatabaseRuntime,
        variant_id: i64,
    ) -> DbResult<RequestPatchVariantAggregate> {
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        let snapshot = load_variant_snapshot_async!(conn, variant_id, false)?;
                        Ok(RequestPatchVariantAggregate {
                            variant: snapshot.variant,
                            rules: snapshot.rules,
                        })
                    })
                })
            })
            .await
    }
    pub async fn list_by_source(
        database: &DatabaseRuntime,
        source_id: i64,
    ) -> DbResult<Vec<RequestPatchVariantAggregate>> {
        Self::list_by_source_ids(database, &[source_id]).await
    }
    pub async fn list_by_model_source(
        database: &DatabaseRuntime,
        model_id: i64,
        source_id: i64,
    ) -> DbResult<Vec<RequestPatchVariantAggregate>> {
        Ok(Self::list_by_model_ids(database, &[model_id])
            .await?
            .into_iter()
            .filter(|aggregate| aggregate.variant.source_id == source_id)
            .collect())
    }
    pub async fn list_by_source_ids_including_deleted(
        database: &DatabaseRuntime,
        source_ids: &[i64],
    ) -> DbResult<Vec<RequestPatchVariantAggregate>> {
        if source_ids.is_empty() {
            return Ok(Vec::new());
        }
        Self::list_by_ids(database, source_ids.to_vec(), Some(Vec::new()), true).await
    }
    pub async fn list_by_model_ids_including_deleted(
        database: &DatabaseRuntime,
        model_ids: &[i64],
    ) -> DbResult<Vec<RequestPatchVariantAggregate>> {
        Self::list_by_ids(database, Vec::new(), Some(model_ids.to_vec()), true).await
    }
}
