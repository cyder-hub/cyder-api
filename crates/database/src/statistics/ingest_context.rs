//! One request, one locked transaction. No run_db, nested transaction, or
//! cross-owner cache lives here. Existing-only families keep lazy semantics.
use super::{PersistenceError, RequestSourceRow, operations_projection, self_projection};

pub(super) struct IngestContext {
    request_record_id: i64,
    statistics_epoch: i64,
    money_refreshed: bool,
    markers: Option<Vec<super::ingest_batch::MarkerState>>,
    request: Option<RequestSourceRow>,
    operations: Option<operations_projection::PreparedOperationsSource>,
    personal: Option<self_projection::SelfSourceRow>,
}
impl IngestContext {
    pub(super) fn new(request_record_id: i64, statistics_epoch: i64) -> Self {
        Self {
            request_record_id,
            statistics_epoch,
            money_refreshed: false,
            markers: None,
            request: None,
            operations: None,
            personal: None,
        }
    }
    pub(super) fn set_markers(&mut self, markers: Vec<super::ingest_batch::MarkerState>) {
        self.markers = Some(markers);
    }
    pub(super) fn set_operations(
        &mut self,
        source: operations_projection::OperationsProjectionSource,
    ) {
        self.operations = Some(operations_projection::PreparedOperationsSource::new(source));
    }
    pub(super) fn marker_completed(&self, family: super::ingest_batch::Family) -> bool {
        self.markers.as_ref().is_some_and(|markers| {
            markers.iter().any(|marker| {
                super::ingest_batch::Family::parse(&marker.family, &marker.amount_kind).ok()
                    == Some(family)
                    && marker.status != "PENDING"
            })
        })
    }
    pub(super) fn check_marker(
        &self,
        family: &str,
        kind: &str,
        calculated: &[u8],
        pending: &[u8],
    ) -> Result<Option<super::StatisticsIngestOutcome>, PersistenceError> {
        let Some(markers) = &self.markers else {
            return Ok(None);
        };
        let marker = markers
            .iter()
            .find(|m| m.family == family && m.amount_kind == kind)
            .ok_or_else(|| {
                PersistenceError::DatabaseFatal(Some("unselected statistics family".into()))
            })?;
        let expected = if marker.status == "PENDING" {
            pending
        } else {
            calculated
        };
        if marker.source_fingerprint != expected {
            return Err(PersistenceError::DatabaseDup(Some(
                "statistics batch source fingerprint conflict".into(),
            )));
        }
        Ok((marker.status != "PENDING").then_some(super::StatisticsIngestOutcome::Existing))
    }
    pub(super) fn request_record_id(&self) -> i64 {
        self.request_record_id
    }
    pub(super) fn statistics_epoch(&self) -> i64 {
        self.statistics_epoch
    }
    pub(super) fn money_refreshed(&self) -> bool {
        self.money_refreshed
    }
    pub(super) fn mark_money_refreshed(&mut self) {
        self.money_refreshed = true;
    }
    pub(super) async fn request<C>(
        &mut self,
        conn: &mut C,
    ) -> Result<RequestSourceRow, PersistenceError>
    where
        C: diesel_async::AsyncConnection + Send,
        C::Backend: 'static
            + diesel::backend::DieselReserveSpecialization
            + diesel::sql_types::HasSqlType<diesel::sql_types::BigInt>
            + diesel::sql_types::HasSqlType<diesel::sql_types::Text>
            + diesel::sql_types::HasSqlType<diesel::sql_types::Binary>
            + diesel::sql_types::HasSqlType<diesel::sql_types::Bool>,
        i64: diesel::deserialize::FromSql<diesel::sql_types::BigInt, C::Backend>
            + diesel::serialize::ToSql<diesel::sql_types::BigInt, C::Backend>,
        String: diesel::deserialize::FromSql<diesel::sql_types::Text, C::Backend>
            + diesel::serialize::ToSql<diesel::sql_types::Text, C::Backend>,
        str: diesel::serialize::ToSql<diesel::sql_types::Text, C::Backend>,
        Vec<u8>: diesel::deserialize::FromSql<diesel::sql_types::Binary, C::Backend>
            + diesel::serialize::ToSql<diesel::sql_types::Binary, C::Backend>,
        bool: diesel::deserialize::FromSql<diesel::sql_types::Bool, C::Backend>
            + diesel::serialize::ToSql<diesel::sql_types::Bool, C::Backend>,
    {
        if self.request.is_none() {
            crate::statistics::ingest_batch::check_budget()?;
            self.request = Some(diesel_async::RunQueryDsl::get_result::<RequestSourceRow>(diesel::sql_query("SELECT record_id,api_key_id,downstream_protocol,operation,status,received_at,total_duration_ms,first_token_after_ms,evidence_content_sha256 FROM request_record WHERE record_id=$1").bind::<diesel::sql_types::BigInt,_>(self.request_record_id), conn).await.map_err(PersistenceError::from)?);
        }
        Ok(self.request.as_ref().expect("loaded above").clone())
    }
    pub(super) async fn operations<C>(
        &mut self,
        conn: &mut C,
    ) -> Result<&mut operations_projection::PreparedOperationsSource, PersistenceError>
    where
        C: diesel_async::AsyncConnection + Send,
        C::Backend: 'static
            + diesel::backend::DieselReserveSpecialization
            + diesel::sql_types::HasSqlType<diesel::sql_types::BigInt>
            + diesel::sql_types::HasSqlType<diesel::sql_types::Text>
            + diesel::sql_types::HasSqlType<diesel::sql_types::Binary>
            + diesel::sql_types::HasSqlType<diesel::sql_types::Bool>,
        i64: diesel::deserialize::FromSql<diesel::sql_types::BigInt, C::Backend>
            + diesel::serialize::ToSql<diesel::sql_types::BigInt, C::Backend>,
        String: diesel::deserialize::FromSql<diesel::sql_types::Text, C::Backend>
            + diesel::serialize::ToSql<diesel::sql_types::Text, C::Backend>,
        str: diesel::serialize::ToSql<diesel::sql_types::Text, C::Backend>,
        Vec<u8>: diesel::deserialize::FromSql<diesel::sql_types::Binary, C::Backend>
            + diesel::serialize::ToSql<diesel::sql_types::Binary, C::Backend>,
        bool: diesel::deserialize::FromSql<diesel::sql_types::Bool, C::Backend>
            + diesel::serialize::ToSql<diesel::sql_types::Bool, C::Backend>,
    {
        if self.operations.is_none() {
            self.operations = Some(operations_projection::PreparedOperationsSource::new(
                operations_projection::load(conn, self.request_record_id).await?,
            ));
        }
        Ok(self.operations.as_mut().expect("loaded above"))
    }
    pub(super) async fn personal<C>(
        &mut self,
        conn: &mut C,
    ) -> Result<&self_projection::SelfSourceRow, PersistenceError>
    where
        C: diesel_async::AsyncConnection + Send,
        C::Backend: 'static
            + diesel::backend::DieselReserveSpecialization
            + diesel::sql_types::HasSqlType<diesel::sql_types::BigInt>
            + diesel::sql_types::HasSqlType<diesel::sql_types::Text>
            + diesel::sql_types::HasSqlType<diesel::sql_types::Binary>
            + diesel::sql_types::HasSqlType<diesel::sql_types::Bool>,
        i64: diesel::deserialize::FromSql<diesel::sql_types::BigInt, C::Backend>
            + diesel::serialize::ToSql<diesel::sql_types::BigInt, C::Backend>,
        String: diesel::deserialize::FromSql<diesel::sql_types::Text, C::Backend>
            + diesel::serialize::ToSql<diesel::sql_types::Text, C::Backend>,
        str: diesel::serialize::ToSql<diesel::sql_types::Text, C::Backend>,
        Vec<u8>: diesel::deserialize::FromSql<diesel::sql_types::Binary, C::Backend>
            + diesel::serialize::ToSql<diesel::sql_types::Binary, C::Backend>,
        bool: diesel::deserialize::FromSql<diesel::sql_types::Bool, C::Backend>
            + diesel::serialize::ToSql<diesel::sql_types::Bool, C::Backend>,
    {
        if self.personal.is_none() {
            self.personal = Some(self_projection::load_source(conn, self.request_record_id).await?);
        }
        Ok(self.personal.as_ref().expect("loaded above"))
    }
}

#[cfg(any(test, feature = "test-support"))]
impl super::StatisticsRepository {
    /// Exercise connection-local family composition under one real request lock
    /// and transaction. Not a production batch entry or a second writer.
    pub async fn test_ingest_request_transaction(
        database: &super::DatabaseRuntime,
        request_record_id: i64,
        items: Vec<super::StatisticsPendingItem>,
        ingested_at: i64,
    ) -> Result<Vec<super::StatisticsIngestOutcome>, PersistenceError> {
        if request_record_id <= 0
            || ingested_at < 0
            || items.len() > 6
            || items
                .iter()
                .any(|item| item.request_record_id != request_record_id)
        {
            return Err(PersistenceError::ParamInvalid(Some(
                "invalid test transaction identity".into(),
            )));
        }
        let epoch = super::statistics_epoch(database);
        database
            .run_projection_db(move |connection| {
                Box::pin(async move {
                    let postgres =
                        matches!(&*connection, crate::runtime::RuntimeConnection::Postgres(_));
                    super::async_db_execute!(
                        connection as conn,
                        no_models,
                        write_transaction(PersistenceError),
                        async move |conn| {
                            if epoch == super::STATISTICS_SCHEMA_EPOCH {
                                super::lock_projection_source(conn, request_record_id, postgres)
                                    .await?;
                            }
                            let mut context = IngestContext::new(request_record_id, epoch);
                            let mut outcomes = Vec::with_capacity(items.len());
                            for item in items {
                                let outcome =
                                    match (item.family.as_str(), item.amount_kind.as_str()) {
                                        ("REQUEST", "NONE") => {
                                            Self::ingest_request_on_connection(
                                                conn,
                                                &mut context,
                                                ingested_at,
                                            )
                                            .await?
                                        }
                                        ("USAGE", "NONE") => {
                                            Self::ingest_usage_on_connection(
                                                conn,
                                                &mut context,
                                                ingested_at,
                                            )
                                            .await?
                                        }
                                        ("MONEY", "VALUATION_SOURCE") => {
                                            Self::ingest_money_on_connection(
                                                conn,
                                                &mut context,
                                                super::StatisticsMoneyKind::Valuation,
                                                false,
                                                ingested_at,
                                            )
                                            .await?
                                        }
                                        ("MONEY", "WALLET_SOURCE") => {
                                            Self::ingest_money_on_connection(
                                                conn,
                                                &mut context,
                                                super::StatisticsMoneyKind::WalletDebit,
                                                false,
                                                ingested_at,
                                            )
                                            .await?
                                        }
                                        ("MONEY", "VALUATION_USD") => {
                                            Self::ingest_money_on_connection(
                                                conn,
                                                &mut context,
                                                super::StatisticsMoneyKind::Valuation,
                                                true,
                                                ingested_at,
                                            )
                                            .await?
                                        }
                                        ("MONEY", "WALLET_USD") => {
                                            Self::ingest_money_on_connection(
                                                conn,
                                                &mut context,
                                                super::StatisticsMoneyKind::WalletDebit,
                                                true,
                                                ingested_at,
                                            )
                                            .await?
                                        }
                                        _ => {
                                            return Err(PersistenceError::ParamInvalid(Some(
                                                "invalid test family".into(),
                                            )));
                                        }
                                    };
                                outcomes.push(outcome);
                            }
                            Ok(outcomes)
                        }
                    )
                })
            })
            .await
    }
}
