//! Database probes for current diagnostic integration tests.
use diesel::{
    Connection, OptionalExtension, QueryableByName, RunQueryDsl, SqliteConnection,
    sql_types::{BigInt, Text},
};

pub struct DiagnosticFacts {
    pub operation_count: i64,
    pub detail_json: Option<String>,
}

pub fn sqlite_diagnostic_facts(url: &str, request_id: Option<&str>) -> DiagnosticFacts {
    #[derive(QueryableByName)]
    struct Count {
        #[diesel(sql_type = BigInt)]
        value: i64,
    }
    #[derive(QueryableByName)]
    struct Payload {
        #[diesel(sql_type = Text)]
        value: String,
    }
    let mut conn = SqliteConnection::establish(url).unwrap();
    let operation_count =
        diesel::sql_query("SELECT CAST(COUNT(*) AS BIGINT) AS value FROM operation_audit")
            .get_result::<Count>(&mut conn)
            .unwrap()
            .value;
    let detail_json = request_id.and_then(|id| {
        assert!(cyder_domain::request_evidence::RequestRecordId::parse(id).is_ok());
        diesel::sql_query("SELECT d.detail_json AS value FROM request_record_data d JOIN request_record r ON r.record_id=d.request_record_id WHERE r.request_id=$1")
            .bind::<Text,_>(id).get_result::<Payload>(&mut conn).optional().unwrap().map(|v|v.value)
    });
    DiagnosticFacts {
        operation_count,
        detail_json,
    }
}
