//! Filter metadata before counts, cursors, options and any detail projection.
use super::{OperationAuditRepository, OperationAuditRepositoryError};
use crate::runtime::{DatabaseBackendKind, DatabaseRuntime, DatabaseWorkload, db_execute};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use cyder_domain::{
    operation_audit::{OperationAuditError, OperationReadScope, records::*},
    user::UserOperation,
};
use diesel::{
    QueryableByName,
    sql_types::{BigInt, Nullable, Text},
};
use diesel_async::AsyncConnection;
use serde::{Deserialize, Serialize};
mod associations;
mod sql;
pub use associations::OperationAssociation;
use associations::*;
use sql::*;
type Error = OperationAuditRepositoryError;

#[derive(Clone, Debug, Default)]
pub struct OperationAuditFilters {
    pub from_ms: Option<i64>,
    pub to_ms: Option<i64>,
    pub actor_user_id: Option<i64>,
    pub kind: Option<OperationKind>,
    pub target_kind: Option<TargetKind>,
    pub target: Option<RecordTarget>,
    pub result: Option<OperationResult>,
}
impl OperationAuditFilters {
    fn validate(&self) -> Result<(), Error> {
        if self.from_ms.is_some_and(|v| v < 0)
            || self.to_ms.is_some_and(|v| v < 0)
            || self.from_ms.zip(self.to_ms).is_some_and(|(a, b)| a >= b)
            || self.actor_user_id.is_some_and(|v| v <= 0)
        {
            return Err(OperationAuditError::InvalidState.into());
        }
        if self
            .target
            .is_some_and(|v| v.kind.is_global() && v.id.is_some())
        {
            return Err(OperationAuditError::InvalidTarget.into());
        }
        Ok(())
    }
    pub fn decode_target(value: &str) -> Result<RecordTarget, Error> {
        if value.len() > 1024 {
            return Err(OperationAuditError::InvalidTarget.into());
        }
        let target: RecordTarget = URL_SAFE_NO_PAD
            .decode(value)
            .ok()
            .and_then(|v| serde_json::from_slice(&v).ok())
            .ok_or(OperationAuditError::InvalidTarget)?;
        Self {
            target: Some(target),
            ..Default::default()
        }
        .validate()?;
        Ok(target)
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OperationAuditCursor {
    pub occurred_at: i64,
    pub id: EntityId,
}
impl OperationAuditCursor {
    pub fn encode(self) -> String {
        URL_SAFE_NO_PAD.encode(format!("1:{}:{}", self.occurred_at, self.id.get()))
    }
    pub fn decode(value: &str) -> Result<Self, Error> {
        let invalid = || Error::Domain(OperationAuditError::InvalidState);
        if value.len() > 128 {
            return Err(invalid());
        }
        let bytes = URL_SAFE_NO_PAD.decode(value).map_err(|_| invalid())?;
        let wire = std::str::from_utf8(&bytes).map_err(|_| invalid())?;
        let parts = wire.split(':').collect::<Vec<_>>();
        if parts.len() != 3 || parts[0] != "1" {
            return Err(invalid());
        }
        let occurred_at = parts[1].parse::<i64>().map_err(|_| invalid())?;
        let id = parts[2]
            .parse::<i64>()
            .ok()
            .and_then(|v| EntityId::new(v).ok())
            .ok_or_else(invalid)?;
        if occurred_at < 0
            || occurred_at.to_string() != parts[1]
            || id.get().to_string() != parts[2]
        {
            return Err(invalid());
        }
        Ok(Self { occurred_at, id })
    }
}
#[derive(Clone, Debug, Serialize)]
pub struct OperationAuditItem {
    pub id: EntityId,
    pub occurred_at: i64,
    pub actor_user_id: EntityId,
    /// Current minimal identity label, never a historical role/name snapshot.
    pub actor_username: Option<String>,
    pub operation_kind: OperationKind,
    pub result: OperationResult,
    pub target_kind: TargetKind,
    pub target_id: Option<EntityId>,
    pub target: OperationAssociation,
    pub batch_counts: Option<BatchCounts>,
    pub post_commit_failure_count: usize,
}
#[derive(Debug, Serialize)]
pub struct OperationAuditPage {
    pub items: Vec<OperationAuditItem>,
    pub total: i64,
    pub next_cursor: Option<String>,
}
#[derive(Debug, Serialize)]
pub struct OperationAuditDetailRecord {
    #[serde(flatten)]
    pub header: OperationAuditItem,
    pub detail_json: RecordDetail,
}
#[derive(Debug, Serialize)]
pub struct OperationAuditDetail {
    pub record: OperationAuditDetailRecord,
    pub associations: Vec<OperationAssociation>,
}
#[derive(Debug, Serialize)]
pub struct OperationAuditActorOption {
    pub user_id: EntityId,
    pub username: Option<String>,
}
#[derive(Debug, Serialize)]
pub struct OperationAuditTargetOption {
    pub value: String,
    pub target: RecordTarget,
    pub association: OperationAssociation,
}
#[derive(Debug, Serialize)]
pub struct OperationAuditOptions {
    pub actors: Vec<OperationAuditActorOption>,
    pub actors_truncated: bool,
    pub targets: Vec<OperationAuditTargetOption>,
    pub targets_truncated: bool,
    pub kinds: Vec<OperationKind>,
    pub results: Vec<OperationResult>,
}
#[derive(QueryableByName)]
struct HeaderRow {
    #[diesel(sql_type=BigInt)]
    id: i64,
    #[diesel(sql_type=BigInt)]
    occurred_at: i64,
    #[diesel(sql_type=BigInt)]
    actor_user_id: i64,
    #[diesel(sql_type=Nullable<Text>)]
    actor_username: Option<String>,
    #[diesel(sql_type=Text)]
    operation_kind: String,
    #[diesel(sql_type=Text)]
    result: String,
    #[diesel(sql_type=Text)]
    target_kind: String,
    #[diesel(sql_type=Nullable<BigInt>)]
    target_id: Option<i64>,
    #[diesel(sql_type=Text)]
    summary_json: String,
}
#[derive(QueryableByName)]
struct NumberRow {
    #[diesel(sql_type=BigInt)]
    value: i64,
}
#[derive(QueryableByName)]
struct PayloadRow {
    #[diesel(sql_type=Text)]
    payload: String,
}
#[derive(QueryableByName)]
struct ActorRow {
    #[diesel(sql_type=BigInt)]
    user_id: i64,
    #[diesel(sql_type=Nullable<Text>)]
    username: Option<String>,
}
#[derive(QueryableByName)]
struct TargetRow {
    #[diesel(sql_type=Text)]
    kind: String,
    #[diesel(sql_type=Nullable<BigInt>)]
    id: Option<i64>,
}
fn entity(v: i64) -> Result<EntityId, Error> {
    EntityId::new(v).map_err(|_| Error::InvalidStoredEvidence)
}
fn label<T: Serialize>(v: &T) -> String {
    serde_json::to_value(v)
        .expect("closed enum")
        .as_str()
        .expect("enum label")
        .to_owned()
}
fn decode<T: serde::de::DeserializeOwned>(v: &str) -> Result<T, Error> {
    serde_json::from_value(serde_json::Value::String(v.into()))
        .map_err(|_| Error::InvalidStoredEvidence)
}
#[derive(Deserialize)]
struct Summary {
    schema: u32,
    kind: String,
    count: usize,
    modified: usize,
    noop: usize,
    failed: usize,
    unknown: usize,
    post: usize,
}
impl HeaderRow {
    fn item(self, scope: &OperationReadScope) -> Result<OperationAuditItem, Error> {
        let operation_kind: OperationKind = decode(&self.operation_kind)?;
        let result = decode(&self.result)?;
        let target_kind: TargetKind = decode(&self.target_kind)?;
        let summary: Summary =
            serde_json::from_str(&self.summary_json).map_err(|_| Error::InvalidStoredEvidence)?;
        let counts = BatchCounts {
            modified: summary.modified,
            noop: summary.noop,
            failed: summary.failed,
            unknown: summary.unknown,
        };
        let expected = match summary.kind.as_str() {
            "BATCH"
                if operation_kind.is_batch()
                    && summary.count > 0
                    && summary.count
                        == counts.modified + counts.noop + counts.failed + counts.unknown =>
            {
                counts.result()
            }
            "APPLIED" if !operation_kind.is_batch() && !operation_kind.is_reveal() => {
                OperationResult::Success
            }
            "SECRET_RELEASED" if operation_kind.is_reveal() => OperationResult::Success,
            "FAILED" if !operation_kind.is_batch() => OperationResult::Failed,
            "UNKNOWN" if !operation_kind.is_batch() => OperationResult::Unknown,
            _ => return Err(Error::InvalidStoredEvidence),
        };
        if summary.schema != DETAIL_SCHEMA_VERSION
            || result != expected
            || target_kind != operation_kind.target_kind()
            || !scope.allows_record_kind(operation_kind)
        {
            return Err(Error::InvalidStoredEvidence);
        }
        if target_kind.is_global() && self.target_id.is_some()
            || !target_kind.is_global()
                && result == OperationResult::Success
                && self.target_id.is_none()
            || operation_kind == OperationKind::ModelImport && self.target_id.is_none()
        {
            return Err(Error::InvalidStoredEvidence);
        }
        let target = RecordTarget {
            kind: target_kind,
            id: self.target_id.map(entity).transpose()?,
        };
        Ok(OperationAuditItem {
            id: entity(self.id)?,
            occurred_at: self.occurred_at,
            actor_user_id: entity(self.actor_user_id)?,
            actor_username: self.actor_username,
            operation_kind,
            result,
            target_kind,
            target_id: target.id,
            target: {
                let mut value = OperationAssociation::root(target);
                value.membership_selector =
                    operation_kind == OperationKind::UserGroupMembersReplace;
                value
            },
            batch_counts: operation_kind.is_batch().then_some(counts),
            post_commit_failure_count: summary.post,
        })
    }
}
macro_rules! resolve {
    ($conn:ident,$scope:ident,$values:ident) => {{
        apply_lookups(&mut $values, Vec::new(), &$scope);
        let queries = lookup_queries(&$values, &$scope);
        for chunk in queries.chunks(64) {
            let sql = chunk.join(" UNION ALL ");
            let found =
                diesel_async::RunQueryDsl::load::<LookupRow>(diesel::sql_query(sql), &mut *$conn)
                    .await?;
            apply_lookups(&mut $values, found, &$scope);
        }
    }};
}
impl OperationAuditRepository {
    pub async fn list(
        database: &DatabaseRuntime,
        scope: OperationReadScope,
        filters: OperationAuditFilters,
        cursor: Option<OperationAuditCursor>,
        limit: i64,
    ) -> Result<OperationAuditPage, Error> {
        if !(1..=100).contains(&limit) || cursor.is_some_and(|v| v.occurred_at < 0) {
            return Err(OperationAuditError::InvalidState.into());
        }
        let f = ReadQuery::new(&scope, filters, database.backend())?;
        database.run_domain_error(DatabaseWorkload::Foreground,move|connection|Box::pin(async move{
            let postgres=matches!(&*connection,crate::runtime::RuntimeConnection::Postgres(_));
            db_execute!(connection as conn,no_models,{
                conn.transaction::<_,Error,_>(async move|conn|{
                    if postgres{diesel_async::RunQueryDsl::execute(diesel::sql_query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY"),&mut *conn).await?;}
                    let total=diesel_async::RunQueryDsl::get_result::<NumberRow>(diesel::sql_query(format!("{} SELECT COUNT(*) AS value FROM filtered",f.cte)),&mut *conn).await?.value;
                    let cursor=cursor.map(|v|format!("WHERE occurred_at<{} OR (occurred_at={} AND id<{})",v.occurred_at,v.occurred_at,v.id.get())).unwrap_or_default();
                    let sql=f.rows(&format!("SELECT * FROM filtered {cursor} ORDER BY occurred_at DESC,id DESC LIMIT {}",limit+1));
                    let rows=diesel_async::RunQueryDsl::load::<HeaderRow>(diesel::sql_query(sql),&mut *conn).await?;
                    let mut items=rows.into_iter().map(|v|v.item(&scope)).collect::<Result<Vec<_>,_>>()?;
                    let has_more=items.len()>limit as usize;items.truncate(limit as usize);
                    let mut values=items.iter().map(|v|v.target.clone()).collect::<Vec<_>>();resolve!(conn,scope,values);
                    for (item,target) in items.iter_mut().zip(values){item.target=target;}
                    let next_cursor=has_more.then(||items.last().map(|v|OperationAuditCursor{occurred_at:v.occurred_at,id:v.id}.encode())).flatten();
                    Ok(OperationAuditPage{items,total,next_cursor})
                }).await
            })
        })).await
    }
    pub async fn detail(
        database: &DatabaseRuntime,
        scope: OperationReadScope,
        id: EntityId,
    ) -> Result<Option<OperationAuditDetail>, Error> {
        let f = ReadQuery::new(&scope, OperationAuditFilters::default(), database.backend())?;
        database.run_domain_error(DatabaseWorkload::Foreground,move|connection|Box::pin(async move{
            let postgres=matches!(&*connection,crate::runtime::RuntimeConnection::Postgres(_));
            db_execute!(connection as conn,no_models,{
                conn.transaction::<_,Error,_>(async move|conn|{
                    if postgres{diesel_async::RunQueryDsl::execute(diesel::sql_query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY"),&mut *conn).await?;}
                    let rows=diesel_async::RunQueryDsl::load::<HeaderRow>(diesel::sql_query(f.rows(&format!("SELECT * FROM filtered WHERE id={}",id.get()))),&mut *conn).await?;
                    let Some(row)=rows.into_iter().next()else{return Ok(None)};
                    let mut header=row.item(&scope)?;
                    // The authorized header is selected before the only full detail read.
                    let payload=diesel_async::RunQueryDsl::get_result::<PayloadRow>(diesel::sql_query("SELECT detail_json AS payload FROM operation_audit WHERE id=$1").bind::<BigInt,_>(id.get()),&mut *conn).await?.payload;
                    let detail_json=RecordDetail::decode(payload.as_bytes()).map_err(|_|Error::InvalidStoredEvidence)?;
                    let record=OperationRecord::try_new(OperationRecordInput{id,occurred_at:header.occurred_at,actor_user_id:header.actor_user_id,operation_kind:header.operation_kind,result:header.result,target_kind:header.target_kind,target_id:header.target_id,detail_json}).map_err(|_|Error::InvalidStoredEvidence)?.into_input();
                    let mut values=associations(&record);resolve!(conn,scope,values);
                    header.target=values.remove(0);
                    Ok(Some(OperationAuditDetail{record:OperationAuditDetailRecord{header,detail_json:record.detail_json},associations:values}))
                }).await
            })
        })).await
    }
    pub async fn options(
        database: &DatabaseRuntime,
        scope: OperationReadScope,
        filters: OperationAuditFilters,
    ) -> Result<OperationAuditOptions, Error> {
        let f = ReadQuery::new(&scope, filters, database.backend())?;
        database.run_domain_error(DatabaseWorkload::Foreground,move|connection|Box::pin(async move{
            let postgres=matches!(&*connection,crate::runtime::RuntimeConnection::Postgres(_));
            db_execute!(connection as conn,no_models,{
                conn.transaction::<_,Error,_>(async move|conn|{
                    if postgres{diesel_async::RunQueryDsl::execute(diesel::sql_query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY"),&mut *conn).await?;}
                    let actors=diesel_async::RunQueryDsl::load::<ActorRow>(diesel::sql_query(format!("{} SELECT DISTINCT f.actor_user_id AS user_id,u.username FROM filtered f LEFT JOIN users u ON u.id=f.actor_user_id ORDER BY user_id LIMIT 101",f.cte)),&mut *conn).await?;
                    let actors_truncated=actors.len()>100;
                    let actors=actors.into_iter().take(100).map(|v|Ok(OperationAuditActorOption{user_id:entity(v.user_id)?,username:v.username})).collect::<Result<Vec<_>,Error>>()?;
                    let targets=diesel_async::RunQueryDsl::load::<TargetRow>(diesel::sql_query(f.targets()),&mut *conn).await?;
                    let targets_truncated=targets.len()>100;
                    let mut values=targets.into_iter().take(100).map(|v|{let mut value=OperationAssociation::root(RecordTarget{kind:decode(&v.kind)?,id:v.id.map(entity).transpose()?});value.membership_selector=value.target.kind==TargetKind::User;Ok(value)}).collect::<Result<Vec<_>,Error>>()?;
                    resolve!(conn,scope,values);
                    let targets=values.into_iter().map(|association|{let target=association.target;OperationAuditTargetOption{value:URL_SAFE_NO_PAD.encode(serde_json::to_vec(&target).expect("target")),target,association}}).collect();
                    let rows=diesel_async::RunQueryDsl::load::<PayloadRow>(diesel::sql_query(format!("{} SELECT DISTINCT operation_kind AS payload FROM filtered ORDER BY operation_kind",f.cte)),&mut *conn).await?;
                    let kinds=rows.into_iter().map(|v|decode(&v.payload)).collect::<Result<Vec<_>,_>>()?;
                    let rows=diesel_async::RunQueryDsl::load::<PayloadRow>(diesel::sql_query(format!("{} SELECT DISTINCT result AS payload FROM filtered ORDER BY result",f.cte)),&mut *conn).await?;
                    let results=rows.into_iter().map(|v|decode(&v.payload)).collect::<Result<Vec<_>,_>>()?;
                    Ok(OperationAuditOptions{actors,actors_truncated,targets,targets_truncated,kinds,results})
                }).await
            })
        })).await
    }
}
