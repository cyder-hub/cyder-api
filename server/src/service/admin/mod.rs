pub(crate) use std::{future::Future, sync::Arc};

use crate::service::auth::AuthService;
use crate::service::catalog::CatalogService;
use crate::service::cost_analysis::CostAnalysisTimezone;
use crate::service::fx_rate::FxRateService;
use crate::service::runtime::user_governance::UserGovernanceService;
use crate::service::secret_encryption::SecretEncryptionService;

use self::cost_fact::CostFactAdminService;
use self::fx_rate::FxRateAdminService;
use self::logical_model::LogicalModelAdminService;
use self::model::ModelAdminService;
use self::model_diagnostics::ModelDiagnosticsAdminService;
use self::mutation::AdminMutationRunner;
use self::pricing_schedule::PricingScheduleAdminService;
use self::provider::ProviderAdminService;
use self::rate_card::RateCardAdminService;
use self::request_patch::RequestPatchAdminService;
use self::request_record::RequestRecordReadService;
use self::user::UserAdminService;

pub mod cost_fact;
pub mod event;
pub mod fx_rate;
pub mod logical_model;
pub mod model;
pub mod model_diagnostics;
pub mod mutation;
pub mod pricing_schedule;

#[cfg(test)]
mod pricing_audit_tests;
pub mod provider;
pub mod rate_card;
#[cfg(test)]
mod record_tests;
pub mod request_patch;
pub mod request_record;
pub mod user;
pub(crate) mod user_group;

pub(in crate::service) async fn await_cancellation_safe<T, F>(
    future: F,
) -> Result<T, tokio::task::JoinError>
where
    T: Send + 'static,
    F: Future<Output = T> + Send + 'static,
{
    tokio::spawn(future).await
}

// Management write paths must be owned here. Controllers may parse HTTP payloads and
// shape responses, but cache invalidation, mutation event emission, and write orchestration
// must stay inside service/admin to avoid owner drift back into handlers.
pub struct AdminServices {
    pub(crate) operation_audit: Arc<crate::service::operation_audit::OperationAuditService>,
    pub provider: Arc<ProviderAdminService>,
    pub cost_fact: Arc<CostFactAdminService>,
    pub fx_rate: Arc<FxRateAdminService>,
    pub(crate) user: Arc<UserAdminService>,
    pub(crate) logical_model: Arc<LogicalModelAdminService>,
    pub model: Arc<ModelAdminService>,
    pub model_diagnostics: Arc<ModelDiagnosticsAdminService>,
    pub rate_card: Arc<RateCardAdminService>,
    pub pricing_schedule: Arc<PricingScheduleAdminService>,
    pub request_patch: Arc<RequestPatchAdminService>,
    pub request_record: Arc<RequestRecordReadService>,
    pub secret_encryption: Arc<SecretEncryptionService>,
}

impl AdminServices {
    #[cfg(test)]
    pub async fn new(
        catalog: Arc<CatalogService>,
        secret_encryption: Arc<SecretEncryptionService>,
        fx_rate: Arc<FxRateService>,
        timezone: CostAnalysisTimezone,
    ) -> Self {
        let database = catalog.database();
        let user_governance = Arc::new(
            UserGovernanceService::new_memory(Arc::clone(&database))
                .with_timezone(timezone.timezone()),
        );
        let auth = Arc::new(AuthService::new(
            Arc::clone(&database),
            cyder_domain::credit::AccountCurrency::Usd,
            Arc::new(|_| Box::pin(async { Ok(()) })),
            b"native-admin-test-jwt-root-secret-at-least-32-bytes",
            Arc::clone(&secret_encryption),
        ));
        Self::new_with_runtimes(
            catalog,
            secret_encryption,
            fx_rate,
            timezone,
            user_governance,
            Arc::new(crate::service::operation_audit::OperationAuditService::new(
                database,
            )),
            auth,
        )
        .await
    }

    pub(crate) async fn new_with_runtimes(
        catalog: Arc<CatalogService>,
        secret_encryption: Arc<SecretEncryptionService>,
        fx_rate: Arc<FxRateService>,
        timezone: CostAnalysisTimezone,
        user_governance: Arc<UserGovernanceService>,
        operation_audit: Arc<crate::service::operation_audit::OperationAuditService>,
        auth: Arc<AuthService>,
    ) -> Self {
        let database = catalog.database();
        let mutation_runner = Arc::new(AdminMutationRunner::new_with_operation_records(
            Arc::clone(&catalog),
            Arc::clone(&operation_audit),
        ));
        Self {
            operation_audit: Arc::clone(&operation_audit),
            provider: Arc::new(ProviderAdminService::new(
                Arc::clone(&mutation_runner),
                Arc::clone(&secret_encryption),
            )),
            cost_fact: Arc::new(CostFactAdminService::new(Arc::clone(&mutation_runner))),
            fx_rate: Arc::new(FxRateAdminService::new(
                Arc::clone(&mutation_runner),
                fx_rate,
            )),
            user: Arc::new(
                UserAdminService::new(
                    Arc::clone(&database),
                    catalog,
                    user_governance,
                    Arc::clone(&secret_encryption),
                    timezone.timezone(),
                    auth,
                )
                .with_operation_records(Arc::clone(&operation_audit)),
            ),
            logical_model: Arc::new(LogicalModelAdminService::new(Arc::clone(&mutation_runner))),
            model: Arc::new(ModelAdminService::new(Arc::clone(&mutation_runner))),
            model_diagnostics: Arc::new(ModelDiagnosticsAdminService::new(
                Arc::clone(&mutation_runner),
                operation_audit,
            )),
            rate_card: Arc::new(RateCardAdminService::new(Arc::clone(&mutation_runner))),
            pricing_schedule: Arc::new(PricingScheduleAdminService::new(Arc::clone(
                &mutation_runner,
            ))),
            request_patch: Arc::new(RequestPatchAdminService::new(Arc::clone(&mutation_runner))),
            request_record: Arc::new(RequestRecordReadService::new(Arc::clone(&database))),
            secret_encryption,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use crate::config::{DatabaseIoConfig, SecretEncryptionConfig};
    use crate::service::catalog::CatalogService;
    use crate::service::secret_encryption::SecretEncryptionService;
    use cyder_database::test_support::TestDatabase;

    use super::AdminServices;

    #[tokio::test]
    async fn admin_services_share_one_mutation_runner() {
        let database =
            TestDatabase::new_sqlite("admin-services.sqlite", 2, DatabaseIoConfig::default()).await;
        let catalog = Arc::new(CatalogService::new(database.runtime(), true).await);
        let secret_encryption = Arc::new(SecretEncryptionService::from_config(
            &SecretEncryptionConfig::default(),
        ));
        let fx_rate = Arc::new(crate::service::fx_rate::FxRateService::new(
            database.runtime(),
            Arc::new(reqwest::Client::new()),
        ));
        let services = AdminServices::new(
            Arc::clone(&catalog),
            Arc::clone(&secret_encryption),
            fx_rate,
            crate::service::cost_analysis::CostAnalysisTimezone::parse("UTC").unwrap(),
        )
        .await;

        assert!(Arc::ptr_eq(
            services.provider.mutation_runner(),
            services.cost_fact.mutation_runner(),
        ));
        assert!(Arc::ptr_eq(
            services.provider.mutation_runner(),
            services.fx_rate.mutation_runner(),
        ));
        assert!(Arc::ptr_eq(
            services.provider.mutation_runner(),
            services.fx_rate.mutation_runner(),
        ));
        assert!(Arc::ptr_eq(
            services.provider.mutation_runner(),
            services.model.mutation_runner(),
        ));
        assert!(Arc::ptr_eq(
            services.provider.mutation_runner(),
            services.model_diagnostics.mutation_runner(),
        ));
        assert!(Arc::ptr_eq(
            services.provider.mutation_runner(),
            services.logical_model.mutation_runner(),
        ));
        assert!(Arc::ptr_eq(
            services.provider.mutation_runner(),
            services.request_patch.mutation_runner(),
        ));
        assert!(Arc::ptr_eq(
            services.provider.mutation_runner(),
            services.rate_card.mutation_runner(),
        ));
        assert!(Arc::ptr_eq(&services.secret_encryption, &secret_encryption,));
        assert_eq!(Arc::strong_count(&catalog), 3);
    }
}
