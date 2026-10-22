//! Current business authorization precedes payload, count, option and link reads.
//! Every response uses one repeatable, read-only database snapshot.
use super::*;
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use cyder_domain::operation_audit::{OperationBoundary, TargetKind};
use cyder_domain::user::UserOperation;
use serde::Serialize;

#[derive(Clone, Debug, Default)]
pub struct OperationAuditFilters {
    pub from_ms: Option<i64>,
    pub to_ms: Option<i64>,
    pub actor_user_id: Option<i64>,
    pub kind: Option<OperationKind>,
    pub target_kind: Option<TargetKind>,
    pub target: Option<OperationTarget>,
    /// These describe the current last stage, rather than an earlier success.
    pub phase: Option<OperationPhase>,
    pub result: Option<OperationResult>,
    pub parent_operation_id: Option<OperationId>,
    pub request_id: Option<RequestRecordId>,
}
impl OperationAuditFilters {
    fn validate(&self) -> Result<(), OperationAuditRepositoryError> {
        if self.from_ms.is_some_and(|v| v < 0)
            || self.to_ms.is_some_and(|v| v < 0)
            || self.from_ms.zip(self.to_ms).is_some_and(|(a, b)| a >= b)
            || self.actor_user_id.is_some_and(|v| v <= 0)
        {
            return Err(OperationAuditError::InvalidState.into());
        }
        if let Some(target) = &self.target {
            target.validate()?;
        }
        if self
            .request_id
            .as_ref()
            .is_some_and(|v| RequestRecordId::parse(v.as_str()).is_err())
        {
            return Err(OperationAuditError::InvalidLink.into());
        }
        Ok(())
    }
    pub fn decode_target(value: &str) -> Result<OperationTarget, OperationAuditRepositoryError> {
        if value.len() > 1024 {
            return Err(OperationAuditError::InvalidTarget.into());
        }
        let bytes = URL_SAFE_NO_PAD
            .decode(value)
            .map_err(|_| OperationAuditError::InvalidTarget)?;
        let target: OperationTarget =
            serde_json::from_slice(&bytes).map_err(|_| OperationAuditError::InvalidTarget)?;
        target.validate()?;
        Ok(target)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OperationAuditCursor {
    pub occurred_at: i64,
    pub id: OperationId,
}
impl OperationAuditCursor {
    pub fn encode(self) -> String {
        URL_SAFE_NO_PAD.encode(format!("1:{}:{}", self.occurred_at, self.id.get()))
    }
    pub fn decode(value: &str) -> Result<Self, OperationAuditRepositoryError> {
        if value.len() > 128 {
            return Err(OperationAuditError::InvalidState.into());
        }
        let bytes = URL_SAFE_NO_PAD
            .decode(value)
            .map_err(|_| OperationAuditError::InvalidState)?;
        let wire = std::str::from_utf8(&bytes).map_err(|_| OperationAuditError::InvalidState)?;
        let parts = wire.split(':').collect::<Vec<_>>();
        if parts.len() != 3 || parts[0] != "1" {
            return Err(OperationAuditError::InvalidState.into());
        }
        let occurred_at = parts[1]
            .parse::<i64>()
            .map_err(|_| OperationAuditError::InvalidState)?;
        let id = parts[2]
            .parse::<i64>()
            .map_err(|_| OperationAuditError::InvalidId)?;
        if occurred_at < 0 {
            return Err(OperationAuditError::InvalidState.into());
        }
        Ok(Self {
            occurred_at,
            id: OperationId::new(id)?,
        })
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct OperationAuditItem {
    pub id: OperationId,
    pub actor: OperationActor,
    pub kind: OperationKind,
    pub permission: UserOperation,
    pub boundary: OperationBoundary,
    pub target: OperationTarget,
    pub summary: OperationAuditSummaryView,
    pub occurred_at: i64,
    pub revision: Option<i64>,
    pub links: OperationLinks,
    pub schema_version: u32,
    pub denied: bool,
    pub stages: Vec<OperationStage>,
}
/// Keep the frozen stored summary unchanged while carrying exact picos over
/// the browser JSON boundary. Other closed summaries retain their wire shape.
#[derive(Clone, Debug)]
pub struct OperationAuditSummaryView(AuditSummary);
impl Serialize for OperationAuditSummaryView {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        if let AuditSummary::Wallet {
            operation_id,
            operation,
            requested_amount_picos,
            amount_picos,
            currency,
        } = &self.0
        {
            use serde::ser::SerializeStruct;
            let mut fields = serializer.serialize_struct("Wallet", 6)?;
            fields.serialize_field("kind", "WALLET")?;
            fields.serialize_field("operation_id", operation_id)?;
            fields.serialize_field("operation", operation)?;
            fields.serialize_field(
                "requested_amount_picos",
                &requested_amount_picos.to_string(),
            )?;
            fields.serialize_field("amount_picos", &amount_picos.to_string())?;
            fields.serialize_field("currency", currency)?;
            fields.end()
        } else if let AuditSummary::Fx {
            base_currency,
            quote_currency,
            rate_numerator,
            rate_denominator,
            automatic_enabled,
        } = &self.0
        {
            use serde::ser::SerializeStruct;
            let mut fields = serializer.serialize_struct("Fx", 6)?;
            fields.serialize_field("kind", "FX")?;
            fields.serialize_field("base_currency", base_currency)?;
            fields.serialize_field("quote_currency", quote_currency)?;
            fields.serialize_field("rate_numerator", &rate_numerator.map(|v| v.to_string()))?;
            fields.serialize_field("rate_denominator", &rate_denominator.map(|v| v.to_string()))?;
            fields.serialize_field("automatic_enabled", automatic_enabled)?;
            fields.end()
        } else {
            self.0.serialize(serializer)
        }
    }
}
#[derive(Debug, Serialize)]
pub struct OperationAuditPage {
    pub items: Vec<OperationAuditItem>,
    pub total: i64,
    pub next_cursor: Option<String>,
}
#[derive(Debug, Serialize)]
pub struct OperationAuditDetail {
    pub record: OperationAuditItem,
    pub children_count: i64,
}
#[derive(Debug, Serialize)]
pub struct OperationAuditActorOption {
    pub user_id: i64,
    pub username: String,
}
#[derive(Debug, Serialize)]
pub struct OperationAuditTargetOption {
    pub value: String,
    pub target: OperationTarget,
}
#[derive(Debug, Serialize)]
pub struct OperationAuditOptions {
    pub actors: Vec<OperationAuditActorOption>,
    pub actors_truncated: bool,
    pub targets: Vec<OperationAuditTargetOption>,
    pub targets_truncated: bool,
    pub kinds: Vec<OperationKind>,
    pub phases: Vec<OperationPhase>,
    pub results: Vec<OperationResult>,
}

#[derive(QueryableByName)]
struct JoinedRow {
    #[diesel(sql_type=BigInt)]
    id: i64,
    #[diesel(sql_type=BigInt)]
    occurred_at: i64,
    #[diesel(sql_type=Text)]
    root_payload: String,
    #[diesel(sql_type=Text)]
    stage_payload: String,
    #[diesel(sql_type=Nullable<BigInt>)]
    visible_parent: Option<i64>,
}
#[derive(QueryableByName)]
struct ActorRow {
    #[diesel(sql_type=BigInt)]
    user_id: i64,
    #[diesel(sql_type=Text)]
    username: String,
}
fn sql_scope(
    scope: &OperationReadScope,
    alias: &str,
) -> Result<String, OperationAuditRepositoryError> {
    let kinds = scope.permitted_kinds().collect::<Vec<_>>();
    let labels = |values: Vec<OperationKind>| -> Result<String, OperationAuditRepositoryError> {
        Ok(values
            .iter()
            .map(|v| label(v).map(|v| format!("'{v}'")))
            .collect::<Result<Vec<_>, _>>()?
            .join(","))
    };
    if scope.reader().role().is_admin() {
        return Ok(format!("{alias}.operation_kind IN ({})", labels(kinds)?));
    }
    let shared = labels(kinds.iter().copied().filter(|v| !v.is_self()).collect())?;
    let personal = labels(kinds.iter().copied().filter(|v| v.is_self()).collect())?;
    Ok(format!(
        "({alias}.operation_kind IN ({shared}) OR ({alias}.actor_user_id={} AND {alias}.operation_kind IN ({personal})))",
        scope.reader().user_id()
    ))
}

struct ReadQuery {
    cte: String,
    parent_scope: String,
    from_ms: Option<i64>,
    to_ms: Option<i64>,
    actor: Option<i64>,
    kind: Option<String>,
    target_kind: Option<String>,
    target: Option<String>,
    phase: Option<String>,
    result: Option<String>,
    parent: Option<i64>,
    request: Option<String>,
}
impl ReadQuery {
    fn new(
        scope: &OperationReadScope,
        f: OperationAuditFilters,
        backend: crate::runtime::DatabaseBackendKind,
    ) -> Result<Self, OperationAuditRepositoryError> {
        f.validate()?;
        let authorized = sql_scope(scope, "a")?;
        let parent_scope = sql_scope(scope, "parent")?;
        let target_match = match f.target.as_ref() {
            Some(OperationTarget::UserWallet { user_id, id: None })
            | Some(OperationTarget::UserPlan { user_id, id: None }) => {
                let kind = label(&f.target.as_ref().unwrap().kind())?;
                let owner = match backend {
                    crate::runtime::DatabaseBackendKind::Sqlite => {
                        "json_extract(a.target_key,'$.user_id')"
                    }
                    crate::runtime::DatabaseBackendKind::Postgres => {
                        "CAST(a.target_key::jsonb->>'user_id' AS BIGINT)"
                    }
                };
                format!("(a.target_kind='{kind}' AND {owner}={user_id})")
            }
            _ => "(p.target_key IS NULL OR a.target_key=p.target_key)".to_owned(),
        };
        // Fixed parameter appearance/bind order is shared by SQLite and PG.
        let cte = format!(
            "WITH parameters AS (SELECT CAST($1 AS BIGINT) AS from_ms,CAST($2 AS BIGINT) AS to_ms,CAST($3 AS BIGINT) AS actor,CAST($4 AS TEXT) AS kind,CAST($5 AS TEXT) AS target_kind,CAST($6 AS TEXT) AS target_key,CAST($7 AS TEXT) AS phase,CAST($8 AS TEXT) AS result,CAST($9 AS BIGINT) AS parent_id,CAST($10 AS TEXT) AS request_id),filtered AS (SELECT a.*,s.phase AS latest_phase,s.result AS latest_result FROM operation_audit a JOIN operation_audit_stage s ON s.operation_id=a.id AND s.sequence=(SELECT MAX(last.sequence) FROM operation_audit_stage last WHERE last.operation_id=a.id) CROSS JOIN parameters p WHERE {authorized} AND (p.from_ms IS NULL OR a.occurred_at>=p.from_ms) AND (p.to_ms IS NULL OR a.occurred_at<p.to_ms) AND (p.actor IS NULL OR a.actor_user_id=p.actor) AND (p.kind IS NULL OR a.operation_kind=p.kind) AND (p.target_kind IS NULL OR a.target_kind=p.target_kind) AND {target_match} AND (p.phase IS NULL OR s.phase=p.phase) AND (p.result IS NULL OR s.result=p.result) AND (p.parent_id IS NULL OR (a.parent_operation_id=p.parent_id AND EXISTS (SELECT 1 FROM operation_audit parent WHERE parent.id=p.parent_id AND {parent_scope}))) AND (p.request_id IS NULL OR a.request_id=p.request_id OR EXISTS (SELECT 1 FROM operation_audit_stage linked WHERE linked.operation_id=a.id AND linked.request_id=p.request_id)))"
        );
        Ok(Self {
            cte,
            parent_scope,
            from_ms: f.from_ms,
            to_ms: f.to_ms,
            actor: f.actor_user_id,
            kind: f.kind.map(|v| label(&v)).transpose()?,
            target_kind: f.target_kind.map(|v| label(&v)).transpose()?,
            target: f.target.as_ref().map(json).transpose()?,
            phase: f.phase.map(|v| label(&v)).transpose()?,
            result: f.result.map(|v| label(&v)).transpose()?,
            parent: f.parent_operation_id.map(OperationId::get),
            request: f.request_id.map(|v| v.as_str().to_owned()),
        })
    }
    fn rows(&self, page: &str) -> String {
        format!(
            "{}, page AS ({page}) SELECT a.id,a.occurred_at,a.root_payload,s.stage_payload,CASE WHEN EXISTS (SELECT 1 FROM operation_audit parent WHERE parent.id=a.parent_operation_id AND {}) THEN a.parent_operation_id ELSE NULL END AS visible_parent FROM page a JOIN operation_audit_stage s ON s.operation_id=a.id ORDER BY a.occurred_at DESC,a.id DESC,s.sequence",
            self.cte, self.parent_scope
        )
    }
}
macro_rules! query {
    ($sql:expr,$f:ident) => {
        diesel::sql_query($sql)
            .bind::<Nullable<BigInt>, _>($f.from_ms)
            .bind::<Nullable<BigInt>, _>($f.to_ms)
            .bind::<Nullable<BigInt>, _>($f.actor)
            .bind::<Nullable<Text>, _>($f.kind.as_deref())
            .bind::<Nullable<Text>, _>($f.target_kind.as_deref())
            .bind::<Nullable<Text>, _>($f.target.as_deref())
            .bind::<Nullable<Text>, _>($f.phase.as_deref())
            .bind::<Nullable<Text>, _>($f.result.as_deref())
            .bind::<Nullable<BigInt>, _>($f.parent)
            .bind::<Nullable<Text>, _>($f.request.as_deref())
    };
}
fn items(
    rows: Vec<JoinedRow>,
    scope: &OperationReadScope,
) -> Result<Vec<OperationAuditItem>, OperationAuditRepositoryError> {
    let mut result = Vec::new();
    let mut remaining = rows.into_iter().peekable();
    while let Some(first) = remaining.next() {
        let id = first.id;
        let root = decode_root(&first.root_payload)
            .map_err(|_| OperationAuditRepositoryError::InvalidStoredEvidence)?;
        if root.id().get() != id
            || root.occurred_at() != first.occurred_at
            || !scope.allows(root.kind(), root.actor().user_id())
        {
            return Err(OperationAuditRepositoryError::InvalidStoredEvidence);
        }
        let mut stages = vec![PayloadRow {
            payload: first.stage_payload,
        }];
        while remaining.peek().is_some_and(|r| r.id == id) {
            let row = remaining.next().unwrap();
            if row.root_payload != first.root_payload || row.visible_parent != first.visible_parent
            {
                return Err(OperationAuditRepositoryError::InvalidStoredEvidence);
            }
            stages.push(PayloadRow {
                payload: row.stage_payload,
            });
        }
        let stages = decode_stages(&root, stages)
            .map_err(|_| OperationAuditRepositoryError::InvalidStoredEvidence)?;
        if stages.is_empty() {
            return Err(OperationAuditRepositoryError::InvalidStoredEvidence);
        }
        result.push(OperationAuditItem {
            id: root.id(),
            actor: root.actor().clone(),
            kind: root.kind(),
            permission: root.kind().permission(),
            boundary: root.kind().boundary(),
            target: root.target().clone(),
            summary: OperationAuditSummaryView(root.summary().clone()),
            occurred_at: root.occurred_at(),
            revision: root.revision(),
            schema_version: OPERATION_AUDIT_SCHEMA_VERSION,
            denied: root.is_denied_attempt(),
            links: OperationLinks {
                parent_operation_id: first.visible_parent.map(OperationId::new).transpose()?,
                request_id: root.links().request_id.clone(),
            },
            stages,
        });
    }
    Ok(result)
}
impl OperationAuditRepository {
    pub async fn list(
        database: &DatabaseRuntime,
        scope: OperationReadScope,
        filters: OperationAuditFilters,
        cursor: Option<OperationAuditCursor>,
        limit: i64,
    ) -> Result<OperationAuditPage, OperationAuditRepositoryError> {
        if !(1..=100).contains(&limit) || cursor.is_some_and(|v| v.occurred_at < 0) {
            return Err(OperationAuditError::InvalidState.into());
        }
        let f = ReadQuery::new(&scope, filters, database.backend())?;
        database.run_domain_error(DatabaseWorkload::Foreground, move |connection|Box::pin(async move {
            let postgres=matches!(&*connection,crate::runtime::RuntimeConnection::Postgres(_));
            db_execute!(connection as conn,no_models,{
                conn.transaction::<_,OperationAuditRepositoryError,_>(async move |conn| {
                    if postgres {diesel_async::RunQueryDsl::execute(diesel::sql_query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY"),&mut *conn).await?;}
                    let total=diesel_async::RunQueryDsl::get_result::<NumberRow>(query!(format!("{} SELECT COUNT(*) AS value FROM filtered",f.cte),f),&mut *conn).await?.value;
                    let sql=f.rows("SELECT * FROM filtered WHERE ($11 IS NULL OR occurred_at<$11 OR (occurred_at=$11 AND id<$12)) ORDER BY occurred_at DESC,id DESC LIMIT $13");
                    let rows=diesel_async::RunQueryDsl::load::<JoinedRow>(query!(sql,f).bind::<Nullable<BigInt>,_>(cursor.map(|v|v.occurred_at)).bind::<Nullable<BigInt>,_>(cursor.map(|v|v.id.get())).bind::<BigInt,_>(limit+1),&mut *conn).await?;
                    let mut items=items(rows,&scope)?;
                    let has_more=items.len()>limit as usize; items.truncate(limit as usize);
                    let next_cursor=has_more.then(||items.last().map(|v|OperationAuditCursor{occurred_at:v.occurred_at,id:v.id}.encode())).flatten();
                    Ok(OperationAuditPage{items,total,next_cursor})
                }).await
            })
        })).await
    }
    pub async fn detail(
        database: &DatabaseRuntime,
        scope: OperationReadScope,
        id: OperationId,
    ) -> Result<Option<OperationAuditDetail>, OperationAuditRepositoryError> {
        let f = ReadQuery::new(&scope, OperationAuditFilters::default(), database.backend())?;
        database.run_domain_error(DatabaseWorkload::Foreground, move |connection|Box::pin(async move {
            let postgres=matches!(&*connection,crate::runtime::RuntimeConnection::Postgres(_));
            db_execute!(connection as conn,no_models,{
                conn.transaction::<_,OperationAuditRepositoryError,_>(async move |conn| {
                    if postgres {diesel_async::RunQueryDsl::execute(diesel::sql_query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY"),&mut *conn).await?;}
                    let sql=f.rows(&format!("SELECT * FROM filtered WHERE id={}",id.get()));
                    let rows=diesel_async::RunQueryDsl::load::<JoinedRow>(query!(sql,f),&mut *conn).await?;
                    let Some(record)=items(rows,&scope)?.pop() else {return Ok(None);};
                    let children_count=diesel_async::RunQueryDsl::get_result::<NumberRow>(query!(format!("{} SELECT COUNT(*) AS value FROM filtered WHERE parent_operation_id={}",f.cte,id.get()),f),&mut *conn).await?.value;
                    Ok(Some(OperationAuditDetail{record,children_count}))
                }).await
            })
        })).await
    }
    pub async fn options(
        database: &DatabaseRuntime,
        scope: OperationReadScope,
        filters: OperationAuditFilters,
    ) -> Result<OperationAuditOptions, OperationAuditRepositoryError> {
        let f = ReadQuery::new(&scope, filters, database.backend())?;
        database.run_domain_error(DatabaseWorkload::Foreground, move |connection|Box::pin(async move {
            let postgres=matches!(&*connection,crate::runtime::RuntimeConnection::Postgres(_));
            db_execute!(connection as conn,no_models,{
                conn.transaction::<_,OperationAuditRepositoryError,_>(async move |conn| {
                    if postgres {diesel_async::RunQueryDsl::execute(diesel::sql_query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY"),&mut *conn).await?;}
                    let actors=diesel_async::RunQueryDsl::load::<ActorRow>(query!(format!("{}, actor_rows AS (SELECT actor_user_id AS user_id,actor_username AS username,ROW_NUMBER() OVER(PARTITION BY actor_user_id ORDER BY occurred_at DESC,id DESC) AS ordinal FROM filtered) SELECT user_id,username FROM actor_rows WHERE ordinal=1 ORDER BY user_id LIMIT 101",f.cte),f),&mut *conn).await?;
                    let actors_truncated=actors.len()>100;
                    let actors=actors.into_iter().take(100).map(|v| {
                        UserIdentity::try_new(v.user_id,&v.username).map_err(|_|OperationAuditRepositoryError::InvalidStoredEvidence)?;
                        Ok(OperationAuditActorOption{user_id:v.user_id,username:v.username})
                    }).collect::<Result<Vec<_>,OperationAuditRepositoryError>>()?;
                    let targets=diesel_async::RunQueryDsl::load::<PayloadRow>(query!(format!("{} SELECT DISTINCT target_key AS payload FROM filtered ORDER BY target_key LIMIT 101",f.cte),f),&mut *conn).await?;
                    let targets_truncated=targets.len()>100;
                    let targets=targets.into_iter().take(100).map(|v| {
                        let target:OperationTarget=serde_json::from_str(&v.payload).map_err(|_|OperationAuditRepositoryError::InvalidStoredEvidence)?;
                        target.validate().map_err(|_|OperationAuditRepositoryError::InvalidStoredEvidence)?;
                        Ok(OperationAuditTargetOption{value:URL_SAFE_NO_PAD.encode(json(&target)?),target})
                    }).collect::<Result<Vec<_>,OperationAuditRepositoryError>>()?;
                    let rows=diesel_async::RunQueryDsl::load::<PayloadRow>(query!(format!("{} SELECT DISTINCT operation_kind AS payload FROM filtered ORDER BY operation_kind",f.cte),f),&mut *conn).await?;
                    let kinds=rows.into_iter().map(|v|decode_label(&v.payload)).collect::<Result<Vec<_>,_>>()?;
                    let rows=diesel_async::RunQueryDsl::load::<PayloadRow>(query!(format!("{} SELECT DISTINCT latest_phase AS payload FROM filtered ORDER BY latest_phase",f.cte),f),&mut *conn).await?;
                    let phases=rows.into_iter().map(|v|decode_label(&v.payload)).collect::<Result<Vec<_>,_>>()?;
                    let rows=diesel_async::RunQueryDsl::load::<PayloadRow>(query!(format!("{} SELECT DISTINCT latest_result AS payload FROM filtered ORDER BY latest_result",f.cte),f),&mut *conn).await?;
                    let results=rows.into_iter().map(|v|decode_label(&v.payload)).collect::<Result<Vec<_>,_>>()?;
                    Ok(OperationAuditOptions{actors,actors_truncated,targets,targets_truncated,kinds,phases,results})
                }).await
            })
        })).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn wallet_and_fx_read_summaries_keep_exact_integers_without_rewriting_source() {
        let original = AuditSummary::Wallet {
            operation_id: uuid::Uuid::nil(),
            operation: cyder_domain::credit::CreditAdjustmentOperation::SetTo,
            requested_amount_picos: i64::MAX,
            amount_picos: -9_007_199_254_740_993,
            currency: cyder_domain::credit::AccountCurrency::Usd,
        };
        let stored = serde_json::to_vec(&original).unwrap();
        let view = serde_json::to_value(OperationAuditSummaryView(original.clone())).unwrap();
        assert_eq!(view["requested_amount_picos"], "9223372036854775807");
        assert_eq!(view["amount_picos"], "-9007199254740993");
        assert_eq!(serde_json::to_vec(&original).unwrap(), stored);
        let fx = serde_json::to_value(OperationAuditSummaryView(AuditSummary::Fx {
            base_currency: None,
            quote_currency: None,
            rate_numerator: Some(9_007_199_254_740_993),
            rate_denominator: Some(i64::MAX),
            automatic_enabled: None,
        }))
        .unwrap();
        assert_eq!(fx["rate_numerator"], "9007199254740993");
        assert_eq!(fx["rate_denominator"], "9223372036854775807");
    }
}
