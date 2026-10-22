pub(crate) mod audit;
use std::{future::Future, sync::Arc};

#[cfg(not(test))]
use crate::service::auth::AuthService;
use crate::service::catalog::CatalogService;
use crate::service::cost_analysis::CostAnalysisTimezone;
use crate::service::fx_rate::FxRateService;
use crate::service::runtime::credit::{CreditRuntimeService, MemoryCreditRuntimeStore};
use crate::service::runtime::user_governance::UserGovernanceService;
use crate::service::secret_encryption::SecretEncryptionService;

#[cfg(test)]
use self::api_key::ApiKeyAdminService;
#[cfg(test)]
use self::auth::ManagerAuthService;
use self::cost_fact::CostFactAdminService;
#[cfg(test)]
use self::credit_account::CreditAccountAdminService;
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
use self::transform_diagnostics::TransformDiagnosticsAdminService;
use self::user::UserAdminService;

#[cfg(test)]
pub mod api_key;
#[cfg(test)]
pub mod auth;
pub mod cost_fact;
#[cfg(test)]
pub mod credit_account;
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
pub mod request_patch;
pub mod request_record;
pub mod transform_diagnostics;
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
    #[cfg(test)]
    pub auth: Arc<ManagerAuthService>,
    // The retired Manager auth service is only compiled for frozen historical
    // tests. Its Source database must never be added to the Current schema.
    #[cfg(test)]
    _historical_auth_database: cyder_database::TestDatabase,
    pub provider: Arc<ProviderAdminService>,
    pub cost_fact: Arc<CostFactAdminService>,
    pub fx_rate: Arc<FxRateAdminService>,
    #[cfg(test)]
    pub credit_account: Arc<CreditAccountAdminService>,
    #[cfg(test)]
    pub api_key: Arc<ApiKeyAdminService>,
    pub user: Arc<UserAdminService>,
    pub logical_model: Arc<LogicalModelAdminService>,
    pub model: Arc<ModelAdminService>,
    pub model_diagnostics: Arc<ModelDiagnosticsAdminService>,
    pub rate_card: Arc<RateCardAdminService>,
    pub pricing_schedule: Arc<PricingScheduleAdminService>,
    pub request_patch: Arc<RequestPatchAdminService>,
    pub request_record: Arc<RequestRecordReadService>,
    pub transform_diagnostics: Arc<TransformDiagnosticsAdminService>,
    pub secret_encryption: Arc<SecretEncryptionService>,
}

impl AdminServices {
    #[cfg(test)]
    pub(crate) fn replace_historical_auth_for_test(
        &mut self,
        database: cyder_database::TestDatabase,
        auth: Arc<ManagerAuthService>,
    ) {
        self.auth = auth;
        self._historical_auth_database = database;
    }

    #[cfg(test)]
    pub async fn new(
        catalog: Arc<CatalogService>,
        secret_encryption: Arc<SecretEncryptionService>,
        fx_rate: Arc<FxRateService>,
        timezone: CostAnalysisTimezone,
    ) -> Self {
        let credit_runtime = Arc::new(CreditRuntimeService::new(
            catalog.database(),
            Arc::new(MemoryCreditRuntimeStore::default()),
        ));
        Self::new_with_credit_runtime(
            catalog,
            secret_encryption,
            fx_rate,
            timezone,
            credit_runtime,
        )
        .await
    }

    #[cfg(test)]
    pub async fn new_with_credit_runtime(
        catalog: Arc<CatalogService>,
        secret_encryption: Arc<SecretEncryptionService>,
        fx_rate: Arc<FxRateService>,
        timezone: CostAnalysisTimezone,
        credit_runtime: Arc<CreditRuntimeService>,
    ) -> Self {
        let database = catalog.database();
        let user_governance = Arc::new(
            UserGovernanceService::new_memory(Arc::clone(&database))
                .with_timezone(timezone.timezone()),
        );
        Self::new_with_runtimes(
            catalog,
            secret_encryption,
            fx_rate,
            timezone,
            credit_runtime,
            user_governance,
            Arc::new(crate::service::operation_audit::OperationAuditService::new(
                database,
            )),
        )
        .await
    }

    pub async fn new_with_runtimes(
        catalog: Arc<CatalogService>,
        secret_encryption: Arc<SecretEncryptionService>,
        fx_rate: Arc<FxRateService>,
        timezone: CostAnalysisTimezone,
        credit_runtime: Arc<CreditRuntimeService>,
        user_governance: Arc<UserGovernanceService>,
        operation_audit: Arc<crate::service::operation_audit::OperationAuditService>,
        #[cfg(not(test))] auth: Arc<AuthService>,
    ) -> Self {
        let database = catalog.database();
        let mutation_runner = Arc::new(AdminMutationRunner::new_with_operation_audit(
            Arc::clone(&catalog),
            operation_audit,
        ));
        #[cfg(test)]
        let historical_auth_database =
            cyder_database::TestDatabase::new_sqlite_default("historical-manager-auth.sqlite")
                .await;
        Self {
            operation_audit: Arc::clone(mutation_runner.operation_audit()),
            #[cfg(test)]
            auth: Arc::new(
                ManagerAuthService::new(
                    historical_auth_database.runtime(),
                    Arc::clone(&secret_encryption),
                )
                .await,
            ),
            #[cfg(test)]
            _historical_auth_database: historical_auth_database,
            provider: Arc::new(ProviderAdminService::new(
                Arc::clone(&mutation_runner),
                Arc::clone(&secret_encryption),
            )),
            cost_fact: Arc::new(CostFactAdminService::new(Arc::clone(&mutation_runner))),
            fx_rate: Arc::new(FxRateAdminService::new(
                Arc::clone(&mutation_runner),
                fx_rate,
            )),
            #[cfg(test)]
            credit_account: Arc::new(CreditAccountAdminService::new(
                Arc::clone(&mutation_runner),
                timezone.timezone(),
                Arc::clone(&credit_runtime),
            )),
            #[cfg(test)]
            api_key: Arc::new(ApiKeyAdminService::new(
                Arc::clone(&mutation_runner),
                Arc::clone(&secret_encryption),
                timezone.timezone(),
                Arc::clone(&credit_runtime),
            )),
            user: Arc::new(UserAdminService::new(
                Arc::clone(&database),
                catalog,
                user_governance,
                credit_runtime,
                Arc::clone(&secret_encryption),
                timezone.timezone(),
                Arc::clone(mutation_runner.operation_audit()),
                #[cfg(not(test))]
                auth,
            )),
            logical_model: Arc::new(LogicalModelAdminService::new(Arc::clone(&mutation_runner))),
            model: Arc::new(ModelAdminService::new(Arc::clone(&mutation_runner))),
            model_diagnostics: Arc::new(ModelDiagnosticsAdminService::new(Arc::clone(
                &mutation_runner,
            ))),
            rate_card: Arc::new(RateCardAdminService::new(Arc::clone(&mutation_runner))),
            pricing_schedule: Arc::new(PricingScheduleAdminService::new(Arc::clone(
                &mutation_runner,
            ))),
            request_patch: Arc::new(RequestPatchAdminService::new(Arc::clone(&mutation_runner))),
            request_record: Arc::new(RequestRecordReadService::new(
                Arc::clone(&database),
                Arc::clone(mutation_runner.operation_audit()),
            )),
            transform_diagnostics: Arc::new(TransformDiagnosticsAdminService::new(Arc::clone(
                &database,
            ))),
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
            services.credit_account.mutation_runner(),
        ));
        assert!(Arc::ptr_eq(
            services.provider.mutation_runner(),
            services.api_key.mutation_runner(),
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
        assert!(Arc::ptr_eq(
            services.api_key.secret_encryption(),
            &secret_encryption,
        ));
        assert!(Arc::ptr_eq(
            services.auth.secret_encryption(),
            &secret_encryption,
        ));
        assert!(Arc::ptr_eq(
            services.transform_diagnostics.database(),
            &catalog.database(),
        ));
        assert_eq!(Arc::strong_count(&catalog), 3);
    }
}
