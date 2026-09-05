use std::{future::Future, sync::Arc};

use crate::service::catalog::CatalogService;
use crate::service::cost_analysis::CostAnalysisTimezone;
use crate::service::fx_rate::FxRateService;
use crate::service::runtime::credit::{CreditRuntimeService, MemoryCreditRuntimeStore};
use crate::service::secret_encryption::SecretEncryptionService;

use self::api_key::ApiKeyAdminService;
use self::auth::ManagerAuthService;
use self::cost_fact::CostFactAdminService;
use self::credit_account::CreditAccountAdminService;
use self::fx_rate::FxRateAdminService;
use self::lifecycle::LifecycleAdminService;
use self::logical_model::LogicalModelAdminService;
use self::model::ModelAdminService;
use self::mutation::AdminMutationRunner;
use self::promotion::PromotionAdminService;
use self::provider::ProviderAdminService;
use self::rate_card::RateCardAdminService;
use self::request_patch::RequestPatchAdminService;
use self::request_record::RequestRecordReadService;
use self::transform_diagnostics::TransformDiagnosticsAdminService;

pub mod api_key;
pub mod auth;
pub mod cost_fact;
pub mod credit_account;
pub mod event;
pub mod fx_rate;
pub mod lifecycle;
pub mod logical_model;
pub mod model;
pub mod mutation;
pub mod portable_config;
pub mod promotion;
pub mod provider;
pub mod rate_card;
pub mod request_patch;
pub mod request_record;
pub mod transform_diagnostics;

async fn await_cancellation_safe<T, F>(future: F) -> Result<T, tokio::task::JoinError>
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
    pub auth: Arc<ManagerAuthService>,
    pub provider: Arc<ProviderAdminService>,
    pub cost_fact: Arc<CostFactAdminService>,
    pub fx_rate: Arc<FxRateAdminService>,
    pub credit_account: Arc<CreditAccountAdminService>,
    pub promotion: Arc<PromotionAdminService>,
    pub api_key: Arc<ApiKeyAdminService>,
    pub logical_model: Arc<LogicalModelAdminService>,
    pub lifecycle: Arc<LifecycleAdminService>,
    pub model: Arc<ModelAdminService>,
    pub request_patch: Arc<RequestPatchAdminService>,
    pub request_record: Arc<RequestRecordReadService>,
    pub transform_diagnostics: Arc<TransformDiagnosticsAdminService>,
    pub rate_card: Arc<RateCardAdminService>,
    pub secret_encryption: Arc<SecretEncryptionService>,
    pub portable_config: Arc<portable_config::PortableConfigExportService>,
    pub portable_config_preview: Arc<portable_config::PortableConfigPreviewService>,
    pub portable_config_apply: Arc<portable_config::PortableConfigApplyService>,
}

impl AdminServices {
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

    pub async fn new_with_credit_runtime(
        catalog: Arc<CatalogService>,
        secret_encryption: Arc<SecretEncryptionService>,
        fx_rate: Arc<FxRateService>,
        timezone: CostAnalysisTimezone,
        credit_runtime: Arc<CreditRuntimeService>,
    ) -> Self {
        let database = catalog.database();
        let mutation_runner = Arc::new(AdminMutationRunner::new(catalog));
        let portable_config_crypto = Arc::new(portable_config::PortableConfigCrypto::new());
        let portable_config = Arc::new(
            portable_config::PortableConfigExportService::new_with_crypto(
                Arc::clone(&database),
                Arc::clone(&secret_encryption),
                Arc::clone(&portable_config_crypto),
            ),
        );
        let portable_config_apply = Arc::new(portable_config::PortableConfigApplyService::new(
            Arc::clone(&database),
            Arc::clone(&secret_encryption),
            portable_config.crypto(),
            Arc::clone(database.id_generator()),
        ));

        Self {
            auth: Arc::new(
                ManagerAuthService::new(Arc::clone(&database), Arc::clone(&secret_encryption))
                    .await,
            ),
            provider: Arc::new(ProviderAdminService::new(
                Arc::clone(&mutation_runner),
                Arc::clone(&secret_encryption),
            )),
            cost_fact: Arc::new(CostFactAdminService::new(Arc::clone(&mutation_runner))),
            fx_rate: Arc::new(FxRateAdminService::new(
                Arc::clone(&mutation_runner),
                fx_rate,
                timezone,
            )),
            credit_account: Arc::new(CreditAccountAdminService::new(
                Arc::clone(&mutation_runner),
                timezone.timezone(),
                Arc::clone(&credit_runtime),
            )),
            promotion: Arc::new(PromotionAdminService::new(Arc::clone(&mutation_runner))),
            api_key: Arc::new(ApiKeyAdminService::new(
                Arc::clone(&mutation_runner),
                Arc::clone(&secret_encryption),
                timezone.timezone(),
                credit_runtime,
            )),
            logical_model: Arc::new(LogicalModelAdminService::new(Arc::clone(&mutation_runner))),
            lifecycle: Arc::new(LifecycleAdminService::new(Arc::clone(&mutation_runner))),
            model: Arc::new(ModelAdminService::new(Arc::clone(&mutation_runner))),
            request_patch: Arc::new(RequestPatchAdminService::new(Arc::clone(&mutation_runner))),
            request_record: Arc::new(RequestRecordReadService::new(Arc::clone(&database))),
            transform_diagnostics: Arc::new(TransformDiagnosticsAdminService::new(Arc::clone(
                &database,
            ))),
            rate_card: Arc::new(RateCardAdminService::new(Arc::clone(&mutation_runner))),
            portable_config_preview: Arc::new(portable_config::PortableConfigPreviewService::new(
                Arc::clone(&database),
                portable_config.crypto(),
            )),
            portable_config,
            portable_config_apply,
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
            services.promotion.mutation_runner(),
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
            services.logical_model.mutation_runner(),
        ));
        assert!(Arc::ptr_eq(
            services.provider.mutation_runner(),
            services.lifecycle.mutation_runner(),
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
        assert_eq!(Arc::strong_count(&catalog), 2);
    }
}
