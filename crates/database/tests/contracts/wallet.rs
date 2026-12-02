macro_rules! both {
    ($sqlite:ident, $postgres:ident, $case:ident) => {
        #[tokio::test]
        async fn $sqlite() {
            let mut resource = crate::bootstrap::Fixture::new(false);
            $case(resource.repository().await).await;
        }
        #[tokio::test]
        #[ignore = "requires an owned loopback PostgreSQL test resource; run serially"]
        async fn $postgres() {
            let mut resource = crate::bootstrap::Fixture::new(true);
            $case(resource.repository().await).await;
        }
    };
}

#[path = "wallet/ledger_cases.rs"]
mod ledger_cases;
#[path = "wallet/plan_cases.rs"]
mod plan_cases;

#[path = "wallet/personal_cases.rs"]
mod personal_cases;

#[path = "wallet/user_facade_cases.rs"]
mod user_facade_cases;

#[path = "wallet/constraints_cases.rs"]
mod constraints_cases;
