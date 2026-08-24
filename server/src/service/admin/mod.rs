use std::{future::Future, sync::Arc};

use crate::service::catalog::CatalogService;
use crate::service::secret_encryption::SecretEncryptionService;

use self::api_key::ApiKeyAdminService;
use self::auth::ManagerAuthService;
use self::cost_fact::{CostFactAdminService, CostProjectionRefresher, NoopCostProjectionRefresher};
use self::model::ModelAdminService;
use self::mutation::AdminMutationRunner;
use self::promotion::PromotionAdminService;
use self::provider::ProviderAdminService;
use self::rate_card::RateCardAdminService;
use self::request_patch::RequestPatchAdminService;

pub mod api_key;
pub mod audit;
pub mod auth;
pub mod cost_fact;
pub mod model;
pub mod mutation;
pub mod promotion;
pub mod provider;
pub mod rate_card;
pub mod request_patch;

async fn await_cancellation_safe<T, F>(future: F) -> Result<T, tokio::task::JoinError>
where
    T: Send + 'static,
    F: Future<Output = T> + Send + 'static,
{
    tokio::spawn(future).await
}

// Management write paths must be owned here. Controllers may parse HTTP payloads and
// shape responses, but cache invalidation, audit emission, and write orchestration
// must stay inside service/admin to avoid owner drift back into handlers.
pub struct AdminServices {
    pub auth: Arc<ManagerAuthService>,
    pub provider: Arc<ProviderAdminService>,
    pub cost_fact: Arc<CostFactAdminService>,
    pub promotion: Arc<PromotionAdminService>,
    pub api_key: Arc<ApiKeyAdminService>,
    pub model: Arc<ModelAdminService>,
    pub request_patch: Arc<RequestPatchAdminService>,
    pub rate_card: Arc<RateCardAdminService>,
    pub secret_encryption: Arc<SecretEncryptionService>,
}

impl AdminServices {
    pub async fn new(
        catalog: Arc<CatalogService>,
        secret_encryption: Arc<SecretEncryptionService>,
    ) -> Self {
        Self::new_with_cost_projection_refresher(
            catalog,
            secret_encryption,
            Arc::new(NoopCostProjectionRefresher),
        )
        .await
    }

    pub(crate) async fn new_with_cost_projection_refresher(
        catalog: Arc<CatalogService>,
        secret_encryption: Arc<SecretEncryptionService>,
        cost_projection_refresher: Arc<dyn CostProjectionRefresher>,
    ) -> Self {
        let database = catalog.database();
        let mutation_runner = Arc::new(AdminMutationRunner::new(catalog));

        Self {
            auth: Arc::new(ManagerAuthService::new(database, Arc::clone(&secret_encryption)).await),
            provider: Arc::new(ProviderAdminService::new(
                Arc::clone(&mutation_runner),
                Arc::clone(&secret_encryption),
            )),
            cost_fact: Arc::new(CostFactAdminService::new(
                Arc::clone(&mutation_runner),
                cost_projection_refresher,
            )),
            promotion: Arc::new(PromotionAdminService::new(Arc::clone(&mutation_runner))),
            api_key: Arc::new(ApiKeyAdminService::new(
                Arc::clone(&mutation_runner),
                Arc::clone(&secret_encryption),
            )),
            model: Arc::new(ModelAdminService::new(Arc::clone(&mutation_runner))),
            request_patch: Arc::new(RequestPatchAdminService::new(Arc::clone(&mutation_runner))),
            rate_card: Arc::new(RateCardAdminService::new(Arc::clone(&mutation_runner))),
            secret_encryption,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use crate::config::{DatabaseIoConfig, SecretEncryptionConfig};
    use crate::database::test_support::TestDatabase;
    use crate::service::catalog::CatalogService;
    use crate::service::secret_encryption::SecretEncryptionService;

    use super::AdminServices;

    #[tokio::test]
    async fn admin_services_share_one_mutation_runner() {
        let database =
            TestDatabase::new_sqlite("admin-services.sqlite", 2, DatabaseIoConfig::default()).await;
        let catalog = Arc::new(CatalogService::new(database.runtime(), true).await);
        let secret_encryption = Arc::new(SecretEncryptionService::from_config(
            &SecretEncryptionConfig::default(),
        ));
        let services =
            AdminServices::new(Arc::clone(&catalog), Arc::clone(&secret_encryption)).await;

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
            services.api_key.mutation_runner(),
        ));
        assert!(Arc::ptr_eq(
            services.provider.mutation_runner(),
            services.model.mutation_runner(),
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
        assert_eq!(Arc::strong_count(&catalog), 2);
    }
}
