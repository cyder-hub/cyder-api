use cyder_domain::cost::rate_card::CurrencyCode;
use std::sync::Arc;

use chrono::NaiveDate;
use cyder_database::{
    TestDatabase,
    fx_rate::{FxFactCursor, FxRateRepository as Fx, FxRateRepositoryError as Error},
};
use cyder_domain::fx::{FxError, FxFactCandidate as Candidate, FxRatio, FxSource};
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
async fn finish(db: &TestDatabase) {
    db.runtime().close_and_drain().await;
}

async fn independent_fact_and_manual_cas(db: TestDatabase) {
    let state = Fx::control(&db).await.unwrap();
    assert!(state.automatic_enabled());
    let preset = state.current().unwrap();
    assert_eq!(preset.candidate(), &Candidate::preset());
    assert_eq!(state.pair().revision(), 0);
    assert_eq!(
        Fx::effective_at(&db, NOW).await.unwrap().as_ref(),
        Some(preset)
    );
    assert_eq!(
        Fx::list(&db, None, 200).await.unwrap().items,
        [preset.clone()]
    );
    let first = Fx::manual(&db, state.pair(), manual(72691, 10907, None), NOW)
        .await
        .unwrap();
    assert!(first.created && first.changed);
    assert!(!first.state.automatic_enabled());
    assert_eq!(first.state.pair().revision(), 1);
    let fact = first.state.current().unwrap();
    assert_eq!(fact.candidate().ratio(), preset.candidate().ratio());
    assert_eq!(fact.candidate().source(), FxSource::Manual);
    assert_ne!(fact.id(), preset.id());
    assert_eq!(fact.candidate().manual_reason(), None);
    assert_eq!(fact.effective_at(), NOW);
    assert_eq!(Fx::fact(&db, fact.id()).await.unwrap().as_ref(), Some(fact));
    assert!(Fx::fact(&db, 1).await.unwrap().is_none());
    let retry = Fx::manual(
        &db,
        state.pair(),
        manual(145382, 21814, Some("  ")),
        NOW + 100,
    )
    .await
    .unwrap();
    assert!(!retry.created && !retry.changed);
    assert_eq!(retry.state, first.state);
    let conflict = Fx::manual(&db, state.pair(), manual(8, 1, None), NOW + 100)
        .await
        .unwrap_err();
    assert!(matches!(conflict, Error::Domain(FxError::StateConflict)));
    assert_eq!(Fx::control(&db).await.unwrap(), first.state);
    let reason = Fx::manual(
        &db,
        first.state.pair(),
        manual(72691, 10907, Some("说明")),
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
    let back = Fx::manual(
        &db,
        reason.state.pair(),
        manual(72691, 10907, None),
        NOW + 2,
    )
    .await
    .unwrap();
    assert!(back.created);
    assert_ne!(
        back.state.current().unwrap().id(),
        fact.id(),
        "A-B-A appends another immutable version"
    );
    let latest = Fx::list(&db, None, 200).await.unwrap();
    assert_eq!(latest.items.len(), 4);
    assert_eq!(&latest.items[2], fact);
    assert_eq!(latest.items.last(), Some(preset));
    let enabled = Fx::toggle(&db, back.state.pair(), true, NOW + 3)
        .await
        .unwrap();
    let closed = Fx::manual(
        &db,
        enabled.state.pair(),
        manual(72691, 10907, None),
        NOW + 4,
    )
    .await
    .unwrap();
    assert!(!closed.created && closed.changed);
    assert!(!closed.state.automatic_enabled());
    assert_eq!(closed.state.pair().revision(), 3);
    assert_eq!(closed.state.current(), back.state.current());
    assert_eq!(Fx::list(&db, None, 200).await.unwrap().items.len(), 4);
    finish(&db).await;
}

async fn automatic_pair_fence_and_value_reuse(db: TestDatabase) {
    let initial = Fx::control(&db).await.unwrap();
    let attempt = initial.begin_automatic().unwrap();
    let preset = initial.current().unwrap();
    let same_as_preset = |day| {
        let date = NaiveDate::from_ymd_opt(2026, 12, day).unwrap();
        Candidate::ecb(
            date,
            FxRatio::try_new(10907, 10000).unwrap(),
            date,
            FxRatio::try_new(72691, 10000).unwrap(),
        )
        .unwrap()
    };
    let first = Fx::publish_automatic(&db, attempt, same_as_preset(1), NOW)
        .await
        .unwrap();
    assert!(first.created);
    let ecb = first.state.current().unwrap();
    assert_ne!(ecb.id(), preset.id());
    assert_eq!(ecb.candidate().ratio(), preset.candidate().ratio());
    assert_eq!(ecb.candidate().source(), FxSource::Ecb);
    assert_eq!(first.state.pair().revision(), 0);
    let same = Fx::publish_automatic(
        &db,
        first.state.begin_automatic().unwrap(),
        same_as_preset(2),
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
        "2026-12-01"
    );
    let stale = Fx::publish_automatic(&db, attempt, automatic(8, "2026-10-19"), NOW + 11)
        .await
        .unwrap();
    assert!(stale.discarded);
    assert_eq!(stale.state, first.state);
    let fresh = first.state.begin_automatic().unwrap();
    let saved = Fx::manual(
        &db,
        first.state.pair(),
        manual(72691, 10907, None),
        NOW + 12,
    )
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
    let already = Fx::toggle(&db, initial.pair(), true, NOW + 18)
        .await
        .unwrap();
    assert!(!already.changed && !already.refresh_immediately);
    assert_eq!(already.state, on.state);
    let conflict = Fx::toggle(&db, initial.pair(), false, NOW + 19)
        .await
        .unwrap_err();
    assert!(matches!(conflict, Error::Domain(FxError::StateConflict)));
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
    assert_eq!(Fx::list(&db, None, 200).await.unwrap().items.len(), 6);
    finish(&db).await;
}

async fn precise_history_and_pricing_boundary(db: TestDatabase) {
    let mut state = Fx::control(&db).await.unwrap();
    let preset = state.current().unwrap().clone();
    let mut facts = vec![];
    for (n, at) in [(7, NOW), (8, NOW), (9, NOW + 1), (10, NOW + 2)] {
        let result = Fx::manual(&db, state.pair(), manual(n, 1, None), at)
            .await
            .unwrap();
        state = result.state;
        facts.push(state.current().unwrap().clone());
    }
    assert_eq!(
        Fx::effective_at(&db, NOW - 1).await.unwrap(),
        Some(preset.clone())
    );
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
    let last = Fx::list(&db, next.next_cursor, 2).await.unwrap();
    assert_eq!(last.items, [preset]);
    assert!(last.next_cursor.is_none());
    assert_eq!(
        Fx::effective_at(&db, NOW + 3).await.unwrap().as_ref(),
        state.current()
    );
    for c in [
        FxFactCursor {
            id: 1,
            effective_at: NOW,
        },
        FxFactCursor {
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
        6,
        "five adoptions plus the preset"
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
            .all(|e| matches!(e, Error::Domain(FxError::StateConflict)))
    );
    let state = Fx::control(&db).await.unwrap();
    assert_eq!(state.pair().revision(), 1);
    assert_eq!(Fx::list(&db, None, 200).await.unwrap().items.len(), 2);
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
    assert_eq!(Fx::list(&db, None, 200).await.unwrap().items.len(), 3);
    finish(&db).await;
}

async fn mutation_fault(db: &TestDatabase, log: bool, enabled: bool) {
    let table = if log {
        "operation_audit"
    } else {
        "system_setting"
    };
    let event = if log { "INSERT" } else { "UPDATE" };
    let name = format!("fx_{table}_fault");
    let sql = match (db.backend(), enabled) {
        (cyder_database::runtime::DatabaseBackendKind::Sqlite, true) => format!(
            "CREATE TRIGGER {name} BEFORE {event} ON {table} BEGIN SELECT RAISE(ABORT, 'synthetic mutation failure'); END;"
        ),
        (cyder_database::runtime::DatabaseBackendKind::Sqlite, false) => {
            format!("DROP TRIGGER {name};")
        }
        (cyder_database::runtime::DatabaseBackendKind::Postgres, true) => format!(
            "CREATE FUNCTION {name}() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN RAISE EXCEPTION 'synthetic mutation failure'; END $$; CREATE TRIGGER {name} BEFORE {event} ON {table} FOR EACH ROW EXECUTE FUNCTION {name}();"
        ),
        (cyder_database::runtime::DatabaseBackendKind::Postgres, false) => {
            format!("DROP TRIGGER {name} ON {table}; DROP FUNCTION {name}();")
        }
    };
    db.execute_batch(sql).await.unwrap();
}
async fn log_failure_is_independent_and_switch_failure_rolls_back_fact(db: TestDatabase) {
    let initial = Fx::control(&db).await.unwrap();
    mutation_fault(&db, true, true).await;
    let first = Fx::manual(&db, initial.pair(), manual(7, 1, None), NOW)
        .await
        .unwrap();
    assert!(first.created && first.changed);
    let enabled = Fx::toggle(&db, first.state.pair(), true, NOW + 1)
        .await
        .unwrap();
    mutation_fault(&db, false, true).await;
    assert!(
        Fx::manual(&db, enabled.state.pair(), manual(8, 1, None), NOW + 2)
            .await
            .is_err()
    );
    assert_eq!(
        Fx::control(&db).await.unwrap(),
        enabled.state,
        "a real setting failure rolls back both the fact and the false switch"
    );
    assert_eq!(Fx::list(&db, None, 200).await.unwrap().items.len(), 2);
    mutation_fault(&db, false, false).await;
    let restored = Fx::manual(&db, enabled.state.pair(), manual(8, 1, None), NOW + 3)
        .await
        .unwrap();
    assert!(restored.created);
    assert!(!restored.state.automatic_enabled());
    assert_eq!(restored.state.pair().revision(), 3);
    assert_eq!(Fx::list(&db, None, 200).await.unwrap().items.len(), 3);
    finish(&db).await;
}

#[tokio::test]
async fn sqlite_independent_fact_and_manual_cas() {
    let mut resource = crate::bootstrap::Fixture::new(false);
    independent_fact_and_manual_cas(resource.repository().await).await;
}
#[tokio::test]
async fn sqlite_automatic_pair_fence_and_value_reuse() {
    let mut resource = crate::bootstrap::Fixture::new(false);
    automatic_pair_fence_and_value_reuse(resource.repository().await).await;
}
#[tokio::test]
async fn sqlite_precise_history_and_pricing_boundary() {
    let mut resource = crate::bootstrap::Fixture::new(false);
    precise_history_and_pricing_boundary(resource.repository().await).await;
}
#[tokio::test]
async fn sqlite_competing_initialization_and_same_target() {
    let mut resource = crate::bootstrap::Fixture::new(false);
    competing_initialization_and_same_target(resource.repository().await).await;
}
#[tokio::test]
async fn sqlite_log_failure_and_atomic_switch_rollback() {
    let mut resource = crate::bootstrap::Fixture::new(false);
    log_failure_is_independent_and_switch_failure_rolls_back_fact(resource.repository().await)
        .await;
}

#[tokio::test]
#[ignore = "requires an owned loopback PostgreSQL test resource; run serially"]
async fn postgres17_independent_fact_and_manual_cas() {
    let mut resource = crate::bootstrap::Fixture::new(true);
    independent_fact_and_manual_cas(resource.repository().await).await;
}
#[tokio::test]
#[ignore = "requires an owned loopback PostgreSQL test resource; run serially"]
async fn postgres17_automatic_pair_fence_and_value_reuse() {
    let mut resource = crate::bootstrap::Fixture::new(true);
    automatic_pair_fence_and_value_reuse(resource.repository().await).await;
}
#[tokio::test]
#[ignore = "requires an owned loopback PostgreSQL test resource; run serially"]
async fn postgres17_precise_history_and_pricing_boundary() {
    let mut resource = crate::bootstrap::Fixture::new(true);
    precise_history_and_pricing_boundary(resource.repository().await).await;
}
#[tokio::test]
#[ignore = "requires an owned loopback PostgreSQL test resource; run serially"]
async fn postgres17_competing_initialization_and_same_target() {
    let mut resource = crate::bootstrap::Fixture::new(true);
    competing_initialization_and_same_target(resource.repository().await).await;
}
#[tokio::test]
#[ignore = "requires an owned loopback PostgreSQL test resource; run serially"]
async fn postgres17_log_failure_and_atomic_switch_rollback() {
    let mut resource = crate::bootstrap::Fixture::new(true);
    log_failure_is_independent_and_switch_failure_rolls_back_fact(resource.repository().await)
        .await;
}
