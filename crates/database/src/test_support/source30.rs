//! Independent no-tool Source30: actual native V22 at29, then actual native V23 at30.
use super::{TestDatabase, phase2_terminal, phase3_preparation, phase3_terminal};
use crate::{terminal_v22::TerminalStoreV22, terminal_v23::TerminalStoreV23};
use cyder_domain::{
    cost::accounting::AccountingMode,
    request_evidence::{TransformPhase, TransformReasonCode, TransformSemanticUnit, v23::*},
};
use diesel::{Connection, PgConnection, SqliteConnection};
use std::num::NonZeroU64;

pub const POSTGRES_DATABASE: &str = "cyder_request_evidence_v24_test";
pub const AT: i64 = 1_800_000_000_000;
pub fn validate_postgres_url(url: &str) -> Result<(), String> {
    let prefix = url
        .strip_suffix(&format!("/{POSTGRES_DATABASE}"))
        .ok_or_else(|| "V24 requires its dedicated named database".to_owned())?;
    TestDatabase::validate_phase1_postgres_url(&format!(
        "{prefix}/cyder_database_refactor_phase1_test"
    ))
}
pub fn reset_postgres(url: &str) -> PgConnection {
    validate_postgres_url(url).unwrap();
    TestDatabase::reset_dedicated_postgres17_schema(url, POSTGRES_DATABASE, "postgres");
    PgConnection::establish(url).unwrap()
}
pub async fn empty_sqlite(file: &str) -> TestDatabase {
    let db = super::source29::empty_sqlite(file).await;
    phase3_preparation::migrate_sqlite(
        &mut SqliteConnection::establish(db.database_url()).unwrap(),
        AT,
        phase3_preparation::FailurePoint::None,
    )
    .unwrap();
    db
}
pub async fn empty_postgres(url: &str) -> TestDatabase {
    validate_postgres_url(url).unwrap();
    TestDatabase::reset_dedicated_postgres17_schema(url, POSTGRES_DATABASE, "postgres");
    let mut c = PgConnection::establish(url).unwrap();
    crate::bootstrap::database_refactor_phase1::postgres::apply(
        &mut c,
        super::test_id_generator(),
        cyder_domain::credit::AccountCurrency::Usd,
        AT,
        crate::Phase1MigrationFailure::None,
    )
    .unwrap();
    super::phase2_preparation::migrate_postgres(
        &mut c,
        AT,
        super::phase2_preparation::FailurePoint::None,
    )
    .unwrap();
    phase3_preparation::migrate_postgres(&mut c, AT, phase3_preparation::FailurePoint::None)
        .unwrap();
    drop(c);
    TestDatabase::from_existing_postgres(url).await
}
fn diagnostic() -> DiagnosticV23 {
    DiagnosticV23 {
        request: DiagnosticSideV23 {
            events: vec![TransformEventV23 {
                phase: TransformPhase::RequestEncode,
                semantic_object: TransformSemanticUnit::RequestEnvelope,
                action: TransformEventActionV23::Supplement,
                reason_code: TransformReasonCode::SyntheticAnthropicMaxTokens,
                impact: TransformEventImpactV23::Equivalent,
                occurrence_count: NonZeroU64::new(3).unwrap(),
                parameters: TransformSafeParametersV23 {
                    default_max_tokens: Some(1024),
                    ..Default::default()
                },
            }],
            unavailable_reason: None,
        },
        response: DiagnosticSideV23 {
            events: vec![],
            unavailable_reason: Some(DiagnosticUnavailableReasonV23::ObservationFailed),
        },
    }
}
async fn seed29(db: &TestDatabase) {
    phase2_terminal::seed(db, AccountingMode::WalletAndCost, true).await;
    TerminalStoreV22::persist(
        db,
        phase2_terminal::input_with_output(9001, AccountingMode::WalletAndCost, None, 11),
    )
    .await
    .unwrap();
}
async fn seed30(db: &TestDatabase) {
    let input = phase3_terminal::extend_calculator_fixture(
        phase2_terminal::input_with_output(9002, AccountingMode::WalletAndCost, None, 13),
        RequestSourceV23::AdminDiagnostic,
        TransformStatusV23::Converted,
        TransformStatusV23::Lossy,
        Some(diagnostic()),
    );
    TerminalStoreV23::persist(db, input).await.unwrap();
}
pub async fn nonempty_sqlite(file: &str) -> TestDatabase {
    let db = super::source29::empty_sqlite(file).await;
    seed29(&db).await;
    phase3_preparation::migrate_sqlite(
        &mut SqliteConnection::establish(db.database_url()).unwrap(),
        AT,
        phase3_preparation::FailurePoint::None,
    )
    .unwrap();
    seed30(&db).await;
    db
}
pub async fn cost_only_sqlite(file: &str) -> TestDatabase {
    let db = empty_sqlite(file).await;
    phase2_terminal::seed(&db, AccountingMode::CostOnly, false).await;
    TerminalStoreV23::persist(
        &db,
        phase3_terminal::input(9001, AccountingMode::CostOnly, None),
    )
    .await
    .unwrap();
    db
}
pub async fn nonempty_postgres(url: &str) -> TestDatabase {
    validate_postgres_url(url).unwrap();
    TestDatabase::reset_dedicated_postgres17_schema(url, POSTGRES_DATABASE, "postgres");
    let mut c = PgConnection::establish(url).unwrap();
    crate::bootstrap::database_refactor_phase1::postgres::apply(
        &mut c,
        super::test_id_generator(),
        cyder_domain::credit::AccountCurrency::Usd,
        AT,
        crate::Phase1MigrationFailure::None,
    )
    .unwrap();
    super::phase2_preparation::migrate_postgres(
        &mut c,
        AT,
        super::phase2_preparation::FailurePoint::None,
    )
    .unwrap();
    drop(c);
    let db = TestDatabase::from_existing_postgres(url).await;
    seed29(&db).await;
    phase3_preparation::migrate_postgres(
        &mut PgConnection::establish(url).unwrap(),
        AT,
        phase3_preparation::FailurePoint::None,
    )
    .unwrap();
    seed30(&db).await;
    db
}
