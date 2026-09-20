use super::*;

#[test]
fn generated_api_key_secret_uses_the_current_credential_contract() {
    let secret = generate_api_key_secret();
    assert!(!secret.is_empty());
}

#[tokio::test]
async fn explicit_api_key_secret_rejects_only_an_empty_value() {
    let database = cyder_database::test_support::TestDatabase::new_sqlite_default(
        "explicit-api-key-secret-validation.sqlite",
    )
    .await;
    let catalog = std::sync::Arc::new(
        crate::service::catalog::CatalogService::new(database.runtime(), true).await,
    );
    let encryption = std::sync::Arc::new(
        crate::service::secret_encryption::SecretEncryptionService::from_config(
            &crate::config::SecretEncryptionConfig::default(),
        ),
    );
    let fx_rate = std::sync::Arc::new(crate::service::fx_rate::FxRateService::new(
        database.runtime(),
        std::sync::Arc::new(reqwest::Client::new()),
    ));
    let services = crate::service::admin::AdminServices::new(
        catalog,
        encryption,
        fx_rate,
        crate::service::cost_analysis::CostAnalysisTimezone::parse("UTC").unwrap(),
    )
    .await;

    assert!(matches!(
        services.api_key.set_api_key_secret(1, String::new()).await,
        Err(ApiKeyAdminError::InvalidSecret(_))
    ));
}
