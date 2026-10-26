//! One bounded query reads ordinary native facts; billing is selected on demand.
use super::{PersistenceError, integrity, source::query};
use crate::query_v2::v22;
mod summary;
use cyder_domain::request_evidence::v22::BillingV22;
use diesel::{
    QueryableByName,
    backend::DieselReserveSpecialization,
    deserialize::FromSqlRow,
    serialize::ToSql,
    sql_types::{BigInt, HasSqlType, Nullable, Text, Untyped},
};
use diesel_async::AsyncConnection;
use std::collections::{BTreeMap, BTreeSet};

#[derive(QueryableByName)]
pub(super) struct NativeRowV22 {
    #[diesel(embed)]
    pub summary: summary::Summary,
    #[diesel(sql_type=Nullable<BigInt>)]
    pub tool_provider_id: Option<i64>,
    #[diesel(sql_type=Nullable<Text>)]
    pub tool_provider_name: Option<String>,
    #[diesel(sql_type=Nullable<Text>)]
    billing_json: Option<String>,
}
pub(super) struct NativeFactV22 {
    pub row: NativeRowV22,
    pub billing: Option<BillingV22>,
}

pub(super) async fn load<C>(
    conn: &mut C,
    ids: &[i64],
    with_usage: bool,
) -> Result<Vec<NativeFactV22>, PersistenceError>
where
    C: AsyncConnection + Send,
    C::Backend: 'static + DieselReserveSpecialization + HasSqlType<BigInt> + HasSqlType<Text>,
    i64: ToSql<BigInt, C::Backend>,
    String: ToSql<Text, C::Backend>,
    NativeRowV22: FromSqlRow<Untyped, C::Backend>,
{
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    if ids.len() > super::scan::MAX_FACT_REQUEST_PAGE_SIZE
        || ids.iter().any(|id| *id <= 0)
        || ids.iter().copied().collect::<BTreeSet<_>>().len() != ids.len()
    {
        return Err(PersistenceError::ParamInvalid(Some(
            "invalid native statistics batch".into(),
        )));
    }
    let billing = if with_usage {
        "d.billing_json"
    } else {
        "CAST(NULL AS TEXT)"
    };
    let sql = format!(
        "SELECT {},tmv.provider_id AS tool_provider_id,tp.name AS tool_provider_name,{billing} AS billing_json {} LEFT JOIN provider tp ON tp.id=tmv.provider_id WHERE r.record_id IN ({})",
        summary::COLUMNS,
        v22::JOINS,
        query::list(ids),
    );
    let rows = query::load::<C, NativeRowV22>(conn, sql, ids, ids.len() + 1).await?;
    let _decode = crate::runtime::observation::DatabaseObservationScope::phase(
        crate::runtime::observation::DatabaseObservationPhase::Decode,
    );
    let mut facts = BTreeMap::new();
    for mut row in rows {
        row.summary.validate()?;
        let billing = row
            .billing_json
            .take()
            .map(|body| BillingV22::decode(body.as_bytes()).map_err(integrity))
            .transpose()?;
        if with_usage != billing.is_some()
            || billing.as_ref().is_some_and(|b| {
                b.tool.is_some() != row.summary.tool.tool_model_version_id.is_some()
            })
            || row.summary.tool.tool_model_version_id.is_some()
                && (row.tool_provider_id.is_none() || row.tool_provider_name.is_none())
        {
            return Err(integrity("missing native owner or selected billing body"));
        }
        let id = row.summary.record.record_id;
        if facts.insert(id, NativeFactV22 { row, billing }).is_some() {
            return Err(integrity("duplicate native request"));
        }
    }
    if facts.len() != ids.len() || !ids.iter().all(|id| facts.contains_key(id)) {
        return Err(integrity("missing native request"));
    }
    // Restore the keyset order here. Sorting the wide SQL rows is redundant
    // and can make a generic PG plan scan the time index instead of the PK.
    ids.iter()
        .map(|id| {
            facts
                .remove(id)
                .ok_or_else(|| integrity("missing native request"))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        TestDatabase,
        runtime::{DatabaseWorkload, RuntimeConnection},
        terminal_v23::{TerminalRequestInputV23, TerminalStoreV23},
        test_support::{phase2_source28_postgres as pg, phase3_terminal as fixture},
    };
    use cyder_domain::cost::accounting::AccountingMode;

    async fn read(
        db: &TestDatabase,
        with_usage: bool,
    ) -> Result<Vec<NativeFactV22>, PersistenceError> {
        db.run_db(DatabaseWorkload::Foreground, move |connection| {
            Box::pin(async move {
                match connection {
                    RuntimeConnection::Postgres(conn) => {
                        load(&mut **conn, &[30000], with_usage).await
                    }
                    RuntimeConnection::Sqlite(conn) => {
                        load(&mut **conn, &[30000], with_usage).await
                    }
                }
            })
        })
        .await
    }
    async fn verify(db: TestDatabase) {
        fixture::seed(&db, AccountingMode::WalletAndCost, true).await;
        let input = fixture::input(30000, AccountingMode::WalletAndCost, None);
        TerminalStoreV23::persist(
            &db,
            TerminalRequestInputV23::new(
                input.terminal().clone(),
                input.usage().clone(),
                input.pricing().cloned().map(Box::new),
                None,
            ),
        )
        .await
        .unwrap();
        let ordinary = read(&db, false).await.unwrap();
        assert_eq!(ordinary.len(), 1);
        assert!(ordinary[0].billing.is_none());
        assert_eq!(
            ordinary[0].row.summary.data.pricing_usd_amount_picos,
            Some(10)
        );
        assert_eq!(ordinary[0].row.summary.data.wallet_amount_picos, 10);
        assert_eq!(
            ordinary[0].row.summary.integrity.debit_amount_picos,
            Some(-10)
        );
        assert_eq!(
            read(&db, true).await.unwrap()[0].billing.as_ref(),
            Some(&input.terminal().input().data.billing_json)
        );
        let postgres = db.database_url().starts_with("postgres");
        let (drop_data, restore_data, drop_ledger, restore_ledger) = if postgres {
            (
                "DROP TRIGGER trg_phase2_request_record_data_immutable ON request_record_data",
                "CREATE TRIGGER trg_phase2_request_record_data_immutable BEFORE UPDATE OR DELETE ON request_record_data FOR EACH ROW EXECUTE FUNCTION phase2_reject_fact_mutation()",
                "DROP TRIGGER trg_phase2_credit_transaction_immutable ON credit_transaction",
                "CREATE TRIGGER trg_phase2_credit_transaction_immutable BEFORE UPDATE OR DELETE ON credit_transaction FOR EACH ROW EXECUTE FUNCTION phase2_reject_fact_mutation()",
            )
        } else {
            (
                "DROP TRIGGER trg_phase2_request_record_data_immutable_update",
                "CREATE TRIGGER trg_phase2_request_record_data_immutable_update BEFORE UPDATE ON request_record_data BEGIN SELECT RAISE(ABORT,'phase2 fact is immutable'); END",
                "DROP TRIGGER trg_phase2_credit_transaction_immutable_update",
                "CREATE TRIGGER trg_phase2_credit_transaction_immutable_update BEFORE UPDATE ON credit_transaction BEGIN SELECT RAISE(ABORT,'phase2 fact is immutable'); END",
            )
        };
        // Only owned corruption fixtures temporarily release and restore the immutable guard.
        db.execute_transactional_fixture_batch(format!("{drop_data}; UPDATE request_record_data SET detail_json='{{\"unexpected\":true}}' WHERE request_record_id=30000; {restore_data};")).await.unwrap();
        assert!(read(&db, false).await.is_ok());
        assert!(
            read(&db, true).await.is_ok(),
            "usage does not read unrelated detail JSON"
        );
        db.execute_transactional_fixture_batch(format!("{drop_data}; UPDATE request_record_data SET billing_json='{{\"pricing_at\":100,\"pricing_at\":100}}' WHERE request_record_id=30000; {restore_data};")).await.unwrap();
        assert!(
            read(&db, false).await.is_ok(),
            "ordinary statistics do not parse billing"
        );
        assert!(
            matches!(
                read(&db, true).await,
                Err(PersistenceError::DatabaseFatal(_))
            ),
            "selected malformed billing is an integrity error"
        );
        db.execute_transactional_fixture_batch(format!("{drop_ledger}; UPDATE credit_transaction SET amount_picos=-11 WHERE request_record_id=30000; {restore_ledger};")).await.unwrap();
        assert!(
            matches!(
                read(&db, false).await,
                Err(PersistenceError::DatabaseFatal(_))
            ),
            "ledger corruption is never pending settlement"
        );
        assert!(db.runtime().close_and_drain().await.completed);
    }
    #[tokio::test]
    async fn sqlite_native_statistics_batches_read_only_selected_json_and_verify_actual_ledger() {
        verify(TestDatabase::new_sqlite_default("native-statistics-batch.sqlite").await).await;
    }
    #[tokio::test]
    #[ignore = "requires the dedicated phase2 PostgreSQL17 fixture"]
    async fn postgres17_native_statistics_batches_read_only_selected_json_and_verify_actual_ledger()
    {
        let url = std::env::var("CYDER_TEST_POSTGRES_URL").unwrap();
        pg::validate_url(&url).unwrap();
        TestDatabase::reset_dedicated_postgres17_schema(&url, pg::DATABASE, "postgres");
        verify(TestDatabase::new_postgres(&url).await).await;
    }
}
