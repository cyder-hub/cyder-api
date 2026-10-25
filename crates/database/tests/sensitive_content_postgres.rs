#[path = "fixtures/sensitive_content/mod.rs"]
mod fixture;

use cyder_database::TestDatabase;

#[tokio::test]
#[ignore = "requires dedicated local PostgreSQL 17 cyder_sensitive_content_test"]
async fn postgres17_sensitive_content_migration_cas_envelope_and_immutable_summary() {
    let url = fixture::previous::foundation::accounting::dedicated_postgres_url(
        fixture::POSTGRES_DATABASE,
    );
    // A single dedicated target sequences each reset, avoiding parallel schema races.
    for phase in 0..9 {
        TestDatabase::reset_dedicated_postgres17_schema(
            &url,
            fixture::POSTGRES_DATABASE,
            "postgres",
        );
        let database = TestDatabase::new_postgres_source16(&url).await;
        match phase {
            0 => fixture::assert_upgrade(&database).await,
            1 => fixture::assert_rollback(&database).await,
            2 => fixture::repository::assert_repository(&database).await,
            3 => fixture::repository::assert_summary(&database).await,
            4..=6 => {
                fixture::install(&database, phase + 12).await;
                drop(fixture::start(&database).unwrap());
                assert_eq!(fixture::markers(&database).len(), 27);
                assert_eq!(
                    fixture::table_count(&database, "user_sensitive_content_policy"),
                    0
                );
            }
            7..=8 => fixture::terminal::assert_terminal(&database, phase == 7).await,
            _ => unreachable!(),
        }
        database.runtime().close_and_drain().await;
    }
    TestDatabase::reset_dedicated_postgres17_schema(&url, fixture::POSTGRES_DATABASE, "postgres");
    let generator = cyder_domain::id::IdGenerator::new(0);
    drop(cyder_database::startup::StartupDatabaseConnection::establish_with_id_generator_and_currency(&url, std::time::Duration::from_secs(5), &generator, cyder_domain::credit::AccountCurrency::Usd).unwrap());
    use diesel::{Connection, RunQueryDsl, sql_types::BigInt};
    #[derive(diesel::QueryableByName)]
    struct Count {
        #[diesel(sql_type = BigInt)]
        count: i64,
    }
    let mut conn = diesel::PgConnection::establish(&url).unwrap();
    assert_eq!(
        diesel::sql_query("SELECT COUNT(*) AS count FROM __diesel_schema_migrations")
            .get_result::<Count>(&mut conn)
            .unwrap()
            .count,
        30
    );
    assert_eq!(
        diesel::sql_query("SELECT COUNT(*) AS count FROM user_sensitive_content_policy")
            .get_result::<Count>(&mut conn)
            .unwrap()
            .count,
        0
    );
}
