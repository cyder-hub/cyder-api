use super::*;

/// Advisory management matching only; import rechecks under the writer fence.
#[derive(Clone, Debug, QueryableByName)]
pub struct CurrentModelDirectoryName {
    #[diesel(sql_type = BigInt)]
    pub id: i64,
    #[diesel(sql_type = BigInt)]
    pub revision: i64,
    #[diesel(sql_type = Text)]
    pub public_name: String,
    #[diesel(sql_type = Text)]
    pub upstream_model_name: String,
}

impl CatalogV2Repository {
    pub async fn current_model_directory_names(
        database: &DatabaseRuntime,
        provider_id: i64,
    ) -> Result<Vec<CurrentModelDirectoryName>, CatalogV2PersistenceError> {
        database.run_domain_error(DatabaseWorkload::Foreground, move |connection| {
            Box::pin(async move {
                async_db_execute!(connection as conn, no_models, {
                    diesel_async::RunQueryDsl::load::<CurrentModelDirectoryName>(
                        diesel::sql_query("SELECT m.id,m.revision,v.public_name,v.upstream_model_name FROM model m JOIN model_version v ON v.id=m.current_version_id AND v.model_id=m.id WHERE m.provider_id=$1 AND m.deleted_at IS NULL ORDER BY m.id")
                            .bind::<BigInt, _>(provider_id),
                        &mut **conn,
                    ).await.map_err(|error| CatalogV2PersistenceError::Persistence(error.into()))
                })
            })
        }).await
    }
}
