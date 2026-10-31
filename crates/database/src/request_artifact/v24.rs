//! Current fourteen-column Artifact facts and independently mutable lifecycle.
//! Initial metadata is inserted only by the native terminal transaction.
use super::ArtifactLifecycleCursor;
use crate::{
    error::PersistenceError,
    runtime::{
        DatabaseRuntime, DatabaseWorkload, RuntimeConnection, db_execute as async_db_execute,
    },
};
use cyder_domain::{
    enums::{ActualResponseMode, RequestOperation},
    request_evidence::v22::MAX_SAFE_INTEGER_V22,
    request_evidence::{v24::*, *},
};
use diesel::{
    OptionalExtension, QueryableByName,
    sql_types::{BigInt, Nullable, Text},
};

#[derive(Clone, PartialEq, Eq)]
pub struct PersistedRequestArtifactV24 {
    pub request_id: RequestRecordId,
    pub metadata: RequestArtifactV24,
}
impl std::fmt::Debug for PersistedRequestArtifactV24 {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PersistedRequestArtifactV24")
            .field("artifact_kind", &self.metadata.artifact_kind)
            .field("object_state", &self.metadata.object_state)
            .finish_non_exhaustive()
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RequestArtifactRecordContextV24 {
    pub record_format_version: u32,
    pub operation: RequestOperation,
    pub actual_response_mode: ActualResponseMode,
    pub downstream_http_status: Option<i32>,
    pub artifacts: Vec<PersistedRequestArtifactV24>,
}
#[derive(QueryableByName)]
struct OwnerRow {
    #[diesel(sql_type=BigInt)]
    request_record_id: i64,
    #[diesel(sql_type=Text)]
    request_id: String,
    #[diesel(sql_type=Text)]
    operation: String,
    #[diesel(sql_type=Text)]
    actual_response_mode: String,
    #[diesel(sql_type=Nullable<BigInt>)]
    downstream_http_status: Option<i64>,
    #[diesel(sql_type=BigInt)]
    record_format_version: i64,
}
#[derive(QueryableByName)]
struct ArtifactRow {
    #[diesel(sql_type=BigInt)]
    request_record_id: i64,
    #[diesel(sql_type=Text)]
    artifact_kind: String,
    #[diesel(sql_type=Nullable<Text>)]
    storage_backend: Option<String>,
    #[diesel(sql_type=Text)]
    object_state: String,
    #[diesel(sql_type=BigInt)]
    object_state_updated_at: i64,
    #[diesel(sql_type=BigInt)]
    captured_at: i64,
    #[diesel(sql_type=Nullable<Text>)]
    partial_reason: Option<String>,
    #[diesel(sql_type=Nullable<Text>)]
    failure_code: Option<String>,
    #[diesel(sql_type=Text)]
    content_type: String,
    #[diesel(sql_type=Text)]
    content_encoding: String,
    #[diesel(sql_type=Nullable<BigInt>)]
    original_size_bytes: Option<i64>,
    #[diesel(sql_type=Nullable<BigInt>)]
    stored_size_bytes: Option<i64>,
    #[diesel(sql_type=Nullable<Text>)]
    content_sha256: Option<String>,
    #[diesel(sql_type=Nullable<Text>)]
    object_sha256: Option<String>,
}
#[derive(QueryableByName)]
struct LifecycleRow {
    #[diesel(sql_type=Text)]
    request_id: String,
    #[diesel(embed)]
    artifact: ArtifactRow,
}
#[derive(QueryableByName)]
struct CountRow {
    #[diesel(sql_type=BigInt)]
    count: i64,
}
fn invalid() -> PersistenceError {
    PersistenceError::DatabaseFatal(Some("invalid native Artifact facts".into()))
}
impl ArtifactRow {
    fn decode(
        self,
        request_id: RequestRecordId,
    ) -> Result<PersistedRequestArtifactV24, PersistenceError> {
        let metadata = RequestArtifactV24 {
            request_record_id: FactIdV22::try_new(self.request_record_id).map_err(|_| invalid())?,
            artifact_kind: ArtifactKindV4::parse(&self.artifact_kind).ok_or_else(invalid)?,
            storage_backend: self
                .storage_backend
                .as_deref()
                .map(|v| ArtifactStorageBackendV4::parse(v).ok_or_else(invalid))
                .transpose()?,
            object_state: ArtifactObjectStateV4::parse(&self.object_state).ok_or_else(invalid)?,
            object_state_updated_at: self.object_state_updated_at,
            captured_at: self.captured_at,
            partial_reason: self
                .partial_reason
                .as_deref()
                .map(|v| ArtifactPartialReasonV4::parse(v).ok_or_else(invalid))
                .transpose()?,
            failure_code: self
                .failure_code
                .as_deref()
                .map(|v| ArtifactFailureCodeV4::parse(v).ok_or_else(invalid))
                .transpose()?,
            content_type: ArtifactContentTypeV4::parse(&self.content_type).ok_or_else(invalid)?,
            content_encoding: ArtifactContentEncodingV4::parse(&self.content_encoding)
                .ok_or_else(invalid)?,
            original_size_bytes: self
                .original_size_bytes
                .map(NonnegativeV22::try_new)
                .transpose()
                .map_err(|_| invalid())?,
            stored_size_bytes: self
                .stored_size_bytes
                .map(NonnegativeV22::try_new)
                .transpose()
                .map_err(|_| invalid())?,
            content_sha256: self.content_sha256,
            object_sha256: self.object_sha256,
        };
        metadata
            .validate_for_request(&request_id)
            .map_err(|_| invalid())?;
        Ok(PersistedRequestArtifactV24 {
            request_id,
            metadata,
        })
    }
}
const COLUMNS: &str = "a.request_record_id,a.artifact_kind,a.storage_backend,a.object_state,a.object_state_updated_at,a.captured_at,a.partial_reason,a.failure_code,a.content_type,a.content_encoding,a.original_size_bytes,a.stored_size_bytes,a.content_sha256,a.object_sha256";

pub struct RequestArtifactRepositoryV24;
impl RequestArtifactRepositoryV24 {
    pub async fn get_record_context(
        database: &DatabaseRuntime,
        request_id: &str,
    ) -> Result<RequestArtifactRecordContextV24, PersistenceError> {
        let request_id = request_id.to_owned();
        database.run_db(DatabaseWorkload::Foreground,move |connection|Box::pin(async move {
            let status=if matches!(&*connection,RuntimeConnection::Postgres(_)) {"CAST(d.detail_json::jsonb->>'downstream_http_status' AS BIGINT)"}else{"json_extract(d.detail_json,'$.downstream_http_status')"};
            let owner_sql=format!("SELECT r.record_id AS request_record_id,r.request_id,r.operation,r.actual_response_mode,{status} AS downstream_http_status,d.record_format_version FROM request_record r JOIN request_record_data d ON d.request_record_id=r.record_id WHERE r.request_id=$1");
            async_db_execute!(connection as conn,no_models,{
                let owner=diesel_async::RunQueryDsl::get_result::<OwnerRow>(diesel::sql_query(owner_sql).bind::<Text,_>(&request_id), &mut **conn).await.optional()?.ok_or(PersistenceError::NotFound(None))?;
                if owner.record_format_version!=24 {return Err(invalid());}
                let request_id=RequestRecordId::parse(owner.request_id).map_err(|_|invalid())?;
                let rows=diesel_async::RunQueryDsl::load::<ArtifactRow>(diesel::sql_query(format!("SELECT {COLUMNS} FROM request_artifact a WHERE a.request_record_id=$1 ORDER BY a.artifact_kind")).bind::<BigInt,_>(owner.request_record_id), &mut **conn).await?;
                let mut artifacts=rows.into_iter().map(|r|r.decode(request_id.clone())).collect::<Result<Vec<_>,_>>()?;
                artifacts.sort_by_key(|a|a.metadata.artifact_kind.canonical_order());
                let status=owner.downstream_http_status.map(|v| if (100..=599).contains(&v){Ok(v as i32)}else{Err(invalid())}).transpose()?;
                Ok(RequestArtifactRecordContextV24{record_format_version:owner.record_format_version as u32,operation:parse_operation(&owner.operation)?,actual_response_mode:parse_response_mode(&owner.actual_response_mode)?,downstream_http_status:status,artifacts})
            })
        })).await
    }
    pub async fn final_reference_exists(
        database: &DatabaseRuntime,
        request_id: &RequestRecordId,
        kind: ArtifactKindV4,
    ) -> Result<bool, PersistenceError> {
        let request = request_id.as_str().to_owned();
        database.run_db(DatabaseWorkload::Background,move|connection|Box::pin(async move{
            async_db_execute!(connection as conn,no_models,{
                let row=diesel_async::RunQueryDsl::get_result::<CountRow>(diesel::sql_query("SELECT COUNT(*) AS count FROM request_artifact a JOIN request_record r ON r.record_id=a.request_record_id WHERE r.request_id=$1 AND a.artifact_kind=$2 AND a.failure_code IS NULL").bind::<Text,_>(&request).bind::<Text,_>(kind.as_str()), &mut **conn).await?;
                Ok(row.count>0)
            })
        })).await
    }
    pub async fn transition_state(
        database: &DatabaseRuntime,
        request_id: &RequestRecordId,
        kind: ArtifactKindV4,
        expected: ArtifactObjectStateV4,
        next: ArtifactObjectStateV4,
        at: i64,
    ) -> Result<bool, PersistenceError> {
        if expected == next
            || !expected.can_transition_to(next)
            || !(0..=MAX_SAFE_INTEGER_V22).contains(&at)
        {
            return Err(PersistenceError::ParamInvalid(Some(
                "invalid Artifact lifecycle transition".into(),
            )));
        }
        let request = request_id.as_str().to_owned();
        database.run_db(DatabaseWorkload::Background,move|connection|Box::pin(async move{
            async_db_execute!(connection as conn,no_models,{
                Ok(diesel_async::RunQueryDsl::execute(diesel::sql_query("UPDATE request_artifact SET object_state=$1,object_state_updated_at=$2 WHERE request_record_id=(SELECT record_id FROM request_record WHERE request_id=$3) AND artifact_kind=$4 AND object_state=$5 AND object_state_updated_at<=$2 AND failure_code IS NULL")
                .bind::<Text,_>(next.as_str()).bind::<BigInt,_>(at).bind::<Text,_>(&request).bind::<Text,_>(kind.as_str()).bind::<Text,_>(expected.as_str()), &mut **conn).await?==1)
            })
        })).await
    }
    /// Success in an already-PRESENT row is a read proof, with no same-value
    /// UPDATE and no last_verified_at projection. Recovery changes actual state.
    pub async fn verify_state(
        database: &DatabaseRuntime,
        request_id: &RequestRecordId,
        kind: ArtifactKindV4,
        expected: ArtifactObjectStateV4,
        at: i64,
    ) -> Result<bool, PersistenceError> {
        if !matches!(
            expected,
            ArtifactObjectStateV4::Present | ArtifactObjectStateV4::Missing
        ) || !(0..=MAX_SAFE_INTEGER_V22).contains(&at)
        {
            return Err(PersistenceError::ParamInvalid(Some(
                "invalid Artifact verification".into(),
            )));
        }
        if expected == ArtifactObjectStateV4::Missing {
            return Self::transition_state(
                database,
                request_id,
                kind,
                expected,
                ArtifactObjectStateV4::Present,
                at,
            )
            .await;
        }
        let request = request_id.as_str().to_owned();
        database.run_db(DatabaseWorkload::Background,move|connection|Box::pin(async move{
            async_db_execute!(connection as conn,no_models,{
                Ok(diesel_async::RunQueryDsl::get_result::<CountRow>(diesel::sql_query("SELECT COUNT(*) AS count FROM request_artifact a JOIN request_record r ON r.record_id=a.request_record_id WHERE r.request_id=$1 AND a.artifact_kind=$2 AND a.object_state='PRESENT' AND a.object_state_updated_at<=$3 AND a.failure_code IS NULL").bind::<Text,_>(&request).bind::<Text,_>(kind.as_str()).bind::<BigInt,_>(at), &mut **conn).await?.count==1)
            })
        })).await
    }
    pub async fn list_present(
        database: &DatabaseRuntime,
        cursor: Option<ArtifactLifecycleCursor>,
        limit: usize,
    ) -> Result<Vec<PersistedRequestArtifactV24>, PersistenceError> {
        if limit == 0 {
            return Ok(vec![]);
        }
        let limit = i64::try_from(limit).map_err(|_| {
            PersistenceError::ParamInvalid(Some("Artifact lifecycle limit is too large".into()))
        })?;
        let after = cursor.as_ref().map(|c| c.request_record_id);
        let kind = cursor.map(|c| c.artifact_kind.as_str().to_owned());
        database.run_db(DatabaseWorkload::Background,move|connection|Box::pin(async move{
            async_db_execute!(connection as conn,no_models,{
                let rows=diesel_async::RunQueryDsl::load::<LifecycleRow>(diesel::sql_query(format!("SELECT r.request_id,{COLUMNS} FROM request_artifact a JOIN request_record r ON r.record_id=a.request_record_id WHERE a.object_state='PRESENT' AND ($1 IS NULL OR a.request_record_id>$1 OR (a.request_record_id=$1 AND a.artifact_kind>$2)) ORDER BY a.request_record_id,a.artifact_kind LIMIT $3")).bind::<Nullable<BigInt>,_>(after).bind::<Nullable<Text>,_>(kind).bind::<BigInt,_>(limit), &mut **conn).await?;
                rows.into_iter().map(|r| r.artifact.decode(RequestRecordId::parse(r.request_id).map_err(|_|invalid())?)).collect()
            })
        })).await
    }
    pub async fn backend_mismatch_exists(
        database: &DatabaseRuntime,
        selected: ArtifactStorageBackendV4,
    ) -> Result<bool, PersistenceError> {
        database.run_db(DatabaseWorkload::Foreground,move|connection|Box::pin(async move{
            async_db_execute!(connection as conn,no_models,{
                Ok(diesel_async::RunQueryDsl::get_result::<CountRow>(diesel::sql_query("SELECT COUNT(*) AS count FROM request_artifact WHERE storage_backend IS NOT NULL AND storage_backend<>$1").bind::<Text,_>(selected.as_str()), &mut **conn).await?.count>0)
            })
        })).await
    }
}

fn parse_operation(value: &str) -> Result<RequestOperation, PersistenceError> {
    RequestOperation::ALL
        .into_iter()
        .find(|item| item.as_str() == value)
        .ok_or_else(|| {
            PersistenceError::DatabaseFatal(Some("invalid persisted request operation".into()))
        })
}

fn parse_response_mode(value: &str) -> Result<ActualResponseMode, PersistenceError> {
    ActualResponseMode::ALL
        .into_iter()
        .find(|item| item.as_str() == value)
        .ok_or_else(|| {
            PersistenceError::DatabaseFatal(Some("invalid persisted response mode".into()))
        })
}
