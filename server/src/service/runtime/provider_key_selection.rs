use async_trait::async_trait;
use rand::{Rng, rng};
use std::collections::HashMap;
use std::sync::{Arc, Weak};

use crate::service::app_state::AppStoreError;
use crate::service::cache::types::CacheProviderKey;
use crate::service::catalog::CatalogService;
use cyder_domain::channel::ChannelCredentialForm;
use cyder_domain::enums::ProviderApiKeyMode;

mod redis_cursor_store;

pub use redis_cursor_store::RedisProviderKeyCursorStore;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GroupItemSelectionStrategy {
    Random,
    Queue,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProviderKeySelectionFailure {
    NoEnabledKey,
    RuntimeStateUnavailable,
}

#[derive(Debug)]
pub enum ProviderKeySelectionOutcome {
    Selected {
        strategy: GroupItemSelectionStrategy,
        eligible_count: u32,
        selected_key: Arc<CacheProviderKey>,
    },
    Failed {
        strategy: GroupItemSelectionStrategy,
        eligible_count: u32,
        failure: ProviderKeySelectionFailure,
    },
}

impl From<ProviderApiKeyMode> for GroupItemSelectionStrategy {
    fn from(value: ProviderApiKeyMode) -> Self {
        match value {
            ProviderApiKeyMode::Queue => GroupItemSelectionStrategy::Queue,
            ProviderApiKeyMode::Random => GroupItemSelectionStrategy::Random,
        }
    }
}

#[async_trait]
pub trait ProviderKeyCursorStore: Send + Sync {
    async fn next_queue_index(
        &self,
        provider_id: i64,
        key_count: usize,
    ) -> Result<usize, AppStoreError>;

    async fn reset_provider_cursor(&self, provider_id: i64) -> Result<(), AppStoreError>;
}

/// Single-instance default and dev/test backend; not a multi-instance correctness backend.
#[derive(Default)]
pub struct MemoryProviderKeyCursorStore {
    inner: tokio::sync::Mutex<HashMap<i64, usize>>,
}

impl MemoryProviderKeyCursorStore {
    fn advance_queue_cursor(
        state: &mut HashMap<i64, usize>,
        provider_id: i64,
        key_count: usize,
    ) -> usize {
        let next_slot = state.entry(provider_id).or_insert(0);
        let selected_index = *next_slot % key_count;
        *next_slot = (selected_index + 1) % key_count;
        selected_index
    }
}

#[async_trait]
impl ProviderKeyCursorStore for MemoryProviderKeyCursorStore {
    async fn next_queue_index(
        &self,
        provider_id: i64,
        key_count: usize,
    ) -> Result<usize, AppStoreError> {
        if key_count == 0 {
            return Err(AppStoreError::CacheError(
                "provider key cursor requires at least one key".to_string(),
            ));
        }

        let mut state = self.inner.lock().await;
        Ok(Self::advance_queue_cursor(
            &mut state,
            provider_id,
            key_count,
        ))
    }

    async fn reset_provider_cursor(&self, provider_id: i64) -> Result<(), AppStoreError> {
        self.inner.lock().await.remove(&provider_id);
        Ok(())
    }
}

pub struct ProviderKeySelector {
    catalog: Arc<CatalogService>,
    queue_cursor_store: Arc<dyn ProviderKeyCursorStore>,
}

impl ProviderKeySelector {
    pub async fn new(
        catalog: Arc<CatalogService>,
        queue_cursor_store: Arc<dyn ProviderKeyCursorStore>,
    ) -> Arc<Self> {
        let selector = Arc::new(Self {
            catalog,
            queue_cursor_store,
        });
        selector.install_invalidation_hook().await;
        selector
    }

    pub async fn new_memory(catalog: Arc<CatalogService>) -> Arc<Self> {
        Self::new(
            catalog,
            Arc::new(MemoryProviderKeyCursorStore::default()) as Arc<dyn ProviderKeyCursorStore>,
        )
        .await
    }

    async fn install_invalidation_hook(self: &Arc<Self>) {
        let selector: Weak<Self> = Arc::downgrade(self);
        self.catalog
            .set_provider_api_keys_invalidation_hook(Arc::new(move |provider_id| {
                let selector = selector.upgrade();
                Box::pin(async move {
                    if let Some(selector) = selector {
                        selector.reset_provider_cursor(provider_id).await
                    } else {
                        Ok(())
                    }
                })
            }))
            .await;
    }

    pub async fn select_provider_key(
        &self,
        provider_id: i64,
        required_credential_form: ChannelCredentialForm,
        strategy: GroupItemSelectionStrategy,
    ) -> ProviderKeySelectionOutcome {
        let keys = match self.catalog.get_provider_api_keys(provider_id).await {
            Ok(keys) => keys,
            Err(_) => {
                return ProviderKeySelectionOutcome::Failed {
                    strategy,
                    eligible_count: 0,
                    failure: ProviderKeySelectionFailure::RuntimeStateUnavailable,
                };
            }
        };
        let keys = keys
            .iter()
            .filter(|key| key.credential_form == required_credential_form)
            .cloned()
            .collect::<Vec<_>>();
        let eligible_count = u32::try_from(keys.len()).unwrap_or(u32::MAX);

        match keys.len() {
            0 => ProviderKeySelectionOutcome::Failed {
                strategy,
                eligible_count,
                failure: ProviderKeySelectionFailure::NoEnabledKey,
            },
            1 => ProviderKeySelectionOutcome::Selected {
                strategy,
                eligible_count,
                selected_key: Arc::new(
                    keys.first()
                        .cloned()
                        .expect("singleton Provider Key snapshot must have one key"),
                ),
            },
            _ => match strategy {
                GroupItemSelectionStrategy::Queue => {
                    let index = match self
                        .queue_cursor_store
                        .next_queue_index(provider_id, keys.len())
                        .await
                    {
                        Ok(index) => index,
                        Err(_) => {
                            return ProviderKeySelectionOutcome::Failed {
                                strategy,
                                eligible_count,
                                failure: ProviderKeySelectionFailure::RuntimeStateUnavailable,
                            };
                        }
                    };
                    match keys.get(index).cloned() {
                        Some(selected_key) => ProviderKeySelectionOutcome::Selected {
                            strategy,
                            eligible_count,
                            selected_key: Arc::new(selected_key),
                        },
                        None => ProviderKeySelectionOutcome::Failed {
                            strategy,
                            eligible_count,
                            failure: ProviderKeySelectionFailure::RuntimeStateUnavailable,
                        },
                    }
                }
                GroupItemSelectionStrategy::Random => {
                    let index = Self::random_index(keys.len());
                    ProviderKeySelectionOutcome::Selected {
                        strategy,
                        eligible_count,
                        selected_key: Arc::new(
                            keys.get(index)
                                .cloned()
                                .expect("random index must address the Provider Key snapshot"),
                        ),
                    }
                }
            },
        }
    }

    pub async fn reset_provider_cursor(&self, provider_id: i64) -> Result<(), AppStoreError> {
        self.queue_cursor_store
            .reset_provider_cursor(provider_id)
            .await
    }

    fn random_index(key_count: usize) -> usize {
        rng().random_range(0..key_count)
    }
}

#[cfg(test)]
mod contract_tests;

#[cfg(test)]
mod tests {
    use super::GroupItemSelectionStrategy;
    use crate::config::DatabaseIoConfig;
    use crate::service::catalog::CatalogService;
    use cyder_database::test_support::TestDatabase;
    use cyder_domain::enums::ProviderApiKeyMode;
    use std::sync::Arc;

    #[test]
    fn provider_api_key_mode_maps_to_runtime_strategy() {
        assert_eq!(
            GroupItemSelectionStrategy::from(ProviderApiKeyMode::Queue),
            GroupItemSelectionStrategy::Queue
        );
        assert_eq!(
            GroupItemSelectionStrategy::from(ProviderApiKeyMode::Random),
            GroupItemSelectionStrategy::Random
        );
    }

    #[tokio::test]
    async fn invalidation_hook_does_not_retain_selector() {
        let database = TestDatabase::new_sqlite(
            "provider-selector-retention.sqlite",
            2,
            DatabaseIoConfig::default(),
        )
        .await;
        let catalog = Arc::new(CatalogService::new(database.runtime(), true).await);
        let selector = super::ProviderKeySelector::new_memory(Arc::clone(&catalog)).await;
        let weak_selector = Arc::downgrade(&selector);

        assert_eq!(Arc::strong_count(&selector), 1);
        assert_eq!(Arc::strong_count(&catalog), 2);

        drop(selector);

        assert!(weak_selector.upgrade().is_none());
        assert_eq!(Arc::strong_count(&catalog), 1);
    }
}
