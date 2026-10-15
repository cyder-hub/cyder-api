//! Retained model configuration versions carry their real identities and content.
use super::*;
use cyder_domain::{
    logical_model::capability::CapabilityLogicalModelVersion, model::CapabilityModelVersion,
};

#[derive(QueryableByName)]
struct PhysicalVersionRow {
    #[diesel(sql_type=BigInt)]
    id: i64,
    #[diesel(sql_type=BigInt)]
    model_id: i64,
    #[diesel(sql_type=BigInt)]
    provider_id: i64,
    #[diesel(sql_type=Text)]
    public_name: String,
    #[diesel(sql_type=Text)]
    upstream_model_name: String,
    #[diesel(sql_type=Bool)]
    is_enabled: bool,
    #[diesel(sql_type=Bool)]
    direct_access_enabled: bool,
    #[diesel(sql_type=Nullable<BigInt>)]
    default_image_tool_model_id: Option<i64>,
    #[diesel(sql_type=BigInt)]
    created_at: i64,
}
#[derive(QueryableByName)]
struct LogicalVersionRow {
    #[diesel(sql_type=BigInt)]
    id: i64,
    #[diesel(sql_type=BigInt)]
    logical_model_id: i64,
    #[diesel(sql_type=Text)]
    public_name: String,
    #[diesel(sql_type=BigInt)]
    target_model_id: i64,
    #[diesel(sql_type=Bool)]
    is_enabled: bool,
    #[diesel(sql_type=Text)]
    capability_policy: String,
    #[diesel(sql_type=BigInt)]
    created_at: i64,
}
impl CatalogV2Repository {
    pub async fn list_model_versions(
        database: &DatabaseRuntime,
        model_id: i64,
    ) -> Result<Vec<CapabilityModelVersion>, CatalogV2PersistenceError> {
        database.run_domain_error(DatabaseWorkload::Foreground,move |connection|Box::pin(async move {
            async_db_execute!(connection as conn,no_models,{
                let versions=diesel_async::RunQueryDsl::load::<PhysicalVersionRow>(diesel::sql_query("SELECT id,model_id,provider_id,public_name,upstream_model_name,is_enabled,direct_access_enabled,default_image_tool_model_id,created_at FROM model_version WHERE model_id=$1 ORDER BY created_at,id").bind::<BigInt,_>(model_id),&mut **conn).await.map_err(PersistenceError::from)?;
                let caps=diesel_async::RunQueryDsl::load::<OwnedCapabilityRow>(diesel::sql_query("SELECT c.model_version_id AS owner_id,c.capability FROM model_version_capability c JOIN model_version v ON v.id=c.model_version_id WHERE v.model_id=$1 ORDER BY c.model_version_id,c.capability").bind::<BigInt,_>(model_id),&mut **conn).await.map_err(PersistenceError::from)?;
                let mut caps=group_capabilities(caps)?;
                versions.into_iter().map(|row| {
                    let value=CapabilityModelVersion {id:row.id,model_id:row.model_id,provider_id:row.provider_id,public_name:row.public_name,upstream_model_name:row.upstream_model_name,is_enabled:row.is_enabled,direct_access_enabled:row.direct_access_enabled,capabilities:ModelCapabilitySet::try_from_vec(caps.remove(&row.id).unwrap_or_default()).map_err(|_|CatalogV2PersistenceError::Inconsistent)?,default_image_tool_model_id:row.default_image_tool_model_id,created_at:row.created_at};
                    value.validate_content().map_err(|_|CatalogV2PersistenceError::Inconsistent)?;
                    Ok(value)
                }).collect()
            })
        })).await
    }
    pub async fn list_logical_model_versions(
        database: &DatabaseRuntime,
        logical_model_id: i64,
    ) -> Result<Vec<CapabilityLogicalModelVersion>, CatalogV2PersistenceError> {
        database.run_domain_error(DatabaseWorkload::Foreground,move |connection|Box::pin(async move {
            async_db_execute!(connection as conn,no_models,{
                let versions=diesel_async::RunQueryDsl::load::<LogicalVersionRow>(diesel::sql_query("SELECT id,logical_model_id,public_name,target_model_id,is_enabled,capability_policy,created_at FROM logical_model_version WHERE logical_model_id=$1 ORDER BY created_at,id").bind::<BigInt,_>(logical_model_id),&mut **conn).await.map_err(PersistenceError::from)?;
                let caps=diesel_async::RunQueryDsl::load::<OwnedCapabilityRow>(diesel::sql_query("SELECT c.logical_model_version_id AS owner_id,c.capability FROM logical_model_version_capability c JOIN logical_model_version v ON v.id=c.logical_model_version_id WHERE v.logical_model_id=$1 ORDER BY c.logical_model_version_id,c.capability").bind::<BigInt,_>(logical_model_id),&mut **conn).await.map_err(PersistenceError::from)?;
                let mut caps=group_capabilities(caps)?;
                versions.into_iter().map(|row| {
                    let declared=ModelCapabilitySet::try_from_vec(caps.remove(&row.id).unwrap_or_default()).map_err(|_|CatalogV2PersistenceError::Inconsistent)?;
                    let policy=match row.capability_policy.as_str() {"FOLLOW_TARGET" if declared.is_empty()=>LogicalCapabilityPolicy::FollowTarget,"ALLOW_ONLY"=>LogicalCapabilityPolicy::AllowOnly(declared),_=>return Err(CatalogV2PersistenceError::Inconsistent)};
                    let value=CapabilityLogicalModelVersion {id:row.id,logical_model_id:row.logical_model_id,public_name:row.public_name,target_model_id:row.target_model_id,is_enabled:row.is_enabled,capability_policy:policy,created_at:row.created_at};
                    value.validate_content().map_err(|_|CatalogV2PersistenceError::Inconsistent)?;
                    Ok(value)
                }).collect()
            })
        })).await
    }
}
fn group_capabilities(
    rows: Vec<OwnedCapabilityRow>,
) -> Result<BTreeMap<i64, Vec<ModelCapability>>, CatalogV2PersistenceError> {
    let mut grouped = BTreeMap::<i64, Vec<ModelCapability>>::new();
    for row in rows {
        grouped
            .entry(row.owner_id)
            .or_default()
            .push(parse_capability(&row.capability)?);
    }
    Ok(grouped)
}
