//! Candidate Evidence V20 terminal writer. The V19 graph writer remains the
//! single implementation of Usage V2, Cost V6, Settlement V3 and ledger rows;
//! V20 adds an immutable UserIdentity and the User-owned request projection.

use cyder_domain::request_evidence::v20::EvidenceEnvelopeV20;
use diesel::{
    OptionalExtension, QueryableByName,
    backend::DieselReserveSpecialization,
    deserialize::FromSql,
    serialize::ToSql,
    sql_types::{BigInt, Binary, Bool, HasSqlType, Text},
};
use thiserror::Error;

use crate::{
    error::PersistenceError,
    runtime::{DatabaseRuntime, DatabaseWorkload, db_execute as async_db_execute},
    sensitive_content::{
        PreparedSensitiveContentSummaryV1, SensitiveSummaryRepository,
        SensitiveSummaryRepositoryError,
    },
    terminal_v19::{
        TerminalRequestInputV19, TerminalStoreV19Error, decode_digest, insert_terminal_graph,
        load_existing_digest, validate_input,
    },
};

#[derive(Clone, Debug)]
pub struct TerminalRequestInputV20 {
    pub graph: TerminalRequestInputV19,
    pub envelope: EvidenceEnvelopeV20,
    pub sensitive_content_summary: Option<PreparedSensitiveContentSummaryV1>,
}

impl TerminalRequestInputV20 {
    pub fn canonical_size_bytes(&self) -> usize {
        self.envelope.canonical_size_bytes()
            + self
                .graph
                .diagnostic_context
                .as_ref()
                .map_or(0, |context| context.canonical_size_bytes())
            + self
                .sensitive_content_summary
                .as_ref()
                .map_or(0, |summary| summary.canonical_size_bytes())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TerminalPersistOutcomeV20 {
    Inserted,
    Existing,
}

#[derive(Debug, Error)]
pub enum TerminalStoreV20Error {
    #[error(transparent)]
    Persistence(#[from] PersistenceError),
    #[error(transparent)]
    Graph(#[from] TerminalStoreV19Error),
    #[error("V20 terminal input does not match its frozen graph")]
    InvalidInput,
    #[error("User, Key and Credit Account do not have one frozen owner")]
    OwnerMismatch,
    #[error("request identity already exists with a different V20 graph")]
    IdempotencyConflict,
}

impl From<diesel::result::Error> for TerminalStoreV20Error {
    fn from(value: diesel::result::Error) -> Self {
        Self::Persistence(value.into())
    }
}
impl From<SensitiveSummaryRepositoryError> for TerminalStoreV20Error {
    fn from(error: SensitiveSummaryRepositoryError) -> Self {
        match error {
            SensitiveSummaryRepositoryError::Invalid => Self::InvalidInput,
            SensitiveSummaryRepositoryError::Persistence(error) => Self::Persistence(error),
        }
    }
}

#[derive(QueryableByName)]
struct OwnerRow {
    #[diesel(sql_type = BigInt)]
    id: i64,
}

pub struct TerminalStoreV20;

impl TerminalStoreV20 {
    pub async fn persist(
        database: &DatabaseRuntime,
        input: TerminalRequestInputV20,
    ) -> Result<TerminalPersistOutcomeV20, TerminalStoreV20Error> {
        validate_input(&input.graph)?;
        if input.graph.envelope != *input.envelope.graph() {
            return Err(TerminalStoreV20Error::InvalidInput);
        }
        if let Some(prepared) = &input.sensitive_content_summary {
            let summary = prepared.validate()?;
            let facts = summary.input();
            if summary.request_id() != input.envelope.request_id()
                || facts.user_id != input.envelope.user_identity().user_id()
                || input
                    .envelope
                    .request_record()
                    .execution
                    .as_ref()
                    .is_some_and(|execution| {
                        execution
                            .components
                            .iter()
                            .find(|component| {
                                component.role
                                    == cyder_domain::usage::v2::UsageComponentRole::Primary
                            })
                            .is_none_or(|component| {
                                facts.provider_id != Some(component.provider_id)
                            })
                    })
                || (input.envelope.request_record().operation
                    != cyder_domain::enums::RequestOperation::Conversation
                    && facts.status
                        != cyder_domain::sensitive_content::EvaluationStatus::NotApplicable)
            {
                return Err(TerminalStoreV20Error::InvalidInput);
            }
        }
        let digest = decode_digest(input.envelope.content_digest())?;
        let request_id = input.envelope.request_id().as_str().to_owned();
        let transaction_id = input
            .envelope
            .graph()
            .terminal_credit()
            .and_then(|credit| credit.transaction)
            .map(|_| database.id_generator().generate_id());
        let statistics_epoch = crate::statistics::statistics_epoch(database);
        let summary_enabled = database.statistics_summary_enabled();
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    let postgres =
                        matches!(&*connection, crate::runtime::RuntimeConnection::Postgres(_));
                    async_db_execute!(
                        connection as conn,
                        no_models,
                        write_transaction(TerminalStoreV20Error),
                        async move |conn| {
                            if summary_enabled {
                                crate::statistics::summary::lock_rebuild_shared(conn, postgres)
                                    .await?;
                            }

                            if let Some(existing) = load_existing_digest(conn, &request_id).await? {
                                let sensitive_digest =
                                    SensitiveSummaryRepository::digest_in_transaction(
                                        conn,
                                        &request_id,
                                    )
                                    .await?;
                                let diagnostic_digest = input
                                    .graph
                                    .diagnostic_context
                                    .as_ref()
                                    .map(|context| context.digest.as_slice());
                                return if existing.evidence_content_sha256 == digest
                                    && existing.diagnostic_context_sha256.as_deref()
                                        == diagnostic_digest
                                    && sensitive_digest.as_deref()
                                        == input
                                            .sensitive_content_summary
                                            .as_ref()
                                            .map(|summary| summary.digest.as_slice())
                                {
                                    Ok(TerminalPersistOutcomeV20::Existing)
                                } else {
                                    Err(TerminalStoreV20Error::IdempotencyConflict)
                                };
                            }
                            let identity = input.envelope.user_identity();
                            let account_id = input
                                .graph
                                .envelope
                                .request_record()
                                .execution
                                .as_ref()
                                .and_then(|execution| execution.credit.as_ref())
                                .map(|credit| credit.credit_account_id);
                            if !owner_matches(
                                conn,
                                identity.user_id(),
                                identity.username().as_str(),
                                input.envelope.request_record().api_key_id,
                                account_id,
                            )
                            .await?
                            {
                                return Err(TerminalStoreV20Error::OwnerMismatch);
                            }
                            insert_terminal_graph(
                                conn,
                                &input.graph,
                                &digest,
                                transaction_id,
                                Some(identity),
                                statistics_epoch,
                            )
                            .await?;
                            if let Some(summary) = &input.sensitive_content_summary {
                                SensitiveSummaryRepository::insert_in_transaction(
                                    conn,
                                    input.graph.record_id,
                                    summary,
                                )
                                .await?;
                            }
                            Ok(TerminalPersistOutcomeV20::Inserted)
                        }
                    )
                })
            })
            .await
    }
}

async fn owner_matches<C>(
    conn: &mut C,
    user_id: i64,
    username: &str,
    api_key_id: i64,
    account_id: Option<i64>,
) -> Result<bool, TerminalStoreV20Error>
where
    C: diesel_async::AsyncConnection + Send,
    for<'a> &'a mut C: diesel_async::RunQueryDsl<C>,
    C::Backend: 'static
        + DieselReserveSpecialization
        + HasSqlType<BigInt>
        + HasSqlType<Binary>
        + HasSqlType<Bool>
        + HasSqlType<Text>,
    i64: ToSql<BigInt, C::Backend> + FromSql<BigInt, C::Backend>,
    bool: ToSql<Bool, C::Backend> + FromSql<Bool, C::Backend>,
    str: ToSql<Text, C::Backend>,
    String: FromSql<Text, C::Backend>,
    Vec<u8>: ToSql<Binary, C::Backend> + FromSql<Binary, C::Backend>,
    OwnerRow: diesel::deserialize::FromSqlRow<diesel::sql_types::Untyped, C::Backend>,
{
    let row = diesel_async::RunQueryDsl::get_result::<OwnerRow>(
        crate::terminal_v19::lookup::Owner::new(user_id, username, api_key_id, account_id),
        conn,
    )
    .await
    .optional()?;
    Ok(row.is_some_and(|value| value.id == user_id))
}
