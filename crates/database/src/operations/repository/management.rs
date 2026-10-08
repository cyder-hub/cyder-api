//! Bounded management snapshots and durable, deduplicated test admission.
use super::*;
use cyder_domain::operation_audit::{
    AuditedOperation, OperationPhase, OperationResult, OperationStage,
};

#[derive(Clone, Debug)]
pub struct OperationsEventQuery {
    pub before: Option<(i64, i64)>,
    pub lifecycle: Option<EventLifecycle>,
    pub rule: Option<RuleKind>,
    pub limit: usize,
}
#[derive(Clone, Debug)]
pub struct OperationsDeliveryQuery {
    pub before: Option<(i64, i64)>,
    pub event_id: Option<EventId>,
    pub limit: usize,
}
#[derive(Clone, Debug)]
pub struct OperationsDeliveryRecord {
    pub id: NotificationId,
    pub event_id: Option<EventId>,
    pub phase: NotificationPhase,
    pub sequence: NotificationSequence,
    pub settings_revision: SettingsRevision,
    pub destination: NotificationDestination,
    pub admission: AdmissionDecision,
    pub occurred_at_ms: i64,
    pub job: Option<DeliveryJob>,
    pub attempts: Vec<StoredNotificationAttempt>,
}
#[derive(Clone, Debug)]
pub struct NotificationTestReceipt {
    pub admissions: Vec<(NotificationId, AdmissionDecision)>,
    pub replayed: bool,
}

impl<C> Store<'_, C>
where
    C: AsyncConnection + Send,
    for<'a> &'a mut C: RunQueryDsl<C>,
    C::Backend: 'static
        + DieselReserveSpecialization
        + HasSqlType<BigInt>
        + HasSqlType<Text>
        + HasSqlType<Bool>,
    i64: ToSql<BigInt, C::Backend> + FromSql<BigInt, C::Backend>,
    String: ToSql<Text, C::Backend> + FromSql<Text, C::Backend>,
    str: ToSql<Text, C::Backend>,
    bool: ToSql<Bool, C::Backend>,
{
    async fn delivery_rows(
        &mut self,
        sql: &str,
        values: Vec<Bind>,
        details: bool,
    ) -> Result<Vec<OperationsDeliveryRecord>> {
        self.check_budget().await?;
        let rows = bind::<C::Backend>(sql, values)
            .load::<DeliveryRow>(&mut *self.conn)
            .await?;
        let mut output = Vec::with_capacity(rows.len());
        for row in rows {
            let parts: Vec<_> = row.metadata.split(':').collect();
            if parts.len() != 8 {
                return Err(OperationsRepositoryError::InvalidStored);
            }
            let number = |i: usize| {
                parts[i]
                    .parse::<i64>()
                    .map_err(|_| OperationsRepositoryError::InvalidStored)
            };
            let id = NotificationId::new(number(0)?)?;
            let destination: NotificationDestination = decode(&row.destination)?;
            let admission = if parts[6] == "QUEUED" {
                AdmissionDecision::Queued
            } else {
                AdmissionDecision::Suppressed(decode(&json(&parts[6])?)?)
            };
            let job: Option<DeliveryJob> = if admission == AdmissionDecision::Queued {
                Some(decode(
                    row.job_payload
                        .as_deref()
                        .ok_or(OperationsRepositoryError::InvalidStored)?,
                )?)
            } else {
                None
            };
            if let Some(job) = &job {
                let expected_subject = if parts[1].is_empty() {
                    NotificationSubject::Test {}
                } else {
                    NotificationSubject::Event {
                        id: EventId::new(number(1)?)?,
                        version: match job.key().subject {
                            NotificationSubject::Event { version, .. } => version,
                            _ => return Err(OperationsRepositoryError::InvalidStored),
                        },
                    }
                };
                if job.id() != id
                    || job.key().destination != destination
                    || job.key().settings_revision.get() != number(4)?
                    || job.key().sequence.get() != number(3)?
                    || job.key().phase != decode(&json(&parts[2])?)?
                    || job.key().subject != expected_subject
                {
                    return Err(OperationsRepositoryError::InvalidStored);
                }
            }
            let mut attempts = Vec::new();
            if details && job.is_some() {
                for attempt in self.rows("SELECT CAST(id AS TEXT)||':'||CAST(attempt_number AS TEXT)||':'||CAST(started_at AS TEXT)||':'||COALESCE(CAST(finished_at AS TEXT),'') AS auxiliary,COALESCE(result_payload,'') AS payload FROM operations_notification_attempt WHERE notification_id=$1 ORDER BY attempt_number LIMIT 5", vec![id.get().into()]).await? {
                    let fields: Vec<_> = attempt.auxiliary.split(':').collect();
                    if fields.len() != 4 { return Err(OperationsRepositoryError::InvalidStored); }
                    let n = |i:usize| fields[i].parse::<i64>().map_err(|_| OperationsRepositoryError::InvalidStored);
                    let result: Option<DeliveryResult> = if attempt.payload.is_empty() { None } else { Some(decode(&attempt.payload)?) };
                    if let Some(result) = result { result.validate(&destination)?; }
                    attempts.push(StoredNotificationAttempt { id: AttemptId::new(n(0)?)?, notification_id:id, attempt_number:u8::try_from(n(1)?).map_err(|_|OperationsRepositoryError::InvalidStored)?, started_at_ms:n(2)?, finished_at_ms:if fields[3].is_empty(){None}else{Some(n(3)?)}, result });
                }
            }
            output.push(OperationsDeliveryRecord {
                id,
                event_id: if parts[1].is_empty() {
                    None
                } else {
                    Some(EventId::new(number(1)?)?)
                },
                phase: decode(&json(&parts[2])?)?,
                sequence: NotificationSequence::new(number(3)?)?,
                settings_revision: SettingsRevision::new(number(4)?)?,
                destination,
                admission,
                occurred_at_ms: number(7)?,
                job,
                attempts,
            });
        }
        Ok(output)
    }
    pub(super) async fn admit_test(
        &mut self,
        revision: SettingsRevision,
        sequence: NotificationSequence,
        ids: Vec<NotificationId>,
        audit: AuditedOperation,
        now: i64,
    ) -> Result<NotificationTestReceipt> {
        let current = self.settings().await?;
        if current.settings.revision != revision {
            return Err(OperationsRepositoryError::Conflict);
        }
        if ids.len() != 21
            || ids.iter().collect::<std::collections::HashSet<_>>().len() != 21
            || audit.kind() != OperationKind::NotificationTest
            || audit.target() != &(OperationTarget::NotificationSettings {})
            || audit.revision() != Some(revision.get())
            || audit.summary() != &(AuditSummary::Execution {})
        {
            return Err(OperationsRepositoryError::InvalidStored);
        }
        let previous = self.delivery_rows(&format!("{DELIVERY_SELECT} WHERE a.event_id IS NULL AND a.phase='TEST' AND a.notice_sequence=$1 AND a.settings_revision=$2 ORDER BY a.id LIMIT 21"), vec![sequence.get().into(),revision.get().into()],false).await?;
        if !previous.is_empty() {
            return Ok(NotificationTestReceipt {
                admissions: previous.into_iter().map(|r| (r.id, r.admission)).collect(),
                replayed: true,
            });
        }
        let mut destinations = vec![NotificationDestination::Webhook {}];
        if let Some(smtp) = current.settings.smtp {
            destinations.extend(
                smtp.recipients
                    .into_iter()
                    .map(|recipient| NotificationDestination::Smtp { recipient }),
            );
        }
        let mut admissions = Vec::with_capacity(destinations.len());
        for (destination, id) in destinations.into_iter().zip(ids) {
            let decision = self
                .admit(
                    NotificationRequest {
                        id,
                        key: NotificationDedupKey {
                            subject: NotificationSubject::Test {},
                            phase: NotificationPhase::Test,
                            destination,
                            settings_revision: revision,
                            sequence,
                        },
                    },
                    now,
                )
                .await?;
            admissions.push((id, decision));
        }
        // This command completes durable admission, never claims receiver delivery.
        let first = OperationStage::first(
            &audit,
            OperationPhase::Started,
            OperationResult::Accepted,
            audit.occurred_at(),
            None,
        )
        .map_err(|_| OperationsRepositoryError::InvalidStored)?;
        append_in_transaction(&mut *self.conn, &audit, &first).await?;
        let admitted = admissions
            .iter()
            .any(|(_, d)| *d == AdmissionDecision::Queued);
        let final_stage = first
            .follow(
                if admitted {
                    OperationPhase::Succeeded
                } else {
                    OperationPhase::Failed
                },
                if admitted {
                    OperationResult::Completed
                } else {
                    OperationResult::InvalidInput
                },
                now.max(audit.occurred_at()),
                None,
            )
            .map_err(|_| OperationsRepositoryError::InvalidStored)?;
        append_in_transaction(&mut *self.conn, &audit, &final_stage).await?;
        Ok(NotificationTestReceipt {
            admissions,
            replayed: false,
        })
    }
}

const DELIVERY_SELECT: &str = "SELECT a.destination_key AS destination,n.job_payload AS job_payload,CAST(a.id AS TEXT)||':'||COALESCE(CAST(a.event_id AS TEXT),'')||':'||a.phase||':'||CAST(a.notice_sequence AS TEXT)||':'||CAST(a.settings_revision AS TEXT)||'::'||a.decision||':'||CAST(a.occurred_at AS TEXT) AS metadata FROM operations_notification_admission a LEFT JOIN operations_notification_outbox n ON n.id=a.id";

impl OperationsRepository {
    pub async fn events_page(
        database: &DatabaseRuntime,
        query: OperationsEventQuery,
    ) -> Result<Vec<StoredOperationsEvent>> {
        if !(1..=100).contains(&query.limit) {
            return Err(OperationsError::InvalidParameters.into());
        }
        let mut sql="SELECT event_payload AS payload,CAST(row_revision AS TEXT) AS auxiliary FROM operations_event WHERE 1=1".to_owned();
        let mut values = Vec::new();
        if let Some((at, id)) = query.before {
            time(at)?;
            EventId::new(id)?;
            sql.push_str(" AND (occurred_at<$1 OR (occurred_at=$1 AND id<$2))");
            values.extend([at.into(), id.into()]);
        }
        if let Some(lifecycle) = query.lifecycle {
            sql.push_str(&format!(" AND lifecycle=${}", values.len() + 1));
            values.push(label(&lifecycle)?.into());
        }
        if let Some(rule) = query.rule {
            let field = if database.backend() == DatabaseBackendKind::Postgres {
                "CAST(event_payload AS JSONB)->'key'->>'rule'"
            } else {
                "json_extract(event_payload,'$.key.rule')"
            };
            sql.push_str(&format!(" AND {field}=${}", values.len() + 1));
            values.push(label(&rule)?.into());
        }
        sql.push_str(&format!(
            " ORDER BY occurred_at DESC,id DESC LIMIT {}",
            query.limit + 1
        ));
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    db_execute!(connection as conn, no_models, {
                        Store { conn, budget: None }
                            .rows(&sql, values)
                            .await?
                            .into_iter()
                            .map(|row| {
                                Ok(StoredOperationsEvent {
                                    event: decode(&row.payload)?,
                                    row_revision: row
                                        .auxiliary
                                        .parse()
                                        .map_err(|_| OperationsRepositoryError::InvalidStored)?,
                                })
                            })
                            .collect()
                    })
                })
            })
            .await
    }
    pub async fn deliveries_page(
        database: &DatabaseRuntime,
        query: OperationsDeliveryQuery,
    ) -> Result<Vec<OperationsDeliveryRecord>> {
        if !(1..=100).contains(&query.limit) {
            return Err(OperationsError::InvalidParameters.into());
        }
        let mut sql = format!("{DELIVERY_SELECT} WHERE 1=1");
        let mut values = Vec::new();
        if let Some((at, id)) = query.before {
            time(at)?;
            NotificationId::new(id)?;
            sql.push_str(" AND (a.occurred_at<$1 OR (a.occurred_at=$1 AND a.id<$2))");
            values.extend([at.into(), id.into()]);
        }
        if let Some(id) = query.event_id {
            sql.push_str(&format!(" AND a.event_id=${}", values.len() + 1));
            values.push(id.get().into());
        }
        sql.push_str(&format!(
            " ORDER BY a.occurred_at DESC,a.id DESC LIMIT {}",
            query.limit + 1
        ));
        Self::read_deliveries(database, sql, values, false).await
    }
    pub async fn delivery_detail(
        database: &DatabaseRuntime,
        id: NotificationId,
    ) -> Result<OperationsDeliveryRecord> {
        Self::read_deliveries(
            database,
            format!("{DELIVERY_SELECT} WHERE a.id=$1"),
            vec![id.get().into()],
            true,
        )
        .await?
        .into_iter()
        .next()
        .ok_or(OperationsRepositoryError::NotFound)
    }
    async fn read_deliveries(
        database: &DatabaseRuntime,
        sql: String,
        values: Vec<Bind>,
        details: bool,
    ) -> Result<Vec<OperationsDeliveryRecord>> {
        let postgres = database.backend() == DatabaseBackendKind::Postgres;
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    db_execute!(connection as conn, no_models, {
                        conn.transaction::<_, OperationsRepositoryError, _>(async move |conn| {
                            if postgres {
                                diesel_async::RunQueryDsl::execute(
                                    diesel::sql_query(
                                        "SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY",
                                    ),
                                    &mut *conn,
                                )
                                .await?;
                            }
                            Store { conn, budget: None }
                                .delivery_rows(&sql, values, details)
                                .await
                        })
                        .await
                    })
                })
            })
            .await
    }
    pub async fn admit_notification_test(
        database: &DatabaseRuntime,
        revision: SettingsRevision,
        sequence: NotificationSequence,
        audit: AuditedOperation,
        now: i64,
    ) -> Result<NotificationTestReceipt> {
        let ids = (0..21)
            .map(|_| NotificationId::new(database.id_generator().generate_id()))
            .collect::<std::result::Result<Vec<_>, _>>()?;
        match Self::write(
            database,
            DatabaseWorkload::Foreground,
            Command::Test(revision, sequence, ids, audit),
            now,
        )
        .await?
        {
            Response::Test(receipt) => Ok(receipt),
            _ => Err(OperationsRepositoryError::InvalidStored),
        }
    }
}

#[derive(QueryableByName)]
struct DeliveryRow {
    #[diesel(sql_type=Text)]
    destination: String,
    #[diesel(sql_type=Text)]
    metadata: String,
    #[diesel(sql_type=diesel::sql_types::Nullable<Text>)]
    job_payload: Option<String>,
}
impl Default for OperationsEventQuery {
    fn default() -> Self {
        Self {
            before: None,
            lifecycle: None,
            rule: None,
            limit: 50,
        }
    }
}
impl Default for OperationsDeliveryQuery {
    fn default() -> Self {
        Self {
            before: None,
            event_id: None,
            limit: 50,
        }
    }
}
