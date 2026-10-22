//! Shipped Source28 relational reference/audit checks for frozen fixtures only.
//! Native deletion keeps JSON references and the Writer model lock.
use super::*;

pub struct Source28AdjustmentRepository;
impl Source28AdjustmentRepository {
    pub async fn delete_adjustment(
        database: &DatabaseRuntime,
        adjustment_id: i64,
        now: i64,
    ) -> Result<(), CatalogV2PersistenceError> {
        Self::delete_adjustment_with_audit(
            database,
            adjustment_id,
            now,
            MutationAudit::HistoricalFixture,
        )
        .await
    }

    pub async fn delete_adjustment_audited(
        database: &DatabaseRuntime,
        adjustment_id: i64,
        now: i64,
        audit: DatabaseMutationAudit,
    ) -> Result<(), CatalogV2PersistenceError> {
        Self::delete_adjustment_with_audit(
            database,
            adjustment_id,
            now,
            MutationAudit::Required(audit),
        )
        .await
    }

    async fn delete_adjustment_with_audit(
        database: &DatabaseRuntime,
        adjustment_id: i64,
        now: i64,
        audit: MutationAudit,
    ) -> Result<(), CatalogV2PersistenceError> {
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, no_models, {
                        use diesel_async::AsyncConnection;
                        conn.transaction(async move |conn| {
let locked=diesel_async::RunQueryDsl::execute(diesel::sql_query("UPDATE model SET revision=revision WHERE id=(SELECT model_id FROM pricing_adjustment WHERE id=$1)").bind::<BigInt,_>(adjustment_id),&mut *conn).await.map_err(PersistenceError::from)?;
if locked!=1{return Err(CatalogV2PersistenceError::InvalidBinding);}
let actual = diesel_async::RunQueryDsl::get_result::<AdjustmentRow>(diesel::sql_query("SELECT id,model_id,name,description,factor_ppm,starts_at,ends_at,stopped_at,created_at FROM pricing_adjustment WHERE id=$1").bind::<BigInt,_>(adjustment_id), &mut *conn).await.optional().map_err(PersistenceError::from)?.ok_or(CatalogV2PersistenceError::InvalidBinding)?;
                        let affected = diesel_async::RunQueryDsl::execute(
                            diesel::sql_query(
                                "DELETE FROM pricing_adjustment WHERE id=$1 AND starts_at>$2 AND stopped_at IS NULL AND NOT EXISTS (SELECT 1 FROM cost_component WHERE pricing_adjustment_id=$1)",
                            )
                            .bind::<BigInt, _>(adjustment_id)
                            .bind::<BigInt, _>(now),
                            &mut *conn,
                        )
                        .await
                        .map_err(PersistenceError::from)?;
                        if affected != 1 { return Err(CatalogV2PersistenceError::InvalidBinding); }
                        audit.require(OperationKind::PricingAdjustmentDelete, OperationTarget::PricingAdjustment { model_id: actual.model_id, id: adjustment_id }, None)?;
                        audit.require_summary(&(AuditSummary::Pricing { version_id: None, factor_ppm: Some(u32::try_from(actual.factor_ppm).map_err(|_| CatalogV2PersistenceError::Inconsistent)?), currency: None, effective_from: Some(actual.starts_at) }))?;
                        append_mutation_audit!(conn, audit);
                        Ok(())
                        }).await
                    })
                })
            })
            .await
    }
}
