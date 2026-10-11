//! Test-only adapter for the real key writer and ordered label reducer.
use super::{
    DatabaseRuntime, PersistenceError, StatisticsRepository, async_db_execute, numeric, source,
    storage,
};
use diesel::{
    OptionalExtension, QueryableByName,
    sql_types::{BigInt, Nullable, Text},
};

#[derive(Clone, Debug)]
pub struct OperationsKeyLabelInput {
    pub labels: [Option<String>; 6],
    pub received_at: i64,
    pub record_id: i64,
    pub updated_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, QueryableByName)]
struct LabelState {
    #[diesel(sql_type=Nullable<Text>)]
    user_name: Option<String>,
    #[diesel(sql_type=Nullable<Text>)]
    key_name: Option<String>,
    #[diesel(sql_type=Nullable<Text>)]
    primary_name: Option<String>,
    #[diesel(sql_type=Nullable<Text>)]
    provider_name: Option<String>,
    #[diesel(sql_type=Nullable<Text>)]
    logical_name: Option<String>,
    #[diesel(sql_type=Nullable<Text>)]
    single_name: Option<String>,
    #[diesel(sql_type=BigInt)]
    label_received_at: i64,
    #[diesel(sql_type=BigInt)]
    label_record_id: i64,
    #[diesel(sql_type=BigInt)]
    updated_at: i64,
}
impl LabelState {
    fn labels(&self) -> [Option<String>; 6] {
        [
            self.user_name.clone(),
            self.key_name.clone(),
            self.primary_name.clone(),
            self.provider_name.clone(),
            self.logical_name.clone(),
            self.single_name.clone(),
        ]
    }
}

impl StatisticsRepository {
    /// Writes only dictionary metadata through the production writer. For each
    /// key, independently compare SQL with the later batch's ordered reducer.
    pub async fn test_write_operations_key_labels(
        database: &DatabaseRuntime,
        request_record_id: i64,
        input: OperationsKeyLabelInput,
    ) -> Result<Vec<String>, PersistenceError> {
        if request_record_id <= 0
            || input.received_at < 0
            || input.record_id < 0
            || input.updated_at < 0
        {
            return Err(PersistenceError::ParamInvalid(Some(
                "invalid key label probe".into(),
            )));
        }
        database.run_projection_db(move |connection| Box::pin(async move {
            let postgres = matches!(&*connection, crate::runtime::RuntimeConnection::Postgres(_));
            async_db_execute!(connection as conn, no_models, write_transaction(PersistenceError), async move |conn| {
                crate::statistics::lock_projection_source(conn, request_record_id, postgres).await?;
                let source = source::load(conn, request_record_id).await?;
                let mut hashes = Vec::new();
                for mut incoming in storage::rows(&source)? {
                    incoming.labels = input.labels.clone();
                    incoming.label_received_at = input.received_at;
                    incoming.label_record_id = input.record_id;
                    let hash = incoming.key.hash()?;
                    let sql = "SELECT user_name,key_name,primary_name,provider_name,logical_name,single_name,label_received_at,label_record_id,updated_at FROM statistics_operations_key WHERE row_key=$1";
                    let before = diesel_async::RunQueryDsl::get_result::<LabelState>(diesel::sql_query(sql).bind::<Text,_>(hash.clone()), &mut *conn).await.optional().map_err(PersistenceError::from)?;
                    let mut expected = incoming.clone();
                    if let Some(before) = before {
                        expected.labels = before.labels();
                        expected.label_received_at = before.label_received_at;
                        expected.label_record_id = before.label_record_id;
                        expected.merge_key_labels(&incoming)?;
                    }
                    numeric::write_key(conn, &incoming, input.updated_at).await?;
                    let after = diesel_async::RunQueryDsl::get_result::<LabelState>(diesel::sql_query(sql).bind::<Text,_>(hash.clone()), &mut *conn).await.map_err(PersistenceError::from)?;
                    if after.labels() != expected.labels || after.label_received_at != expected.label_received_at || after.label_record_id != expected.label_record_id || after.updated_at != input.updated_at {
                        return Err(super::integrity("key label reducer differs from SQL"));
                    }
                    hashes.push(hash);
                }
                Ok(hashes)
            })
        })).await
    }
}

impl StatisticsRepository {
    /// Compare per-label candidate stamps with actual sequential SQL, starting
    /// from an independently persisted high watermark rather than an empty fold.
    pub async fn test_accumulator_key_label_sequence(
        database: &DatabaseRuntime,
        request_record_id: i64,
        inputs: Vec<OperationsKeyLabelInput>,
    ) -> Result<Vec<String>, PersistenceError> {
        if request_record_id <= 0
            || inputs.is_empty()
            || inputs.len() > 32
            || inputs
                .iter()
                .any(|i| i.received_at < 0 || i.record_id < 0 || i.updated_at < 0)
        {
            return Err(PersistenceError::ParamInvalid(Some(
                "invalid accumulator label sequence".into(),
            )));
        }
        database.run_projection_db(move|connection|Box::pin(async move {
            let postgres=matches!(&*connection,crate::runtime::RuntimeConnection::Postgres(_));
            async_db_execute!(connection as conn,no_models,write_transaction(PersistenceError),async move|conn| {
                crate::statistics::lock_projection_source(conn,request_record_id,postgres).await?;
                let source=source::load(conn,request_record_id).await?;
                let rows=storage::rows(&source)?;
                let mut expected=std::collections::BTreeMap::new();
                let sql="SELECT user_name,key_name,primary_name,provider_name,logical_name,single_name,label_received_at,label_record_id,updated_at FROM statistics_operations_key WHERE row_key=$1";
                for mut row in rows.iter().cloned() {
                    let hash=row.key.hash()?;
                    let before=diesel_async::RunQueryDsl::get_result::<LabelState>(diesel::sql_query(sql).bind::<Text,_>(hash.clone()),&mut *conn).await.optional().map_err(PersistenceError::from)?;
                    let mut labels=before.as_ref().map_or_else(||std::array::from_fn(|_|None),LabelState::labels);
                    let mut stamp=before.as_ref().map_or((-1,-1),|s|(s.label_received_at,s.label_record_id));
                    let first=&inputs[0];
                    let mut candidates=crate::statistics::ingest_batch::accumulator::KeyLabels::first(&first.labels,(first.received_at,first.record_id));
                    diesel_async::RunQueryDsl::execute(diesel::sql_query("SAVEPOINT key_reference"), &mut *conn).await.map_err(PersistenceError::from)?;
                    for (index,input) in inputs.iter().enumerate() {
                        if index>0 {candidates.observe(&input.labels,(input.received_at,input.record_id));}
                        row.labels=input.labels.clone();row.label_received_at=input.received_at;row.label_record_id=input.record_id;
                        numeric::write_key(conn,&row,input.updated_at).await?;
                    }
                    candidates.apply_to(&mut labels,&mut stamp);
                    let reference=diesel_async::RunQueryDsl::get_result::<LabelState>(diesel::sql_query(sql).bind::<Text,_>(hash.clone()),&mut *conn).await.map_err(PersistenceError::from)?;
                    if reference.labels()!=labels || (reference.label_received_at,reference.label_record_id)!=stamp || reference.updated_at!=inputs.last().unwrap().updated_at {return Err(super::integrity("per-label candidate differs from sequential SQL"));}
                    diesel_async::RunQueryDsl::execute(diesel::sql_query("ROLLBACK TO key_reference"), &mut *conn).await.map_err(PersistenceError::from)?;
                    diesel_async::RunQueryDsl::execute(diesel::sql_query("RELEASE key_reference"), &mut *conn).await.map_err(PersistenceError::from)?;
                    expected.insert(hash,reference);
                }
                crate::statistics::ingest_batch::accumulator::scope(true,1,crate::statistics::ingest_budget::MAX_BATCH_EXPANDED_ROWS,true,async {
                    for input in &inputs {
                        for mut row in rows.iter().cloned() {
                            row.labels=input.labels.clone();row.label_received_at=input.received_at;row.label_record_id=input.record_id;
                            numeric::write_key(conn,&row,input.updated_at).await?;
                        }
                    }
                    crate::statistics::ingest_batch::accumulator::flush(conn).await
                }).await?;
                let mut hashes=Vec::new();
                for (hash,reference) in expected {
                    let actual=diesel_async::RunQueryDsl::get_result::<LabelState>(diesel::sql_query(sql).bind::<Text,_>(hash.clone()),&mut *conn).await.map_err(PersistenceError::from)?;
                    if actual!=reference {return Err(super::integrity("collection key labels differ from sequential SQL"));}
                    hashes.push(hash);
                }
                Ok(hashes)
            })
        })).await
    }
}
