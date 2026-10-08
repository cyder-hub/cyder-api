use super::*;
use cyder_database::operation_audit::{
    OperationAuditCursor, OperationAuditDetail, OperationAuditFilters, OperationAuditOptions,
    OperationAuditPage,
};

fn read_scope(
    actor: &VerifiedOperationActor,
) -> Result<OperationReadScope, OperationAuditServiceError> {
    if actor.permission() != UserOperation::OperationAuditRead {
        return Err(OperationAuditError::Forbidden.into());
    }
    Ok(OperationReadScope::from_verified_actor(
        actor.actor().clone(),
    ))
}
impl OperationAuditService {
    pub(crate) async fn list(
        &self,
        actor: &VerifiedOperationActor,
        filters: OperationAuditFilters,
        cursor: Option<OperationAuditCursor>,
        limit: i64,
    ) -> Result<OperationAuditPage, OperationAuditServiceError> {
        Ok(OperationAuditRepository::list(
            &self.database,
            read_scope(actor)?,
            filters,
            cursor,
            limit,
        )
        .await?)
    }
    pub(crate) async fn detail(
        &self,
        actor: &VerifiedOperationActor,
        id: OperationId,
    ) -> Result<Option<OperationAuditDetail>, OperationAuditServiceError> {
        Ok(OperationAuditRepository::detail(&self.database, read_scope(actor)?, id).await?)
    }
    pub(crate) async fn options(
        &self,
        actor: &VerifiedOperationActor,
        filters: OperationAuditFilters,
    ) -> Result<OperationAuditOptions, OperationAuditServiceError> {
        Ok(OperationAuditRepository::options(&self.database, read_scope(actor)?, filters).await?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn read_entry_actor_is_required_before_any_audit_query() {
        let db =
            crate::service::admin::model::audit_tests::current_database("audit-read-entry.sqlite")
                .await;
        let service = OperationAuditService::new(db.runtime());
        let identity = UserIdentity::try_new(7, "operator").unwrap();
        let write = VerifiedOperationActor::from_verified_identity(
            identity.clone(),
            cyder_domain::user::UserRole::Admin,
            UserOperation::ProviderManagement,
        )
        .unwrap();
        for result in [
            service
                .list(&write, OperationAuditFilters::default(), None, 50)
                .await
                .map(|_| ()),
            service
                .detail(&write, OperationId::new(1).unwrap())
                .await
                .map(|_| ()),
            service
                .options(&write, OperationAuditFilters::default())
                .await
                .map(|_| ()),
        ] {
            assert!(matches!(
                result,
                Err(OperationAuditServiceError::Domain(
                    OperationAuditError::Forbidden
                ))
            ));
        }
        let read = VerifiedOperationActor::from_verified_identity(
            identity,
            cyder_domain::user::UserRole::Manager,
            UserOperation::OperationAuditRead,
        )
        .unwrap();
        assert_eq!(
            service
                .list(&read, OperationAuditFilters::default(), None, 50)
                .await
                .unwrap()
                .total,
            0
        );
        db.runtime().close_and_drain().await;
    }
}
