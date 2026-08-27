use super::*;

impl RequestPatchVariantRepository {
    pub async fn validate_source_reactivation(
        database: &DatabaseRuntime,
        source_id: i64,
    ) -> DbResult<()> {
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        let snapshots =
                            load_existing_variants_async!(conn, source_id, None::<i64>)?;
                        validate_source_post_state_async!(conn, source_id, &snapshots, true)
                    })
                })
            })
            .await
    }
    pub async fn validate_model_source_reactivation(
        database: &DatabaseRuntime,
        model_id: i64,
        source_id: i64,
    ) -> DbResult<()> {
        let model = crate::database::model::ModelRepository::get_by_id(database, model_id).await?;
        let source =
            crate::database::provider::UpstreamSourceRepository::get_active_by_id_for_provider(
                database,
                source_id,
                model.provider_id,
            )
            .await?;
        if !source.is_enabled {
            return Ok(());
        }
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        let snapshots =
                            load_existing_variants_async!(conn, source_id, None::<i64>)?;
                        validate_snapshot_combinations(&snapshots, &[model_id])
                    })
                })
            })
            .await
    }
}
