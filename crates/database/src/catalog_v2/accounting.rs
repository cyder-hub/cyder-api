//! Current six-column four-state accounting profiles. Source readers are test-only.

use super::*;
use cyder_domain::{
    cost::accounting::AccountingMode,
    model::{
        AccountingRateCardBinding, CapabilityContractError, ModelAccountingProfileMutationPlan,
        ModelAccountingProfileVersion, VersionedModelAccountingProfile,
    },
};

const PROFILE_SELECT: &str = "SELECT p.id,p.model_id,p.billing_scene,p.current_version_id,p.revision,p.created_at,p.updated_at,v.id AS version_id,v.accounting_mode,v.rate_card_id,v.created_at AS version_created_at FROM model_billing_profile p JOIN model_billing_profile_version v ON v.profile_id=p.id AND v.id=p.current_version_id";

#[derive(QueryableByName)]
struct ProfileRow {
    #[diesel(sql_type=BigInt)]
    id: i64,
    #[diesel(sql_type=BigInt)]
    model_id: i64,
    #[diesel(sql_type=Text)]
    billing_scene: String,
    #[diesel(sql_type=BigInt)]
    current_version_id: i64,
    #[diesel(sql_type=BigInt)]
    revision: i64,
    #[diesel(sql_type=BigInt)]
    created_at: i64,
    #[diesel(sql_type=BigInt)]
    updated_at: i64,
    #[diesel(sql_type=BigInt)]
    version_id: i64,
    #[diesel(sql_type=Text)]
    accounting_mode: String,
    #[diesel(sql_type=Nullable<BigInt>)]
    rate_card_id: Option<i64>,
    #[diesel(sql_type=BigInt)]
    version_created_at: i64,
}
#[derive(QueryableByName)]
struct CardBindingRow {
    #[diesel(sql_type=BigInt)]
    id: i64,
    #[diesel(sql_type=Text)]
    billing_scene: String,
    #[diesel(sql_type=Nullable<BigInt>)]
    archived_at: Option<i64>,
}
fn contract_error(error: CapabilityContractError) -> CatalogV2PersistenceError {
    match error {
        CapabilityContractError::RevisionConflict => CatalogV2PersistenceError::RevisionConflict,
        _ => CatalogV2PersistenceError::Inconsistent,
    }
}
#[derive(QueryableByName)]
struct VersionRow {
    #[diesel(sql_type=BigInt)]
    id: i64,
    #[diesel(sql_type=BigInt)]
    profile_id: i64,
    #[diesel(sql_type=BigInt)]
    model_id: i64,
    #[diesel(sql_type=Text)]
    accounting_mode: String,
    #[diesel(sql_type=Nullable<BigInt>)]
    rate_card_id: Option<i64>,
    #[diesel(sql_type=BigInt)]
    created_at: i64,
}

fn accounting_from_row(
    row: ProfileRow,
) -> Result<VersionedModelAccountingProfile, CatalogV2PersistenceError> {
    let aggregate = VersionedModelAccountingProfile {
        root: cyder_domain::model::ModelAccountingProfileRoot {
            id: row.id,
            model_id: row.model_id,
            scene: parse_scene(&row.billing_scene)?,
            current_version_id: row.current_version_id,
            revision: row.revision,
            created_at: row.created_at,
            updated_at: row.updated_at,
        },
        current: ModelAccountingProfileVersion {
            id: row.version_id,
            profile_id: row.id,
            model_id: row.model_id,
            accounting_mode: row
                .accounting_mode
                .parse::<AccountingMode>()
                .map_err(|_| CatalogV2PersistenceError::Inconsistent)?,
            rate_card_id: row.rate_card_id,
            created_at: row.version_created_at,
        },
    };
    aggregate
        .validate()
        .map_err(|_| CatalogV2PersistenceError::Inconsistent)?;
    Ok(aggregate)
}

impl CatalogV2Repository {
    pub async fn get_accounting_profile(
        database: &DatabaseRuntime,
        id: i64,
    ) -> Result<VersionedModelAccountingProfile, CatalogV2PersistenceError> {
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, no_models, {
                        let row = diesel_async::RunQueryDsl::get_result::<ProfileRow>(
                            diesel::sql_query(format!("{PROFILE_SELECT} WHERE p.id=$1"))
                                .bind::<BigInt, _>(id),
                            &mut **conn,
                        )
                        .await
                        .map_err(PersistenceError::from)?;
                        accounting_from_row(row)
                    })
                })
            })
            .await
    }

    pub async fn list_accounting_profiles(
        database: &DatabaseRuntime,
        model_id: Option<i64>,
    ) -> Result<Vec<VersionedModelAccountingProfile>, CatalogV2PersistenceError> {
        database.run_domain_error(DatabaseWorkload::Foreground,move |connection|Box::pin(async move {
            async_db_execute!(connection as conn,no_models,{
                let rows=diesel_async::RunQueryDsl::load::<ProfileRow>(diesel::sql_query(format!("{PROFILE_SELECT} WHERE ($1 IS NULL OR p.model_id=$1) ORDER BY p.model_id,p.billing_scene")).bind::<Nullable<BigInt>,_>(model_id),&mut **conn).await.map_err(PersistenceError::from)?;
                rows.into_iter().map(accounting_from_row).collect()
            })
        })).await
    }

    pub async fn get_accounting_profile_version(
        database: &DatabaseRuntime,
        profile_id: i64,
        version_id: i64,
    ) -> Result<ModelAccountingProfileVersion, CatalogV2PersistenceError> {
        database.run_domain_error(DatabaseWorkload::Foreground,move|connection|Box::pin(async move{
      async_db_execute!(connection as conn,no_models,{
       let row=diesel_async::RunQueryDsl::get_result::<VersionRow>(diesel::sql_query("SELECT v.id,v.profile_id,v.model_id,v.accounting_mode,v.rate_card_id,v.created_at FROM model_billing_profile_version v JOIN model_billing_profile p ON p.id=v.profile_id AND p.model_id=v.model_id WHERE v.profile_id=$1 AND v.id=$2").bind::<BigInt,_>(profile_id).bind::<BigInt,_>(version_id),&mut **conn).await.map_err(PersistenceError::from)?;
       let version=ModelAccountingProfileVersion{id:row.id,profile_id:row.profile_id,model_id:row.model_id,accounting_mode:row.accounting_mode.parse::<AccountingMode>().map_err(|_|CatalogV2PersistenceError::Inconsistent)?,rate_card_id:row.rate_card_id,created_at:row.created_at};
       if version.id<=0||version.profile_id<=0||version.model_id<=0||version.created_at<0{return Err(CatalogV2PersistenceError::Inconsistent);}
       cyder_domain::model::ModelAccountingProfileDraft{accounting_mode:version.accounting_mode,rate_card_id:version.rate_card_id}.validate_admin_binding().map_err(contract_error)?;
       Ok(version)
      })
     })).await
    }

    #[cfg(any(test, feature = "test-support"))]
    pub async fn insert_accounting_profile(
        database: &DatabaseRuntime,
        aggregate: VersionedModelAccountingProfile,
    ) -> Result<(), CatalogV2PersistenceError> {
        Self::insert_accounting_profile_with_audit(
            database,
            aggregate,
            MutationAudit::HistoricalFixture,
        )
        .await
    }

    pub async fn insert_accounting_profile_audited(
        database: &DatabaseRuntime,
        aggregate: VersionedModelAccountingProfile,
        audit: DatabaseMutationAudit,
    ) -> Result<(), CatalogV2PersistenceError> {
        Self::insert_accounting_profile_with_audit(
            database,
            aggregate,
            MutationAudit::Required(audit),
        )
        .await
    }

    async fn insert_accounting_profile_with_audit(
        database: &DatabaseRuntime,
        aggregate: VersionedModelAccountingProfile,
        audit: MutationAudit,
    ) -> Result<(), CatalogV2PersistenceError> {
        aggregate
            .validate()
            .map_err(|_| CatalogV2PersistenceError::Inconsistent)?;
        database.run_domain_error(DatabaseWorkload::Foreground,move |connection|Box::pin(async move {
            async_db_execute!(connection as conn,no_models,{
                use diesel_async::AsyncConnection;
                conn.transaction(async move |conn| {
                    insert_accounting_profile_graph(conn,&aggregate).await?;
                    let owner = diesel_async::RunQueryDsl::get_result::<ModelOwnerRow>(diesel::sql_query("SELECT provider_id FROM model WHERE id=$1 AND deleted_at IS NULL").bind::<BigInt,_>(aggregate.root.model_id), &mut *conn).await.map_err(PersistenceError::from)?;
                    audit.require_one_of(&[OperationKind::ModelBillingUpdate], OperationTarget::PhysicalModel { provider_id: owner.provider_id, id: aggregate.root.model_id }, Some(aggregate.root.revision))?;
                    audit.require_model_profile(aggregate.root.scene, aggregate.root.id)?;
                    append_mutation_audit!(conn, audit);
                    Ok(())
                }).await
            })
        })).await
    }

    #[cfg(any(test, feature = "test-support"))]
    pub async fn commit_accounting_profile(
        database: &DatabaseRuntime,
        plan: ModelAccountingProfileMutationPlan,
        now: i64,
    ) -> Result<Option<i64>, CatalogV2PersistenceError> {
        Self::commit_accounting_profile_with_audit(
            database,
            plan,
            now,
            MutationAudit::HistoricalFixture,
        )
        .await
    }

    pub async fn commit_accounting_profile_audited(
        database: &DatabaseRuntime,
        plan: ModelAccountingProfileMutationPlan,
        now: i64,
        audit: DatabaseMutationAudit,
    ) -> Result<Option<i64>, CatalogV2PersistenceError> {
        Self::commit_accounting_profile_with_audit(
            database,
            plan,
            now,
            MutationAudit::Required(audit),
        )
        .await
    }

    async fn commit_accounting_profile_with_audit(
        database: &DatabaseRuntime,
        plan: ModelAccountingProfileMutationPlan,
        now: i64,
        audit: MutationAudit,
    ) -> Result<Option<i64>, CatalogV2PersistenceError> {
        let (profile_id, model_id, expected_revision, card_id) = match &plan {
            ModelAccountingProfileMutationPlan::Noop {
                profile_id,
                model_id,
                expected_revision,
                ..
            } => (*profile_id, *model_id, *expected_revision, None),
            ModelAccountingProfileMutationPlan::AppendVersion {
                expected_revision,
                version,
                ..
            } => (
                version.profile_id,
                version.model_id,
                *expected_revision,
                version.rate_card_id,
            ),
        };
        database.run_domain_error(DatabaseWorkload::Foreground,move|connection|Box::pin(async move{
         async_db_execute!(connection as conn,no_models,write_transaction(CatalogV2PersistenceError),async move|conn|{
          if let Some(id)=card_id {let locked=diesel_async::RunQueryDsl::execute(diesel::sql_query("UPDATE rate_card SET revision=revision WHERE id=$1").bind::<BigInt,_>(id),&mut *conn).await.map_err(PersistenceError::from)?;if locked!=1{return Err(CatalogV2PersistenceError::InvalidBinding);}}
          let locked=diesel_async::RunQueryDsl::execute(diesel::sql_query("UPDATE model_billing_profile SET revision=revision WHERE id=$1 AND model_id=$2 AND revision=$3").bind::<BigInt,_>(profile_id).bind::<BigInt,_>(model_id).bind::<BigInt,_>(expected_revision),&mut *conn).await.map_err(PersistenceError::from)?;
          if locked!=1{return Err(CatalogV2PersistenceError::RevisionConflict);}
          let row=diesel_async::RunQueryDsl::get_result::<ProfileRow>(diesel::sql_query(format!("{PROFILE_SELECT} WHERE p.id=$1")).bind::<BigInt,_>(profile_id),&mut *conn).await.map_err(PersistenceError::from)?;
          let persisted=accounting_from_row(row)?;persisted.validate_plan(&plan,now).map_err(contract_error)?;
          let ModelAccountingProfileMutationPlan::AppendVersion{new_revision,version,..}=&plan else{return Ok(None);};
          validate_binding(conn,persisted.root.model_id,persisted.root.scene,version.accounting_mode,version.rate_card_id,persisted.current.rate_card_id).await?;
          let changed=diesel_async::RunQueryDsl::execute(diesel::sql_query("UPDATE model_billing_profile SET current_version_id=$1,revision=$2,updated_at=$3 WHERE id=$4 AND model_id=$5 AND revision=$6")
           .bind::<BigInt,_>(version.id).bind::<BigInt,_>(*new_revision).bind::<BigInt,_>(now).bind::<BigInt,_>(profile_id).bind::<BigInt,_>(model_id).bind::<BigInt,_>(expected_revision),&mut *conn).await.map_err(PersistenceError::from)?;
          if changed!=1{return Err(CatalogV2PersistenceError::RevisionConflict);}
          insert_accounting_version(conn,version).await?;
          let owner=diesel_async::RunQueryDsl::get_result::<ModelOwnerRow>(diesel::sql_query("SELECT provider_id FROM model WHERE id=$1 AND deleted_at IS NULL").bind::<BigInt,_>(model_id),&mut *conn).await.map_err(PersistenceError::from)?;
          audit.require_one_of(&[OperationKind::ModelBillingUpdate,OperationKind::ModelBatchUpdate],OperationTarget::PhysicalModel{provider_id:owner.provider_id,id:model_id},Some(*new_revision))?;
          audit.require_model_profile(persisted.root.scene,persisted.root.id)?;append_mutation_audit!(conn,audit);
          Ok(Some(version.id))
         })
        })).await
    }
}

async fn insert_accounting_version<C>(
    conn: &mut C,
    version: &ModelAccountingProfileVersion,
) -> Result<(), CatalogV2PersistenceError>
where
    C: diesel_async::AsyncConnection + Send,
    for<'a> &'a mut C: diesel_async::RunQueryDsl<C>,
    C::Backend: 'static
        + DieselReserveSpecialization
        + HasSqlType<BigInt>
        + HasSqlType<Binary>
        + HasSqlType<Bool>
        + HasSqlType<Text>,
    i64: ToSql<BigInt, C::Backend>,
    bool: ToSql<Bool, C::Backend>,
    str: ToSql<Text, C::Backend>,
    Vec<u8>: ToSql<Binary, C::Backend>,
{
    diesel_async::RunQueryDsl::execute(diesel::sql_query("INSERT INTO model_billing_profile_version(id,profile_id,model_id,accounting_mode,rate_card_id,created_at) VALUES($1,$2,$3,$4,$5,$6)")
        .bind::<BigInt,_>(version.id).bind::<BigInt,_>(version.profile_id).bind::<BigInt,_>(version.model_id).bind::<Text,_>(version.accounting_mode.as_str())
        .bind::<Nullable<BigInt>,_>(version.rate_card_id).bind::<BigInt,_>(version.created_at),conn).await.map_err(PersistenceError::from)?;
    Ok(())
}

impl CatalogV2Repository {
    #[cfg(any(test, feature = "test-support"))]
    pub async fn insert_model_with_accounting_profiles(
        database: &DatabaseRuntime,
        aggregate: VersionedCapabilityModel,
        profiles: Vec<VersionedModelAccountingProfile>,
    ) -> Result<(), CatalogV2PersistenceError> {
        Self::insert_model_with_accounting_profiles_with_audit(
            database,
            aggregate,
            profiles,
            MutationAudit::HistoricalFixture,
        )
        .await
    }

    pub async fn insert_model_with_accounting_profiles_audited(
        database: &DatabaseRuntime,
        aggregate: VersionedCapabilityModel,
        profiles: Vec<VersionedModelAccountingProfile>,
        audit: DatabaseMutationAudit,
    ) -> Result<(), CatalogV2PersistenceError> {
        Self::insert_model_with_accounting_profiles_with_audit(
            database,
            aggregate,
            profiles,
            MutationAudit::Required(audit),
        )
        .await
    }

    async fn insert_model_with_accounting_profiles_with_audit(
        database: &DatabaseRuntime,
        aggregate: VersionedCapabilityModel,
        profiles: Vec<VersionedModelAccountingProfile>,
        audit: MutationAudit,
    ) -> Result<(), CatalogV2PersistenceError> {
        audit.require_one_of(
            &[OperationKind::ModelCreate, OperationKind::ModelImport],
            OperationTarget::PhysicalModel {
                provider_id: aggregate.root.provider_id,
                id: aggregate.root.id,
            },
            Some(aggregate.root.revision),
        )?;
        aggregate
            .validate()
            .map_err(|_| CatalogV2PersistenceError::Inconsistent)?;
        let mut scenes = std::collections::BTreeSet::new();
        for profile in &profiles {
            profile
                .validate()
                .map_err(|_| CatalogV2PersistenceError::Inconsistent)?;
            if profile.root.model_id != aggregate.root.id || !scenes.insert(profile.root.scene) {
                return Err(CatalogV2PersistenceError::InvalidBinding);
            }
        }
        let required = aggregate
            .current
            .capabilities
            .billing_scenes()
            .collect::<std::collections::BTreeSet<_>>();
        if scenes != required {
            return Err(CatalogV2PersistenceError::InvalidBinding);
        }
        let capabilities = aggregate.current.capabilities.iter().collect::<Vec<_>>();
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, no_models, {
                        use diesel_async::AsyncConnection;
                        conn.transaction(async move |conn| {
                            insert_model_root_and_version(conn, &aggregate, &capabilities).await?;
                            for profile in &profiles {
                                insert_accounting_profile_graph(conn, profile).await?;
                            }
                            append_mutation_audit!(conn, audit);
                            Ok(())
                        })
                        .await
                    })
                })
            })
            .await
    }

    #[cfg(any(test, feature = "test-support"))]
    pub async fn commit_model_with_accounting_profiles(
        database: &DatabaseRuntime,
        model_id: i64,
        plan: CapabilityModelMutationPlan,
        profiles: Vec<VersionedModelAccountingProfile>,
        now: i64,
    ) -> Result<Option<i64>, CatalogV2PersistenceError> {
        Self::commit_model_with_accounting_profiles_with_audit(
            database,
            model_id,
            plan,
            profiles,
            now,
            MutationAudit::HistoricalFixture,
        )
        .await
    }

    pub async fn commit_model_with_accounting_profiles_audited(
        database: &DatabaseRuntime,
        model_id: i64,
        plan: CapabilityModelMutationPlan,
        profiles: Vec<VersionedModelAccountingProfile>,
        now: i64,
        audit: DatabaseMutationAudit,
    ) -> Result<Option<i64>, CatalogV2PersistenceError> {
        Self::commit_model_with_accounting_profiles_with_audit(
            database,
            model_id,
            plan,
            profiles,
            now,
            MutationAudit::Required(audit),
        )
        .await
    }

    async fn commit_model_with_accounting_profiles_with_audit(
        database: &DatabaseRuntime,
        model_id: i64,
        plan: CapabilityModelMutationPlan,
        profiles: Vec<VersionedModelAccountingProfile>,
        now: i64,
        audit: MutationAudit,
    ) -> Result<Option<i64>, CatalogV2PersistenceError> {
        if let CapabilityModelMutationPlan::AppendVersion {
            new_revision,
            version,
            ..
        } = &plan
        {
            audit.require_one_of(
                &[OperationKind::ModelUpdate, OperationKind::ModelBatchUpdate],
                OperationTarget::PhysicalModel {
                    provider_id: version.provider_id,
                    id: model_id,
                },
                Some(*new_revision),
            )?;
        }
        let mut scenes = std::collections::BTreeSet::new();
        for profile in &profiles {
            profile
                .validate()
                .map_err(|_| CatalogV2PersistenceError::Inconsistent)?;
            if profile.root.model_id != model_id || !scenes.insert(profile.root.scene) {
                return Err(CatalogV2PersistenceError::InvalidBinding);
            }
        }
        if let CapabilityModelMutationPlan::AppendVersion { version, .. } = &plan
            && version.model_id != model_id
        {
            return Err(CatalogV2PersistenceError::InvalidBinding);
        }
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, no_models, {
                        use diesel_async::AsyncConnection;
                        conn.transaction(async move |conn| {
                            let version_id = match plan {
                                CapabilityModelMutationPlan::Noop => None,
                                CapabilityModelMutationPlan::AppendVersion {
                                    expected_revision,
                                    new_revision,
                                    version,
                                } => {
                                    let capabilities = version.capabilities.iter().collect::<Vec<_>>();
                                    let affected = diesel_async::RunQueryDsl::execute(
                                        diesel::sql_query("UPDATE model SET current_version_id=$1,current_public_name=$2,revision=$3,updated_at=$4 WHERE id=$5 AND provider_id=$6 AND revision=$7 AND deleted_at IS NULL")
                                            .bind::<BigInt, _>(version.id)
                                            .bind::<Text, _>(&version.public_name)
                                            .bind::<BigInt, _>(new_revision)
                                            .bind::<BigInt, _>(now)
                                            .bind::<BigInt, _>(version.model_id)
                                            .bind::<BigInt, _>(version.provider_id)
                                            .bind::<BigInt, _>(expected_revision),
                                        &mut *conn,
                                    )
                                    .await
                                    .map_err(PersistenceError::from)?;
                                    if affected != 1 {
                                        return Err(CatalogV2PersistenceError::RevisionConflict);
                                    }
                                    insert_model_version(conn, &version, &capabilities).await?;
                                    Some(version.id)
                                }
                            };
                            for profile in &profiles {
                                insert_accounting_profile_graph(conn, profile).await?;
                            }
                            if version_id.is_some() || !profiles.is_empty() {
                                if version_id.is_none() {
                                    let owner = diesel_async::RunQueryDsl::get_result::<ModelOwnerRow>(
                                        diesel::sql_query("SELECT provider_id FROM model WHERE id=$1 AND deleted_at IS NULL").bind::<BigInt,_>(model_id), &mut *conn,
                                    ).await.map_err(PersistenceError::from)?;
                                    let revision = diesel_async::RunQueryDsl::get_result::<RevisionRow>(diesel::sql_query("SELECT revision FROM model WHERE id=$1").bind::<BigInt,_>(model_id), &mut *conn).await.map_err(PersistenceError::from)?;
                                    audit.require_one_of(&[OperationKind::ModelUpdate, OperationKind::ModelBatchUpdate], OperationTarget::PhysicalModel { provider_id: owner.provider_id, id: model_id }, Some(revision.revision))?;
                                }
                                append_mutation_audit!(conn, audit);
                            }
                            Ok(version_id)
                        })
                        .await
                    })
                })
            })
            .await
    }
}

async fn insert_accounting_profile_graph<C>(
    conn: &mut C,
    aggregate: &VersionedModelAccountingProfile,
) -> Result<(), CatalogV2PersistenceError>
where
    C: diesel_async::AsyncConnection + Send,
    for<'a> &'a mut C: diesel_async::RunQueryDsl<C>,
    C::Backend: 'static
        + DieselReserveSpecialization
        + HasSqlType<BigInt>
        + HasSqlType<Binary>
        + HasSqlType<Bool>
        + HasSqlType<Text>,
    i64: ToSql<BigInt, C::Backend>,
    bool: ToSql<Bool, C::Backend>,
    str: ToSql<Text, C::Backend>,
    Vec<u8>: ToSql<Binary, C::Backend>,
    CardBindingRow: diesel::deserialize::FromSqlRow<diesel::sql_types::Untyped, C::Backend>,
    CountRow: diesel::deserialize::FromSqlRow<diesel::sql_types::Untyped, C::Backend>,
{
    validate_binding(
        conn,
        aggregate.root.model_id,
        aggregate.root.scene,
        aggregate.current.accounting_mode,
        aggregate.current.rate_card_id,
        None,
    )
    .await?;
    diesel_async::RunQueryDsl::execute(
        diesel::sql_query("INSERT INTO model_billing_profile(id,model_id,billing_scene,current_version_id,revision,created_at,updated_at) VALUES($1,$2,$3,$4,$5,$6,$7)")
            .bind::<BigInt, _>(aggregate.root.id)
            .bind::<BigInt, _>(aggregate.root.model_id)
            .bind::<Text, _>(scene_str(aggregate.root.scene))
            .bind::<BigInt, _>(aggregate.root.current_version_id)
            .bind::<BigInt, _>(aggregate.root.revision)
            .bind::<BigInt, _>(aggregate.root.created_at)
            .bind::<BigInt, _>(aggregate.root.updated_at),
        &mut *conn,
    )
    .await
    .map_err(PersistenceError::from)?;
    insert_accounting_version(conn, &aggregate.current).await
}

async fn validate_binding<C>(
    conn: &mut C,
    model_id: i64,
    scene: BillingScene,
    mode: AccountingMode,
    card_id: Option<i64>,
    previous: Option<i64>,
) -> Result<(), CatalogV2PersistenceError>
where
    C: diesel_async::AsyncConnection + Send,
    for<'a> &'a mut C: diesel_async::RunQueryDsl<C>,
    C::Backend: 'static + DieselReserveSpecialization + HasSqlType<BigInt> + HasSqlType<Text>,
    i64: ToSql<BigInt, C::Backend>,
    str: ToSql<Text, C::Backend>,
    CardBindingRow: diesel::deserialize::FromSqlRow<diesel::sql_types::Untyped, C::Backend>,
    CountRow: diesel::deserialize::FromSqlRow<diesel::sql_types::Untyped, C::Backend>,
{
    let allowed=diesel_async::RunQueryDsl::get_result::<CountRow>(diesel::sql_query("SELECT COUNT(*) AS count FROM model m JOIN model_version_capability c ON c.model_version_id=m.current_version_id WHERE m.id=$1 AND m.deleted_at IS NULL AND c.capability=$2").bind::<BigInt,_>(model_id).bind::<Text,_>(scene_str(scene)),&mut *conn).await.map_err(PersistenceError::from)?;
    if allowed.count != 1 {
        return Err(CatalogV2PersistenceError::InvalidBinding);
    }
    let target = if let Some(id) = card_id {
        let locked = diesel_async::RunQueryDsl::execute(
            diesel::sql_query("UPDATE rate_card SET revision=revision WHERE id=$1")
                .bind::<BigInt, _>(id),
            &mut *conn,
        )
        .await
        .map_err(PersistenceError::from)?;
        if locked != 1 {
            return Err(CatalogV2PersistenceError::InvalidBinding);
        }
        let row = diesel_async::RunQueryDsl::get_result::<CardBindingRow>(
            diesel::sql_query("SELECT id,billing_scene,archived_at FROM rate_card WHERE id=$1")
                .bind::<BigInt, _>(id),
            &mut *conn,
        )
        .await
        .map_err(PersistenceError::from)?;
        Some(AccountingRateCardBinding {
            id: row.id,
            scene: parse_scene(&row.billing_scene)?,
            archived: row.archived_at.is_some(),
        })
    } else {
        None
    };
    cyder_domain::model::ModelAccountingProfileDraft {
        accounting_mode: mode,
        rate_card_id: card_id,
    }
    .validate_binding(scene, previous, target)
    .map_err(|_| CatalogV2PersistenceError::InvalidBinding)
}
