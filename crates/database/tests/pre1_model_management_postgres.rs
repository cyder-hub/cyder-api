#[path = "fixtures/pre1_model_management/mod.rs"]
mod fixture;

#[tokio::test]
#[ignore = "requires dedicated loopback PostgreSQL 17 cyder_pre1_model_management_test"]
async fn postgres17_own_wallet_pricing_uses_frozen_evidence_and_user_ownership() {
    let url = fixture::dedicated_postgres_url();
    cyder_database::TestDatabase::reset_dedicated_postgres17_schema(
        &url,
        fixture::POSTGRES_DATABASE,
        "postgres",
    );
    let database = cyder_database::TestDatabase::new_postgres_source16(&url).await;
    fixture::wallet_matrix(&database).await;
    database.runtime().close_and_drain().await;
}

#[tokio::test]
#[ignore = "requires dedicated loopback PostgreSQL17 cyder_database_refactor_phase2_test"]
async fn postgres17_default_import_model_and_profile_are_atomic_without_upstream_unique_constraints()
 {
    let url = std::env::var("CYDER_TEST_POSTGRES_URL").expect("dedicated PostgreSQL URL");
    cyder_database::test_support::phase2_source28_postgres::validate_url(&url).unwrap();
    cyder_database::TestDatabase::reset_dedicated_postgres17_schema(
        &url,
        cyder_database::test_support::phase2_source28_postgres::DATABASE,
        "postgres",
    );
    let database = cyder_database::TestDatabase::new_postgres(&url).await;
    fixture::import_atomic_matrix(&database).await;
    database.runtime().close_and_drain().await;
}

#[tokio::test]
#[ignore = "requires dedicated loopback PostgreSQL17 cyder_database_refactor_phase2_test"]
async fn postgres17_batch_model_and_profile_cas_preserve_unselected_fields_and_rollback() {
    let url = std::env::var("CYDER_TEST_POSTGRES_URL").expect("dedicated PostgreSQL URL");
    cyder_database::test_support::phase2_source28_postgres::validate_url(&url).unwrap();
    cyder_database::TestDatabase::reset_dedicated_postgres17_schema(
        &url,
        cyder_database::test_support::phase2_source28_postgres::DATABASE,
        "postgres",
    );
    let database = cyder_database::TestDatabase::new_postgres(&url).await;
    fixture::batch_cas_matrix(&database).await;
    database.runtime().close_and_drain().await;
}
