use std::sync::Arc;

use chrono::NaiveDate;
use cyder_database::{
    TestDatabase,
    fx_rate::v2::{FxFactCursorV2, FxRateRepositoryErrorV2 as Error, FxRateRepositoryV2 as Fx},
    operation_audit::DatabaseMutationAudit,
    test_support::phase2_source28_postgres as pg,
};
use cyder_domain::{
    cost::rate_card::CurrencyCode,
    fx::{
        FxRatio,
        v2::{FxErrorV2, FxFactCandidateV2 as Candidate},
    },
    operation_audit::{
        AuditSummary, AuditedOperation, OperationActor, OperationId, OperationKind, OperationLinks,
        OperationTarget,
    },
    user::{UserIdentity, UserRole},
};
use tokio::sync::Barrier;

const NOW: i64 = 1_900_000_000_000;
fn manual(n: i64, d: i64, reason: Option<&str>) -> Candidate {
    Candidate::manual(FxRatio::try_new(n, d).unwrap(), reason).unwrap()
}
fn automatic(n: i64, date: &str) -> Candidate {
    let date = NaiveDate::parse_from_str(date, "%Y-%m-%d").unwrap();
    Candidate::ecb(
        date,
        FxRatio::try_new(1, 1).unwrap(),
        date,
        FxRatio::try_new(n, 1).unwrap(),
    )
    .unwrap()
}
async fn fresh_pg() -> TestDatabase {
    let url = std::env::var("CYDER_TEST_POSTGRES_URL").expect("dedicated phase2 PostgreSQL17 URL");
    pg::validate_url(&url).unwrap();
    TestDatabase::reset_dedicated_postgres17_schema(&url, pg::DATABASE, "postgres");
    TestDatabase::new_postgres(&url).await
}
async fn finish(db: &TestDatabase) {
    db.runtime().close_and_drain().await;
}

async fn independent_fact_and_manual_cas(db: TestDatabase) {
    let state = Fx::control(&db).await.unwrap();
    assert!(state.automatic_enabled());
    assert!(state.current().is_none());
    assert_eq!(state.pair().revision(), 0);
    assert!(Fx::effective_at(&db, NOW).await.unwrap().is_none());
    assert!(Fx::list(&db, None, 200).await.unwrap().items.is_empty());
    let first = Fx::manual(&db, state.pair(), manual(29, 4, None), NOW)
        .await
        .unwrap();
    assert!(first.created && first.changed);
    assert!(!first.state.automatic_enabled());
    assert_eq!(first.state.pair().revision(), 1);
    let fact = first.state.current().unwrap();
    assert_eq!(fact.candidate().ratio(), FxRatio::try_new(29, 4).unwrap());
    assert_eq!(fact.candidate().manual_reason(), None);
    assert_eq!(fact.effective_at(), NOW);
    assert_eq!(Fx::fact(&db, fact.id()).await.unwrap().as_ref(), Some(fact));
    assert!(Fx::fact(&db, 1).await.unwrap().is_none());
    let retry = Fx::manual(&db, state.pair(), manual(58, 8, Some("  ")), NOW + 100)
        .await
        .unwrap();
    assert!(!retry.created && !retry.changed);
    assert_eq!(retry.state, first.state);
    let conflict = Fx::manual(&db, state.pair(), manual(8, 1, None), NOW + 100)
        .await
        .unwrap_err();
    assert!(matches!(conflict, Error::Domain(FxErrorV2::StateConflict)));
    assert_eq!(Fx::control(&db).await.unwrap(), first.state);
    let reason = Fx::manual(
        &db,
        first.state.pair(),
        manual(29, 4, Some("说明")),
        NOW + 1,
    )
    .await
    .unwrap();
    assert!(reason.created);
    assert_eq!(
        reason.state.pair().revision(),
        1,
        "fact changes do not increment the toggle revision"
    );
    assert_eq!(
        reason.state.current().unwrap().candidate().manual_reason(),
        Some("说明")
    );
    let back = Fx::manual(&db, reason.state.pair(), manual(29, 4, None), NOW + 2)
        .await
        .unwrap();
    assert!(back.created);
    assert_ne!(
        back.state.current().unwrap().id(),
        fact.id(),
        "A-B-A appends another immutable version"
    );
    let latest = Fx::list(&db, None, 200).await.unwrap();
    assert_eq!(latest.items.len(), 3);
    assert_eq!(latest.items.last(), Some(fact));
    let enabled = Fx::toggle(&db, back.state.pair(), true, NOW + 3)
        .await
        .unwrap();
    let closed = Fx::manual(&db, enabled.state.pair(), manual(29, 4, None), NOW + 4)
        .await
        .unwrap();
    assert!(!closed.created && closed.changed);
    assert!(!closed.state.automatic_enabled());
    assert_eq!(closed.state.pair().revision(), 3);
    assert_eq!(closed.state.current(), back.state.current());
    assert_eq!(Fx::list(&db, None, 200).await.unwrap().items.len(), 3);
    finish(&db).await;
}

async fn automatic_pair_fence_and_value_reuse(db: TestDatabase) {
    let empty = Fx::control(&db).await.unwrap();
    let attempt = empty.begin_automatic().unwrap();
    let first = Fx::publish_automatic(&db, attempt, automatic(7, "2026-10-19"), NOW)
        .await
        .unwrap();
    assert!(first.created);
    assert_eq!(first.state.pair().revision(), 0);
    let same = Fx::publish_automatic(
        &db,
        first.state.begin_automatic().unwrap(),
        automatic(7, "2026-10-20"),
        NOW + 10,
    )
    .await
    .unwrap();
    assert!(!same.created && !same.changed && !same.discarded);
    assert_eq!(same.state, first.state);
    assert_eq!(
        same.state
            .current()
            .unwrap()
            .candidate()
            .provider_date()
            .unwrap()
            .to_string(),
        "2026-10-19"
    );
    let stale = Fx::publish_automatic(&db, attempt, automatic(8, "2026-10-19"), NOW + 11)
        .await
        .unwrap();
    assert!(stale.discarded);
    assert_eq!(stale.state, first.state);
    let fresh = first.state.begin_automatic().unwrap();
    let saved = Fx::manual(&db, first.state.pair(), manual(7, 1, None), NOW + 12)
        .await
        .unwrap();
    assert!(
        saved.created,
        "same ratio with a different source is new content"
    );
    assert!(!saved.state.automatic_enabled());
    assert_eq!(saved.state.pair().revision(), 1);
    let late = Fx::publish_automatic(&db, fresh, automatic(8, "2026-10-19"), NOW + 13)
        .await
        .unwrap();
    assert!(late.discarded);
    assert_eq!(late.state, saved.state);
    let enabled = Fx::toggle(&db, saved.state.pair(), true, NOW + 14)
        .await
        .unwrap();
    assert!(enabled.refresh_immediately);
    assert_eq!(enabled.state.pair().revision(), 2);
    let obsolete = enabled.state.begin_automatic().unwrap();
    let off = Fx::toggle(&db, enabled.state.pair(), false, NOW + 15)
        .await
        .unwrap();
    let on = Fx::toggle(&db, off.state.pair(), true, NOW + 16)
        .await
        .unwrap();
    assert_eq!(on.state.pair().revision(), 4);
    let discarded = Fx::publish_automatic(&db, obsolete, automatic(9, "2026-10-19"), NOW + 17)
        .await
        .unwrap();
    assert!(
        discarded.discarded,
        "toggle ABA must fence a fetched result"
    );
    let already = Fx::toggle(&db, empty.pair(), true, NOW + 18).await.unwrap();
    assert!(!already.changed && !already.refresh_immediately);
    assert_eq!(already.state, on.state);
    let conflict = Fx::toggle(&db, empty.pair(), false, NOW + 19)
        .await
        .unwrap_err();
    assert!(matches!(conflict, Error::Domain(FxErrorV2::StateConflict)));
    let a = Fx::publish_automatic(
        &db,
        on.state.begin_automatic().unwrap(),
        automatic(7, "2026-10-21"),
        NOW + 20,
    )
    .await
    .unwrap();
    let b = Fx::publish_automatic(
        &db,
        a.state.begin_automatic().unwrap(),
        automatic(8, "2026-10-21"),
        NOW + 21,
    )
    .await
    .unwrap();
    let a2 = Fx::publish_automatic(
        &db,
        b.state.begin_automatic().unwrap(),
        automatic(7, "2026-10-21"),
        NOW + 22,
    )
    .await
    .unwrap();
    assert!(a.created && b.created && a2.created);
    assert_ne!(
        a.state.current().unwrap().id(),
        a2.state.current().unwrap().id()
    );
    assert_eq!(Fx::list(&db, None, 200).await.unwrap().items.len(), 5);
    finish(&db).await;
}

async fn precise_history_and_pricing_boundary(db: TestDatabase) {
    let mut state = Fx::control(&db).await.unwrap();
    let mut facts = vec![];
    for (n, at) in [(7, NOW), (8, NOW), (9, NOW + 1), (10, NOW + 2)] {
        let result = Fx::manual(&db, state.pair(), manual(n, 1, None), at)
            .await
            .unwrap();
        state = result.state;
        facts.push(state.current().unwrap().clone());
    }
    assert!(Fx::effective_at(&db, NOW - 1).await.unwrap().is_none());
    assert_eq!(
        Fx::effective_at(&db, NOW).await.unwrap(),
        Some(facts[1].clone())
    );
    assert_eq!(
        Fx::effective_at(&db, NOW + 1).await.unwrap(),
        Some(facts[2].clone())
    );
    let page = Fx::list(&db, None, 2).await.unwrap();
    assert_eq!(page.items, [facts[3].clone(), facts[2].clone()]);
    let cursor = page.next_cursor.unwrap();
    state = Fx::manual(&db, state.pair(), manual(11, 1, None), NOW + 3)
        .await
        .unwrap()
        .state;
    let next = Fx::list(&db, Some(cursor), 2).await.unwrap();
    assert_eq!(next.items, [facts[1].clone(), facts[0].clone()]);
    assert!(next.next_cursor.is_none());
    assert_eq!(
        Fx::effective_at(&db, NOW + 3).await.unwrap().as_ref(),
        state.current()
    );
    for c in [
        FxFactCursorV2 {
            id: 1,
            effective_at: NOW,
        },
        FxFactCursorV2 {
            id: cursor.id,
            effective_at: NOW - 1,
        },
    ] {
        assert!(matches!(
            Fx::list(&db, Some(c), 2).await.unwrap_err(),
            Error::CursorNotFound
        ));
    }
    for limit in [0, -1, 201, i64::MAX] {
        assert!(matches!(
            Fx::list(&db, None, limit).await.unwrap_err(),
            Error::InvalidQuery
        ));
    }
    assert!(matches!(
        Fx::effective_at(&db, -1).await.unwrap_err(),
        Error::InvalidQuery
    ));
    let old = Fx::fact(&db, facts[0].id()).await.unwrap().unwrap();
    let usd = CurrencyCode::parse("USD").unwrap();
    let cny = CurrencyCode::parse("CNY").unwrap();
    assert_eq!(
        old.ratio_for(&cny, &usd).unwrap(),
        FxRatio::try_new(1, 7).unwrap()
    );
    assert_eq!(
        Fx::list(&db, None, 200).await.unwrap().items.len(),
        5,
        "no inverse or same-currency fact rows"
    );
    assert_eq!(
        old, facts[0],
        "later adoption never rewrites a frozen request's fact"
    );
    finish(&db).await;
}

async fn competing_initialization_and_same_target(db: TestDatabase) {
    let expected = Fx::control(&db).await.unwrap().pair();
    let barrier = Arc::new(Barrier::new(3));
    let mut tasks = vec![];
    for n in [7, 8] {
        let db = db.clone();
        let barrier = barrier.clone();
        tasks.push(tokio::spawn(async move {
            barrier.wait().await;
            Fx::manual(&db, expected, manual(n, 1, None), NOW).await
        }));
    }
    barrier.wait().await;
    let results = vec![
        tasks.remove(0).await.unwrap(),
        tasks.remove(0).await.unwrap(),
    ];
    assert_eq!(results.iter().filter(|r| r.is_ok()).count(), 1);
    assert!(
        results
            .iter()
            .filter_map(|r| r.as_ref().err())
            .all(|e| matches!(e, Error::Domain(FxErrorV2::StateConflict)))
    );
    let state = Fx::control(&db).await.unwrap();
    assert_eq!(state.pair().revision(), 1);
    assert_eq!(Fx::list(&db, None, 200).await.unwrap().items.len(), 1);
    let candidate = manual(9, 1, None);
    let expected = state.pair();
    let barrier = Arc::new(Barrier::new(3));
    let mut tasks = vec![];
    for _ in 0..2 {
        let db = db.clone();
        let barrier = barrier.clone();
        let candidate = candidate.clone();
        tasks.push(tokio::spawn(async move {
            barrier.wait().await;
            Fx::manual(&db, expected, candidate, NOW + 1).await
        }));
    }
    barrier.wait().await;
    let a = tasks.remove(0).await.unwrap().unwrap();
    let b = tasks.remove(0).await.unwrap().unwrap();
    assert_eq!(usize::from(a.created) + usize::from(b.created), 1);
    assert_eq!(a.state, b.state);
    assert_eq!(Fx::list(&db, None, 200).await.unwrap().items.len(), 2);
    finish(&db).await;
}

fn audit(id: OperationId, n: i64, at: i64) -> DatabaseMutationAudit {
    DatabaseMutationAudit::new(
        AuditedOperation::new(
            id,
            OperationActor::from_verified_identity(
                UserIdentity::try_new(900, "phase2_fx_admin").unwrap(),
                UserRole::Admin,
            )
            .unwrap(),
            OperationKind::FxManualRecord,
            OperationTarget::Fx {},
            AuditSummary::Fx {
                base_currency: Some(CurrencyCode::parse("USD").unwrap()),
                quote_currency: Some(CurrencyCode::parse("CNY").unwrap()),
                rate_numerator: Some(n),
                rate_denominator: Some(1),
                automatic_enabled: None,
            },
            at,
            None,
            OperationLinks::default(),
        )
        .unwrap(),
    )
    .unwrap()
}

async fn audit_failure_rolls_back_fact_and_toggle(db: TestDatabase) {
    let initial = Fx::control(&db).await.unwrap();
    let id = OperationId::new(db.id_generator().generate_id()).unwrap();
    let first = Fx::manual_audited(
        &db,
        initial.pair(),
        manual(7, 1, None),
        NOW,
        audit(id, 7, NOW),
    )
    .await
    .unwrap();
    let enabled = Fx::toggle(&db, first.state.pair(), true, NOW + 1)
        .await
        .unwrap();
    let fail = Fx::manual_audited(
        &db,
        enabled.state.pair(),
        manual(8, 1, None),
        NOW + 2,
        audit(id, 8, NOW + 2),
    )
    .await;
    assert!(
        fail.is_err(),
        "conflicting immutable audit identity must abort the business transaction"
    );
    assert_eq!(
        Fx::control(&db).await.unwrap(),
        enabled.state,
        "the fact and false switch must BOTH roll back"
    );
    assert_eq!(Fx::list(&db, None, 200).await.unwrap().items.len(), 1);
    let restored = Fx::manual_audited(
        &db,
        enabled.state.pair(),
        manual(8, 1, None),
        NOW + 3,
        audit(
            OperationId::new(db.id_generator().generate_id()).unwrap(),
            8,
            NOW + 3,
        ),
    )
    .await
    .unwrap();
    assert!(restored.created);
    assert!(!restored.state.automatic_enabled());
    assert_eq!(restored.state.pair().revision(), 3);
    finish(&db).await;
}

#[tokio::test]
async fn sqlite_independent_fact_and_manual_cas() {
    independent_fact_and_manual_cas(
        TestDatabase::new_sqlite_default("phase2-fx-manual.sqlite").await,
    )
    .await
}
#[tokio::test]
async fn sqlite_automatic_pair_fence_and_value_reuse() {
    automatic_pair_fence_and_value_reuse(
        TestDatabase::new_sqlite_default("phase2-fx-automatic.sqlite").await,
    )
    .await
}
#[tokio::test]
async fn sqlite_precise_history_and_pricing_boundary() {
    precise_history_and_pricing_boundary(
        TestDatabase::new_sqlite_default("phase2-fx-history.sqlite").await,
    )
    .await
}
#[tokio::test]
async fn sqlite_competing_initialization_and_same_target() {
    competing_initialization_and_same_target(
        TestDatabase::new_sqlite_default("phase2-fx-compete.sqlite").await,
    )
    .await
}
#[tokio::test]
async fn sqlite_audit_failure_rolls_back_fact_and_toggle() {
    audit_failure_rolls_back_fact_and_toggle(
        TestDatabase::new_sqlite_default("phase2-fx-audit.sqlite").await,
    )
    .await
}

#[tokio::test]
#[ignore = "requires dedicated loopback PostgreSQL17 cyder_database_refactor_phase2_test"]
async fn postgres17_independent_fact_and_manual_cas() {
    independent_fact_and_manual_cas(fresh_pg().await).await
}
#[tokio::test]
#[ignore = "requires dedicated loopback PostgreSQL17 cyder_database_refactor_phase2_test"]
async fn postgres17_automatic_pair_fence_and_value_reuse() {
    automatic_pair_fence_and_value_reuse(fresh_pg().await).await
}
#[tokio::test]
#[ignore = "requires dedicated loopback PostgreSQL17 cyder_database_refactor_phase2_test"]
async fn postgres17_precise_history_and_pricing_boundary() {
    precise_history_and_pricing_boundary(fresh_pg().await).await
}
#[tokio::test]
#[ignore = "requires dedicated loopback PostgreSQL17 cyder_database_refactor_phase2_test"]
async fn postgres17_competing_initialization_and_same_target() {
    competing_initialization_and_same_target(fresh_pg().await).await
}
#[tokio::test]
#[ignore = "requires dedicated loopback PostgreSQL17 cyder_database_refactor_phase2_test"]
async fn postgres17_audit_failure_rolls_back_fact_and_toggle() {
    audit_failure_rolls_back_fact_and_toggle(fresh_pg().await).await
}
