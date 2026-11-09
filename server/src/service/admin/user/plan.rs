use super::*;
use cyder_database::credit_replenishment::{
    PlanRepository, PlanRepositoryError, PlanSave, PlanSnapshot, PlanToggle,
};
use cyder_domain::credit::wallet::CreditPlanInput;

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SaveUserPlanRequest {
    #[serde(deserialize_with = "required_nullable_revision")]
    pub expected_revision: Option<i64>,
    pub initial_enabled: Option<bool>,
    pub plan: CreditPlanInput,
}
fn required_nullable_revision<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> Result<Option<i64>, D::Error> {
    Option::<i64>::deserialize(d)
}

#[derive(Clone, Debug, Serialize)]
pub struct UserPlanView {
    pub user_id: i64,
    pub current_version_id: i64,
    pub revision: i64,
    pub enabled: bool,
    pub mode: cyder_domain::credit::CreditReplenishmentMode,
    pub interval: cyder_domain::credit::CreditReplenishmentInterval,
    pub timezone: String,
    pub amount_picos: String,
    pub cap_amount_picos: Option<String>,
    pub last_processed_cycle_key: Option<String>,
    pub next_scheduled_at: Option<i64>,
    pub version_created_at: i64,
    pub created_at: i64,
    pub updated_at: i64,
}
impl From<PlanSnapshot> for UserPlanView {
    fn from(snapshot: PlanSnapshot) -> Self {
        let plan = snapshot.plan;
        let version = snapshot.version;
        let rules = version.rules();
        let terms = rules.terms();
        Self {
            user_id: plan.user_id(),
            current_version_id: version.id(),
            revision: plan.revision(),
            enabled: plan.enabled(),
            mode: terms.mode(),
            interval: rules.interval(),
            timezone: rules.timezone().name().into(),
            amount_picos: terms.amount_picos().to_string(),
            cap_amount_picos: terms.cap_amount_picos().map(|n| n.to_string()),
            last_processed_cycle_key: plan.last_processed_cycle_key().map(ToString::to_string),
            next_scheduled_at: plan.next_scheduled_at(),
            version_created_at: version.created_at(),
            created_at: plan.created_at(),
            updated_at: plan.updated_at(),
        }
    }
}
enum PlanCommand {
    Save(SaveUserPlanRequest),
    Toggle {
        expected_revision: i64,
        enabled: bool,
    },
}

impl UserAdminService {
    pub async fn get_plan(&self, user_id: i64) -> Result<Option<UserPlanView>, UserAdminError> {
        UserRepository::get_root(&self.database, user_id).await?;
        Ok(PlanRepository::get(&self.database, user_id)
            .await?
            .map(Into::into))
    }
    pub(crate) async fn save_plan_audited(
        &self,
        actor: VerifiedOperationActor,
        user_id: i64,
        request: SaveUserPlanRequest,
    ) -> Result<UserPlanView, UserAdminError> {
        self.plan_command(actor, user_id, PlanCommand::Save(request))
            .await
    }
    pub(crate) async fn set_plan_enabled_audited(
        &self,
        actor: VerifiedOperationActor,
        user_id: i64,
        expected_revision: i64,
        enabled: bool,
    ) -> Result<UserPlanView, UserAdminError> {
        self.plan_command(
            actor,
            user_id,
            PlanCommand::Toggle {
                expected_revision,
                enabled,
            },
        )
        .await
    }
    async fn plan_command(
        &self,
        actor: VerifiedOperationActor,
        user_id: i64,
        command: PlanCommand,
    ) -> Result<UserPlanView, UserAdminError> {
        if actor.permission() != cyder_domain::user::UserOperation::WalletManagement {
            return Err(UserAdminError::PermissionDenied);
        }
        let kind = match &command {
            PlanCommand::Save(_) => OperationKind::UserPlanReplace,
            PlanCommand::Toggle { enabled: true, .. } => OperationKind::UserPlanEnable,
            PlanCommand::Toggle { enabled: false, .. } => OperationKind::UserPlanDisable,
        };
        self.recorded(&actor, kind, Some(user_id), move |service| async move {
            service.plan_command_owned(user_id, command).await
        })
        .await
    }

    async fn plan_command_owned(
        &self,
        user_id: i64,
        command: PlanCommand,
    ) -> Result<UserPlanView, UserAdminError> {
        let now = chrono::Utc::now().timestamp_millis();
        // Persist automatic timezone maintenance separately. A changed rule
        // version consumes plan config CAS, so an old editor must refresh;
        // rolling it back with that expected conflict would prevent recovery.
        PlanRepository::sync_timezone(&self.database, user_id, self.timezone, now).await?;

        let write = match command {
            PlanCommand::Save(request) => {
                let rules = request
                    .plan
                    .validate(self.timezone)
                    .map_err(PlanRepositoryError::from)?;
                PlanRepository::save(
                    &self.database,
                    PlanSave {
                        user_id,
                        expected_revision: request.expected_revision,
                        initial_enabled: request.initial_enabled,
                        rules,
                        now,
                    },
                )
                .await?
            }
            PlanCommand::Toggle {
                expected_revision,
                enabled,
            } => {
                PlanRepository::set_enabled(
                    &self.database,
                    PlanToggle {
                        user_id,
                        expected_revision,
                        enabled,
                        server_timezone: self.timezone,
                        now,
                    },
                )
                .await?
            }
        };
        if let Some(record) = &self.record {
            if write.changed {
                record.applied(Some(user_id), || record::plan(&write));
            } else {
                record.noop();
            }
        }
        Ok(write.snapshot.into())
    }
}
#[cfg(test)]
mod tests;
