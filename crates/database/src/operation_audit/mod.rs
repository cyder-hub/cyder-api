//! Durable append primitives. Business repositories pass their existing
//! transaction connection; this module never opens a second business transaction.

use std::any::TypeId;

use cyder_domain::{
    operation_audit::{
        AuditSummary, AuditedOperation, OPERATION_AUDIT_SCHEMA_VERSION, OperationActor,
        OperationAuditError, OperationId, OperationKind, OperationLinks, OperationPhase,
        OperationReadScope, OperationResult, OperationStage, OperationTarget,
    },
    request_evidence::RequestRecordId,
    user::{UserIdentity, UserRole},
};
use diesel::{
    QueryableByName,
    backend::DieselReserveSpecialization,
    deserialize::FromSql,
    serialize::ToSql,
    sql_types::{BigInt, Bool, HasSqlType, Nullable, Text},
};
use diesel_async::{AsyncConnection, TransactionManager};
use serde::Deserialize;
use thiserror::Error;

use crate::{
    error::PersistenceError,
    runtime::{DatabaseRuntime, DatabaseWorkload, db_execute},
};

pub(crate) mod mutation;
pub use mutation::DatabaseMutationAudit;
pub(crate) mod self_security;
pub use self_security::SelfSecurityAudit;
pub(crate) mod user_key;
pub use user_key::UserKeyAudit;
mod wallet;
pub use wallet::DatabaseWalletAdjustmentAudit;
mod read;
pub use read::{
    OperationAuditActorOption, OperationAuditCursor, OperationAuditDetail, OperationAuditFilters,
    OperationAuditItem, OperationAuditOptions, OperationAuditPage, OperationAuditSummaryView,
    OperationAuditTargetOption,
};

#[derive(Debug, Error)]
pub enum OperationAuditRepositoryError {
    #[error("operation audit requires the caller's durable transaction")]
    TransactionRequired,
    #[error("operation audit cannot use a rebuildable SQLite projection connection")]
    DurableConnectionRequired,
    #[error("operation audit idempotency key conflicts with stored evidence")]
    Conflict,
    #[error("stored operation audit evidence violates its contract")]
    InvalidStoredEvidence,
    #[error(transparent)]
    Domain(#[from] OperationAuditError),
    #[error(transparent)]
    Persistence(#[from] PersistenceError),
}

impl From<diesel::result::Error> for OperationAuditRepositoryError {
    fn from(error: diesel::result::Error) -> Self {
        Self::Persistence(error.into())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AuditAppendOutcome {
    Inserted,
    AlreadyPresent,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OperationAuditRecord {
    pub operation: AuditedOperation,
    pub stages: Vec<OperationStage>,
}

#[derive(QueryableByName)]
struct PayloadRow {
    #[diesel(sql_type = Text)]
    payload: String,
}

#[derive(QueryableByName)]
struct NumberRow {
    #[diesel(sql_type = BigInt)]
    value: i64,
}

#[derive(QueryableByName)]
struct VisibilityRow {
    #[diesel(sql_type = Text)]
    operation_kind: String,
    #[diesel(sql_type = BigInt)]
    actor_user_id: i64,
}

fn json<T: serde::Serialize>(value: &T) -> Result<String, OperationAuditRepositoryError> {
    serde_json::to_string(value).map_err(|_| OperationAuditRepositoryError::InvalidStoredEvidence)
}

fn label<T: serde::Serialize>(value: &T) -> Result<String, OperationAuditRepositoryError> {
    serde_json::from_str::<String>(&json(value)?)
        .map_err(|_| OperationAuditRepositoryError::InvalidStoredEvidence)
}

fn decode_label<T: serde::de::DeserializeOwned>(
    value: &str,
) -> Result<T, OperationAuditRepositoryError> {
    serde_json::from_str(&json(&value)?)
        .map_err(|_| OperationAuditRepositoryError::InvalidStoredEvidence)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ActorWire {
    identity: UserIdentity,
    role: UserRole,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RootWire {
    id: OperationId,
    actor: ActorWire,
    kind: OperationKind,
    target: OperationTarget,
    summary: AuditSummary,
    occurred_at: i64,
    revision: Option<i64>,
    links: OperationLinks,
    schema_version: u32,
    denied: bool,
}

fn decode_root(payload: &str) -> Result<AuditedOperation, OperationAuditRepositoryError> {
    let root: RootWire = serde_json::from_str(payload)
        .map_err(|_| OperationAuditRepositoryError::InvalidStoredEvidence)?;
    if root.schema_version != OPERATION_AUDIT_SCHEMA_VERSION {
        return Err(OperationAuditRepositoryError::InvalidStoredEvidence);
    }
    let actor = OperationActor::from_verified_identity(root.actor.identity, root.actor.role)?;
    let constructor = if root.denied {
        AuditedOperation::denied_attempt
    } else {
        AuditedOperation::new
    };
    Ok(constructor(
        root.id,
        actor,
        root.kind,
        root.target,
        root.summary,
        root.occurred_at,
        root.revision,
        root.links,
    )?)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StageWire {
    operation_id: OperationId,
    sequence: u32,
    phase: OperationPhase,
    result: OperationResult,
    occurred_at: i64,
    request_id: Option<RequestRecordId>,
}

fn decode_stages(
    root: &AuditedOperation,
    rows: Vec<PayloadRow>,
) -> Result<Vec<OperationStage>, OperationAuditRepositoryError> {
    let mut stages: Vec<OperationStage> = Vec::new();
    for row in rows {
        let wire: StageWire = serde_json::from_str(&row.payload)
            .map_err(|_| OperationAuditRepositoryError::InvalidStoredEvidence)?;
        let stage = if let Some(previous) = stages.last() {
            previous.follow(wire.phase, wire.result, wire.occurred_at, wire.request_id)?
        } else {
            OperationStage::first(
                root,
                wire.phase,
                wire.result,
                wire.occurred_at,
                wire.request_id,
            )?
        };
        if wire.operation_id != stage.operation_id() || wire.sequence != stage.sequence() {
            return Err(OperationAuditRepositoryError::InvalidStoredEvidence);
        }
        stages.push(stage);
    }
    Ok(stages)
}

/// Append to the existing transaction and FULL SQLite channel. No independent
/// transaction is created, even when the root and first stage are new. The
/// deferred root→stage-0 FK also makes committing an orphan root impossible.
pub async fn append_in_transaction<C>(
    connection: &mut C,
    operation: &AuditedOperation,
    stage: &OperationStage,
) -> Result<AuditAppendOutcome, OperationAuditRepositoryError>
where
    C: AsyncConnection + Send,
    for<'a> &'a mut C: diesel_async::RunQueryDsl<C>,
    C::Backend: 'static
        + DieselReserveSpecialization
        + HasSqlType<BigInt>
        + HasSqlType<Text>
        + HasSqlType<Bool>,
    i64: ToSql<BigInt, C::Backend> + FromSql<BigInt, C::Backend>,
    bool: ToSql<Bool, C::Backend>,
    str: ToSql<Text, C::Backend>,
    String: FromSql<Text, C::Backend>,
{
    if C::TransactionManager::transaction_manager_status_mut(connection)
        .transaction_depth()?
        .is_none()
    {
        return Err(OperationAuditRepositoryError::TransactionRequired);
    }
    if TypeId::of::<C::Backend>() == TypeId::of::<diesel::sqlite::Sqlite>() {
        let mode = diesel_async::RunQueryDsl::get_result::<NumberRow>(
            diesel::sql_query(
                "SELECT CAST(synchronous AS BIGINT) AS value FROM pragma_synchronous",
            ),
            &mut *connection,
        )
        .await?
        .value;
        if mode < 2 {
            return Err(OperationAuditRepositoryError::DurableConnectionRequired);
        }
    }
    if stage.operation_id() != operation.id() {
        return Err(OperationAuditRepositoryError::Conflict);
    }
    let root_payload = json(operation)?;
    let target_key = json(operation.target())?;
    let kind = label(&operation.kind())?;
    let permission = label(&operation.kind().permission())?;
    let boundary = label(&operation.kind().boundary())?;
    let target_kind = label(&operation.target().kind())?;
    diesel_async::RunQueryDsl::execute(diesel::sql_query(
        "INSERT INTO operation_audit(id,actor_user_id,actor_role,actor_username,operation_kind,permission,boundary,target_kind,target_key,occurred_at,revision,parent_operation_id,request_id,schema_version,denied,root_payload) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15,$16) ON CONFLICT(id) DO NOTHING")
        .bind::<BigInt,_>(operation.id().get()).bind::<BigInt,_>(operation.actor().user_id())
        .bind::<Text,_>(operation.actor().role().as_str()).bind::<Text,_>(operation.actor().identity().username().as_str())
        .bind::<Text,_>(&kind).bind::<Text,_>(&permission).bind::<Text,_>(&boundary)
        .bind::<Text,_>(&target_kind).bind::<Text,_>(&target_key).bind::<BigInt,_>(operation.occurred_at())
        .bind::<Nullable<BigInt>,_>(operation.revision()).bind::<Nullable<BigInt>,_>(operation.links().parent_operation_id.map(OperationId::get))
        .bind::<Nullable<Text>,_>(operation.links().request_id.as_ref().map(RequestRecordId::as_str))
        .bind::<BigInt,_>(i64::from(OPERATION_AUDIT_SCHEMA_VERSION)).bind::<Bool,_>(operation.is_denied_attempt())
        .bind::<Text,_>(&root_payload), &mut *connection).await?;
    // Lock the immutable root to serialize concurrent stage appends on PG.
    let lock = if TypeId::of::<C::Backend>() == TypeId::of::<diesel::pg::Pg>() {
        " FOR UPDATE"
    } else {
        ""
    };
    let stored = diesel_async::RunQueryDsl::get_result::<PayloadRow>(
        diesel::sql_query(format!(
            "SELECT root_payload AS payload FROM operation_audit WHERE id=$1{lock}"
        ))
        .bind::<BigInt, _>(operation.id().get()),
        &mut *connection,
    )
    .await?;
    if stored.payload != root_payload {
        return Err(OperationAuditRepositoryError::Conflict);
    }
    let rows = diesel_async::RunQueryDsl::load::<PayloadRow>(diesel::sql_query(
        "SELECT stage_payload AS payload FROM operation_audit_stage WHERE operation_id=$1 ORDER BY sequence LIMIT 5")
        .bind::<BigInt,_>(operation.id().get()), &mut *connection).await?;
    let stages = decode_stages(operation, rows)?;
    if let Some(existing) = stages.get(stage.sequence() as usize) {
        return if existing == stage {
            Ok(AuditAppendOutcome::AlreadyPresent)
        } else {
            Err(OperationAuditRepositoryError::Conflict)
        };
    }
    let expected = if let Some(previous) = stages.last() {
        previous.follow(
            stage.phase(),
            stage.result(),
            stage.occurred_at(),
            stage.request_id().cloned(),
        )?
    } else {
        OperationStage::first(
            operation,
            stage.phase(),
            stage.result(),
            stage.occurred_at(),
            stage.request_id().cloned(),
        )?
    };
    if &expected != stage {
        return Err(OperationAuditRepositoryError::Conflict);
    }
    diesel_async::RunQueryDsl::execute(diesel::sql_query(
        "INSERT INTO operation_audit_stage(operation_id,sequence,phase,result,occurred_at,request_id,stage_payload) VALUES($1,$2,$3,$4,$5,$6,$7)")
        .bind::<BigInt,_>(stage.operation_id().get()).bind::<BigInt,_>(i64::from(stage.sequence()))
        .bind::<Text,_>(label(&stage.phase())?).bind::<Text,_>(label(&stage.result())?)
        .bind::<BigInt,_>(stage.occurred_at()).bind::<Nullable<Text>,_>(stage.request_id().map(RequestRecordId::as_str))
        .bind::<Text,_>(json(stage)?), connection).await?;
    Ok(AuditAppendOutcome::Inserted)
}

pub struct OperationAuditRepository;

impl OperationAuditRepository {
    /// Startup-only settlement of commands whose previous process left no
    /// result. This appends UNKNOWN and never runs the original action.
    /// The caller must finish this before admitting work for the new process.
    pub async fn settle_interrupted_executions(
        database: &DatabaseRuntime,
        occurred_at: i64,
    ) -> Result<usize, OperationAuditRepositoryError> {
        database.run_domain_error(DatabaseWorkload::Foreground, move |connection| {
            Box::pin(async move {
                db_execute!(connection as conn, no_models, write_transaction(OperationAuditRepositoryError), async move |conn| {
                    let roots = diesel_async::RunQueryDsl::load::<PayloadRow>(diesel::sql_query(
                        "SELECT a.root_payload AS payload FROM operation_audit a JOIN operation_audit_stage s ON s.operation_id=a.id AND s.sequence=0 WHERE s.phase='STARTED' AND NOT EXISTS (SELECT 1 FROM operation_audit_stage t WHERE t.operation_id=a.id AND t.sequence>0) ORDER BY a.id LIMIT 100"), &mut *conn).await?;
                    let count = roots.len();
                    for row in roots {
                        let operation = decode_root(&row.payload)?;
                        let rows = diesel_async::RunQueryDsl::load::<PayloadRow>(diesel::sql_query(
                            "SELECT stage_payload AS payload FROM operation_audit_stage WHERE operation_id=$1 ORDER BY sequence LIMIT 5")
                            .bind::<BigInt,_>(operation.id().get()), &mut *conn).await?;
                        let stages = decode_stages(&operation, rows)?;
                        let [previous] = stages.as_slice() else { return Err(OperationAuditRepositoryError::InvalidStoredEvidence); };
                        if previous.phase() != OperationPhase::Started {
                            return Err(OperationAuditRepositoryError::InvalidStoredEvidence);
                        }
                        let unknown = previous.follow(OperationPhase::Unknown, OperationResult::Unknown, occurred_at.max(previous.occurred_at()), None)?;
                        append_in_transaction(conn, &operation, &unknown).await?;
                    }
                    Ok(count)
                })
            })
        }).await
    }

    /// Standalone access/external/denied evidence and subsequent known phases.
    /// COMMITTED must instead be appended by the actual business transaction.
    pub async fn record_stage(
        database: &DatabaseRuntime,
        operation: AuditedOperation,
        stage: OperationStage,
    ) -> Result<AuditAppendOutcome, OperationAuditRepositoryError> {
        if stage.phase() == OperationPhase::Committed {
            return Err(OperationAuditRepositoryError::TransactionRequired);
        }
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    db_execute!(
                        connection as conn,
                        no_models,
                        write_transaction(OperationAuditRepositoryError),
                        async move |conn| { append_in_transaction(conn, &operation, &stage).await }
                    )
                })
            })
            .await
    }

    pub async fn get(
        database: &DatabaseRuntime,
        id: OperationId,
        scope: OperationReadScope,
    ) -> Result<Option<OperationAuditRecord>, OperationAuditRepositoryError> {
        database.run_domain_error(DatabaseWorkload::Foreground, move |connection| {
            Box::pin(async move {
                db_execute!(connection as conn, no_models, write_transaction(OperationAuditRepositoryError), async move |conn| {
                    let visible = diesel_async::RunQueryDsl::get_result::<VisibilityRow>(diesel::sql_query(
                        "SELECT operation_kind, actor_user_id FROM operation_audit WHERE id=$1")
                        .bind::<BigInt,_>(id.get()), &mut *conn).await.optional()?;
                    let Some(visible) = visible else { return Ok(None); };
                    if !scope.allows(decode_label(&visible.operation_kind)?, visible.actor_user_id) { return Ok(None); }
                    let payload = diesel_async::RunQueryDsl::get_result::<PayloadRow>(diesel::sql_query(
                        "SELECT root_payload AS payload FROM operation_audit WHERE id=$1")
                        .bind::<BigInt,_>(id.get()), &mut *conn).await?;
                    let operation = decode_root(&payload.payload)?;
                    if operation.id() != id || !scope.allows(operation.kind(),operation.actor().user_id()) {
                        return Err(OperationAuditRepositoryError::InvalidStoredEvidence);
                    }
                    let rows = diesel_async::RunQueryDsl::load::<PayloadRow>(diesel::sql_query(
                        "SELECT stage_payload AS payload FROM operation_audit_stage WHERE operation_id=$1 ORDER BY sequence LIMIT 5")
                        .bind::<BigInt,_>(id.get()), conn).await?;
                    let stages = decode_stages(&operation, rows)?;
                    if stages.is_empty() { return Err(OperationAuditRepositoryError::InvalidStoredEvidence); }
                    Ok(Some(OperationAuditRecord { operation, stages }))
                })
            })
        }).await
    }
}
