use super::*;
use cyder_domain::id::IdGenerator;
use diesel::Connection;

#[derive(QueryableByName)]
struct PlanRow {
    #[diesel(sql_type = Text)]
    detail: String,
}

fn connection() -> SqliteConnection {
    let mut connection = SqliteConnection::establish(":memory:").unwrap();
    crate::bootstrap::run_sqlite_summary_boundary_for_test(&mut connection, &IdGenerator::new(0))
        .unwrap();
    connection
}

fn plan(rows: Vec<PlanRow>) -> String {
    rows.into_iter()
        .map(|row| row.detail)
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn sqlite_marker_pages_seek_in_epoch_and_cursor_order() {
    let mut connection = connection();
    let first = plan(
        diesel::sql_query(format!("EXPLAIN QUERY PLAN {MARKER_FIRST_PAGE}"))
            .bind::<BigInt, _>(3)
            .load::<PlanRow>(&mut connection)
            .unwrap(),
    );
    let next = plan(
        diesel::sql_query(format!("EXPLAIN QUERY PLAN {MARKER_NEXT_PAGE}"))
            .bind::<BigInt, _>(3)
            .bind::<BigInt, _>(10_000)
            .bind::<Text, _>("MONEY")
            .bind::<Text, _>("USD")
            .load::<PlanRow>(&mut connection)
            .unwrap(),
    );
    for text in [&first, &next] {
        assert!(
            text.contains("SEARCH statistics_ingest_state USING INDEX idx_statistics_ingest_state_epoch_cursor"),
            "{text}"
        );
        assert!(!text.contains("TEMP B-TREE"), "{text}");
    }
    assert!(
        next.contains("(request_record_id,family,amount_kind)>(?,?,?)"),
        "{next}"
    );
}

#[test]
fn sqlite_money_pages_use_primary_key_order_and_seek() {
    let mut connection = connection();
    let first = plan(
        diesel::sql_query(format!("EXPLAIN QUERY PLAN {MONEY_FIRST_PAGE}"))
            .load::<PlanRow>(&mut connection)
            .unwrap(),
    );
    let next = plan(
        diesel::sql_query(format!("EXPLAIN QUERY PLAN {MONEY_NEXT_PAGE}"))
            .bind::<BigInt, _>(10_000)
            .load::<PlanRow>(&mut connection)
            .unwrap(),
    );
    for text in [&first, &next] {
        assert!(
            text.contains("USING INDEX sqlite_autoindex_statistics_operations_money_state_1"),
            "{text}"
        );
        assert!(!text.contains("TEMP B-TREE"), "{text}");
    }
    assert!(
        next.contains("SEARCH statistics_operations_money_state"),
        "{next}"
    );
    assert!(next.contains("request_record_id>?"), "{next}");
}
