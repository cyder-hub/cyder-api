use super::*;
use crate::{
    operation_audit::{DatabaseMutationAudit, append_in_transaction},
    runtime::{DatabaseBackendKind, DatabaseRuntime, DatabaseWorkload, db_execute},
};
use cyder_domain::operation_audit::{AuditSummary, OperationKind, OperationTarget};
use diesel::{
    QueryableByName,
    backend::DieselReserveSpecialization,
    deserialize::FromSql,
    serialize::ToSql,
    sql_types::{BigInt, Bool, HasSqlType, Text},
};
use diesel_async::{AsyncConnection, RunQueryDsl};
use serde::{Serialize, de::DeserializeOwned};

mod management;
pub use management::*;

#[derive(QueryableByName)]
struct Row {
    #[diesel(sql_type=Text)]
    payload: String,
    #[diesel(sql_type=Text)]
    auxiliary: String,
}
enum Bind {
    Number(i64),
    Text(String),
}
impl From<i64> for Bind {
    fn from(value: i64) -> Self {
        Self::Number(value)
    }
}
impl From<String> for Bind {
    fn from(value: String) -> Self {
        Self::Text(value)
    }
}
impl From<&str> for Bind {
    fn from(value: &str) -> Self {
        Self::Text(value.into())
    }
}
fn bind<DB: diesel::backend::Backend>(
    sql: &str,
    values: Vec<Bind>,
) -> diesel::query_builder::BoxedSqlQuery<'static, DB, diesel::query_builder::SqlQuery>
where
    i64: ToSql<BigInt, DB> + Send + 'static,
    String: ToSql<Text, DB> + Send + 'static,
{
    let mut query = diesel::sql_query(sql.to_owned()).into_boxed::<DB>();
    for value in values {
        query = match value {
            Bind::Number(v) => query.bind::<BigInt, _>(v),
            Bind::Text(v) => query.bind::<Text, _>(v),
        };
    }
    query
}
fn json<T: Serialize>(value: &T) -> Result<String> {
    serde_json::to_string(value).map_err(|_| OperationsRepositoryError::InvalidStored)
}
fn decode<T: DeserializeOwned>(value: &str) -> Result<T> {
    serde_json::from_str(value).map_err(|_| OperationsRepositoryError::InvalidStored)
}
fn label<T: Serialize>(value: &T) -> Result<String> {
    decode(&json(value)?)
}
fn time(now: i64) -> Result<()> {
    if now < 0 {
        return Err(OperationsError::InvalidTime.into());
    }
    Ok(())
}

struct Store<'a, C> {
    conn: &'a mut C,
    budget: Option<(OperationsReadBudget, DatabaseBackendKind)>,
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
    async fn check_budget(&mut self) -> Result<()> {
        if let Some((budget, backend)) = &self.budget {
            let remaining = budget.remaining_ms(*backend)?;
            if *backend == DatabaseBackendKind::Postgres {
                diesel_async::RunQueryDsl::execute(
                    diesel::sql_query(format!("SET LOCAL statement_timeout={remaining}")),
                    &mut *self.conn,
                )
                .await?;
            } else {
                diesel_async::RunQueryDsl::execute(
                    diesel::sql_query("SELECT cyder_ops_read_budget()"),
                    &mut *self.conn,
                )
                .await?;
            }
        }
        Ok(())
    }
    async fn execute(&mut self, sql: &str, values: Vec<Bind>) -> Result<usize> {
        self.check_budget().await?;
        Ok(bind::<C::Backend>(sql, values)
            .execute(&mut *self.conn)
            .await?)
    }
    async fn rows(&mut self, sql: &str, values: Vec<Bind>) -> Result<Vec<Row>> {
        self.check_budget().await?;
        Ok(bind::<C::Backend>(sql, values)
            .load::<Row>(&mut *self.conn)
            .await?)
    }
    async fn one(&mut self, sql: &str, values: Vec<Bind>) -> Result<Row> {
        self.rows(sql, values)
            .await?
            .into_iter()
            .next()
            .ok_or(OperationsRepositoryError::NotFound)
    }
    async fn lock(&mut self) -> Result<()> {
        if self
            .execute(
                "UPDATE operations_notification_gate SET id=id WHERE id=1",
                vec![],
            )
            .await?
            != 1
        {
            return Err(OperationsRepositoryError::InvalidStored);
        }
        Ok(())
    }
    async fn settings(&mut self) -> Result<StoredNotificationSettings> {
        let row=self.one("SELECT settings_payload AS payload,secrets_payload||'|'||CAST(updated_at AS TEXT)||'|'||CAST(revision AS TEXT) AS auxiliary FROM operations_notification_settings WHERE id=1",vec![]).await?;
        let mut parts = row.auxiliary.rsplitn(3, '|');
        let revision: i64 = parts
            .next()
            .ok_or(OperationsRepositoryError::InvalidStored)?
            .parse()
            .map_err(|_| OperationsRepositoryError::InvalidStored)?;
        let updated_at_ms: i64 = parts
            .next()
            .ok_or(OperationsRepositoryError::InvalidStored)?
            .parse()
            .map_err(|_| OperationsRepositoryError::InvalidStored)?;
        let secrets = NotificationSecrets::decode(
            parts
                .next()
                .ok_or(OperationsRepositoryError::InvalidStored)?,
        )?;
        let value = StoredNotificationSettings {
            settings: decode(&row.payload)?,
            secrets,
            updated_at_ms,
        };
        if value.settings.revision.get() != revision {
            return Err(OperationsRepositoryError::InvalidStored);
        }
        value.validate()?;
        Ok(value)
    }
    async fn queue(&mut self) -> Result<NotificationQueueState> {
        let row=self.one("SELECT CAST(pending_count AS TEXT) AS payload,CAST(dispatching_count AS TEXT) AS auxiliary FROM operations_notification_gate WHERE id=1",vec![]).await?;
        Ok(NotificationQueueState {
            pending: row
                .payload
                .parse()
                .map_err(|_| OperationsRepositoryError::InvalidStored)?,
            dispatching: row
                .auxiliary
                .parse()
                .map_err(|_| OperationsRepositoryError::InvalidStored)?,
        })
    }
    async fn queue_observation(&mut self) -> Result<NotificationQueueObservation> {
        let queue = self.queue().await?;
        let row = self.one("SELECT COALESCE(CAST(MIN(created_at) AS TEXT),'') AS payload,'' AS auxiliary FROM operations_notification_outbox WHERE state IN ('PENDING','RETRY_PENDING','DISPATCHING')", vec![]).await?;
        let oldest_pending_created_at_ms = if row.payload.is_empty() {
            None
        } else {
            Some(
                row.payload
                    .parse()
                    .map_err(|_| OperationsRepositoryError::InvalidStored)?,
            )
        };
        Ok(NotificationQueueObservation {
            queue,
            oldest_pending_created_at_ms,
        })
    }
    async fn event(&mut self, id: EventId) -> Result<StoredOperationsEvent> {
        let row=self.one("SELECT event_payload AS payload,CAST(row_revision AS TEXT)||':'||lifecycle||':'||CAST(version AS TEXT) AS auxiliary FROM operations_event WHERE id=$1",vec![id.get().into()]).await?;
        let event: OperationsEvent = decode(&row.payload)?;
        let (revision, rest) = row
            .auxiliary
            .split_once(':')
            .ok_or(OperationsRepositoryError::InvalidStored)?;
        let row_revision: i64 = revision
            .parse()
            .map_err(|_| OperationsRepositoryError::InvalidStored)?;
        if row_revision <= 0
            || event.id() != id
            || rest != format!("{}:{}", label(&event.lifecycle())?, event.version().get())
        {
            return Err(OperationsRepositoryError::InvalidStored);
        }
        Ok(StoredOperationsEvent {
            event,
            row_revision,
        })
    }
    async fn job(&mut self, id: NotificationId) -> Result<DeliveryJob> {
        let row=self.one("SELECT job_payload AS payload,state||':'||COALESCE(CAST(lease_token AS TEXT),'')||':'||CAST(settings_revision AS TEXT) AS auxiliary FROM operations_notification_outbox WHERE id=$1",vec![id.get().into()]).await?;
        let job: DeliveryJob = decode(&row.payload)?;
        let expected = format!(
            "{}:{}:{}",
            label(&job.state())?,
            job.current_attempt()
                .map(|id| id.get().to_string())
                .unwrap_or_default(),
            job.key().settings_revision.get()
        );
        if job.id() != id || row.auxiliary != expected {
            return Err(OperationsRepositoryError::InvalidStored);
        }
        Ok(job)
    }
    async fn event_head(&mut self, id: EventId) -> Result<OperationsEventHead> {
        let stored = self.event(id).await?;
        let row=self.one("SELECT CAST(next_notification_sequence AS TEXT) AS payload,COALESCE(CAST((SELECT MAX(a.occurred_at) FROM operations_notification_admission a WHERE a.event_id=operations_event.id AND a.phase IN ('FIRST','REPEAT','RESEND')) AS TEXT),'') AS auxiliary FROM operations_event WHERE id=$1",vec![id.get().into()]).await?;
        let sequence = row
            .payload
            .parse::<i64>()
            .map_err(|_| OperationsRepositoryError::InvalidStored)?;
        let last_notification_at_ms = if row.auxiliary.is_empty() {
            None
        } else {
            Some(
                row.auxiliary
                    .parse::<i64>()
                    .map_err(|_| OperationsRepositoryError::InvalidStored)?,
            )
        };
        if last_notification_at_ms.is_some_and(|time| time < 0) {
            return Err(OperationsRepositoryError::InvalidStored);
        }
        Ok(OperationsEventHead {
            stored,
            next_notification_sequence: NotificationSequence::new(sequence)?,
            last_notification_at_ms,
        })
    }
    async fn active_event(&mut self, key: EventKey) -> Result<Option<OperationsEventHead>> {
        key.validate()?;
        let rows=self.rows("SELECT CAST(id AS TEXT) AS payload,'' AS auxiliary FROM operations_event WHERE event_key=$1 AND lifecycle='ACTIVE'",vec![json(&key)?.into()]).await?;
        if rows.len() > 1 {
            return Err(OperationsRepositoryError::InvalidStored);
        }
        match rows.as_slice().first() {
            Some(row) => Ok(Some(
                self.event_head(EventId::new(
                    row.payload
                        .parse()
                        .map_err(|_| OperationsRepositoryError::InvalidStored)?,
                )?)
                .await?,
            )),
            None => Ok(None),
        }
    }
    async fn active_page(&mut self, after: i64) -> Result<Vec<OperationsEventHead>> {
        if after < 0 {
            return Err(OperationsError::InvalidParameters.into());
        }
        let rows = self.rows("SELECT event_payload AS payload,CAST(row_revision AS TEXT)||':'||CAST(next_notification_sequence AS TEXT)||':'||COALESCE(CAST((SELECT MAX(a.occurred_at) FROM operations_notification_admission a WHERE a.event_id=operations_event.id AND a.phase IN ('FIRST','REPEAT','RESEND')) AS TEXT),'') AS auxiliary FROM operations_event WHERE lifecycle='ACTIVE' AND id>$1 ORDER BY id LIMIT 500", vec![after.into()]).await?;
        let mut heads = Vec::with_capacity(rows.len());
        let mut last = after;
        for row in rows {
            let event: OperationsEvent = decode(&row.payload)?;
            let parts: Vec<_> = row.auxiliary.split(':').collect();
            if parts.len() != 3
                || event.lifecycle() != EventLifecycle::Active
                || event.id().get() <= last
            {
                return Err(OperationsRepositoryError::InvalidStored);
            }
            let row_revision = parts[0]
                .parse::<i64>()
                .map_err(|_| OperationsRepositoryError::InvalidStored)?;
            let sequence = parts[1]
                .parse::<i64>()
                .map_err(|_| OperationsRepositoryError::InvalidStored)?;
            let last_notification_at_ms = if parts[2].is_empty() {
                None
            } else {
                Some(
                    parts[2]
                        .parse::<i64>()
                        .map_err(|_| OperationsRepositoryError::InvalidStored)?,
                )
            };
            if row_revision <= 0 || last_notification_at_ms.is_some_and(|at| at < 0) {
                return Err(OperationsRepositoryError::InvalidStored);
            }
            last = event.id().get();
            heads.push(OperationsEventHead {
                stored: StoredOperationsEvent {
                    event,
                    row_revision,
                },
                next_notification_sequence: NotificationSequence::new(sequence)?,
                last_notification_at_ms,
            });
        }
        Ok(heads)
    }
    async fn notify_event(
        &mut self,
        event: &OperationsEvent,
        phase: NotificationPhase,
        settings: &StoredNotificationSettings,
        ids: Vec<NotificationId>,
        now: i64,
    ) -> Result<(
        NotificationSequence,
        Vec<(NotificationId, AdmissionDecision)>,
    )> {
        if phase == NotificationPhase::Test
            || ids.len() != 21
            || ids.iter().collect::<std::collections::HashSet<_>>().len() != 21
        {
            return Err(OperationsError::InvalidParameters.into());
        }
        let head = self.event_head(event.id()).await?;
        if phase == NotificationPhase::Repeat {
            let config = settings
                .settings
                .rules
                .iter()
                .find(|rule| rule.key() == event.key())
                .cloned()
                .map(Ok)
                .unwrap_or_else(|| RuleConfig::default_for(event.key().rule, event.key().scope))?;
            if !config.enabled
                || event.observation() != ObservationState::Fresh
                || now
                    < head
                        .last_notification_at_ms
                        .unwrap_or(event.occurred_at_ms())
                || now
                    - head
                        .last_notification_at_ms
                        .unwrap_or(event.occurred_at_ms())
                    < config.repeat_interval_ms
            {
                return Err(OperationsRepositoryError::Conflict);
            }
        }
        let sequence = if matches!(
            phase,
            NotificationPhase::First | NotificationPhase::Recovery
        ) {
            NotificationSequence::new(1)?
        } else {
            head.next_notification_sequence
        };
        let next = head.next_notification_sequence.get().max(
            sequence
                .get()
                .checked_add(1)
                .ok_or(OperationsError::Overflow)?,
        );
        self.execute(
            "UPDATE operations_event SET next_notification_sequence=$1 WHERE id=$2",
            vec![next.into(), event.id().get().into()],
        )
        .await?;
        let mut destinations = vec![NotificationDestination::Webhook {}];
        if let Some(smtp) = &settings.settings.smtp {
            destinations.extend(
                smtp.recipients
                    .iter()
                    .cloned()
                    .map(|recipient| NotificationDestination::Smtp { recipient }),
            );
        }
        let mut admissions = Vec::with_capacity(destinations.len());
        for (destination, id) in destinations.into_iter().zip(ids) {
            let request = NotificationRequest {
                id,
                key: NotificationDedupKey {
                    subject: NotificationSubject::Event {
                        id: event.id(),
                        version: event.version(),
                    },
                    phase,
                    destination,
                    settings_revision: settings.settings.revision,
                    sequence,
                },
            };
            let admitted = self.admit(request, now).await?;
            admissions.push((id, admitted));
        }
        Ok((sequence, admissions))
    }
    async fn apply_event_notice(
        &mut self,
        event: OperationsEvent,
        expected: Option<i64>,
        revision: SettingsRevision,
        phase: Option<NotificationPhase>,
        ids: Vec<NotificationId>,
        audit: Option<DatabaseMutationAudit>,
        now: i64,
    ) -> Result<OperationsEventWriteReceipt> {
        let settings = self.settings().await?;
        if phase == Some(NotificationPhase::Resend) {
            return Err(OperationsError::InvalidParameters.into());
        }
        if settings.settings.revision != revision {
            return Err(OperationsRepositoryError::Conflict);
        }
        if expected.is_none() && self.active_event(event.key()).await?.is_some() {
            return Err(OperationsRepositoryError::Conflict);
        }
        let saved = self
            .apply_event(event, expected, vec![], audit, now)
            .await?;
        let (sequence, admissions) = if let Some(phase) = phase {
            let (sequence, admissions) = self
                .notify_event(&saved.event, phase, &settings, ids, now)
                .await?;
            (Some(sequence), admissions)
        } else {
            (None, vec![])
        };
        Ok(OperationsEventWriteReceipt {
            stored: saved,
            sequence,
            admissions,
        })
    }
    async fn resend_event(
        &mut self,
        id: EventId,
        expected: i64,
        revision: SettingsRevision,
        ids: Vec<NotificationId>,
        audit: DatabaseMutationAudit,
        now: i64,
    ) -> Result<OperationsEventWriteReceipt> {
        let settings = self.settings().await?;
        let head = self.event_head(id).await?;
        if settings.settings.revision != revision || head.stored.row_revision != expected {
            return Err(OperationsRepositoryError::Conflict);
        }
        if !matches!(
            head.stored.event.lifecycle(),
            EventLifecycle::Active | EventLifecycle::Recovered
        ) || head.stored.event.last_seen_ms() > now
            || head
                .stored
                .event
                .terminal_at_ms()
                .is_some_and(|at| at > now)
        {
            return Err(OperationsError::InvalidTransition.into());
        }
        let next = expected.checked_add(1).ok_or(OperationsError::Overflow)?;
        if audit.operation().kind() != OperationKind::OperationsEventResend
            || audit.operation().target() != &(OperationTarget::OperationsEvent { id: id.get() })
            || audit.operation().revision() != Some(next)
            || !matches!(
                audit.operation().summary(),
                AuditSummary::Event {
                    silence_until: None,
                    reason: Some(_)
                }
            )
        {
            return Err(OperationsRepositoryError::InvalidStored);
        }
        self.execute(
            "UPDATE operations_event SET row_revision=$1 WHERE id=$2 AND row_revision=$3",
            vec![next.into(), id.get().into(), expected.into()],
        )
        .await?;
        let (sequence, admissions) = self
            .notify_event(
                &head.stored.event,
                NotificationPhase::Resend,
                &settings,
                ids,
                now,
            )
            .await?;
        self.append_audit(&audit).await?;
        Ok(OperationsEventWriteReceipt {
            stored: StoredOperationsEvent {
                event: head.stored.event,
                row_revision: next,
            },
            sequence: Some(sequence),
            admissions,
        })
    }
    async fn save_job(&mut self, previous: DeliveryState, job: &DeliveryJob) -> Result<()> {
        let lease = job
            .current_attempt()
            .map(|id| id.get().to_string())
            .unwrap_or_default();
        let until = job
            .attempt_deadline_ms()
            .map(|id| id.to_string())
            .unwrap_or_default();
        let terminal = job
            .terminal_at_ms()
            .map(|id| id.to_string())
            .unwrap_or_default();
        let changed=self.execute("UPDATE operations_notification_outbox SET state=$1,next_attempt_at=$2,lease_token=CAST(NULLIF($3,'') AS BIGINT),lease_until=CAST(NULLIF($4,'') AS BIGINT),terminal_at=CAST(NULLIF($5,'') AS BIGINT),job_payload=$6 WHERE id=$7 AND state=$8",vec![label(&job.state())?.into(),job.next_attempt_ms().into(),lease.into(),until.into(),terminal.into(),json(job)?.into(),job.id().get().into(),label(&previous)?.into()]).await?;
        if changed != 1 {
            return Err(OperationsRepositoryError::StaleLease);
        }
        let pending_delta = i64::from(!job.state().terminal()) - i64::from(!previous.terminal());
        let dispatch_delta = i64::from(job.state() == DeliveryState::Dispatching)
            - i64::from(previous == DeliveryState::Dispatching);
        self.execute("UPDATE operations_notification_gate SET pending_count=pending_count+$1,dispatching_count=dispatching_count+$2 WHERE id=1",vec![pending_delta.into(),dispatch_delta.into()]).await?;
        Ok(())
    }
    async fn cancel_unsent(
        &mut self,
        state: DeliveryState,
        now: i64,
        revision: Option<SettingsRevision>,
        event: Option<EventId>,
    ) -> Result<usize> {
        // Closed serialized fields only. This bounded bulk update keeps payload
        // and indexed state together without loading all 10,000 queue entries.
        let predicate = if revision.is_some() {
            "settings_revision<>$3"
        } else {
            "event_id=$3"
        };
        let identity = revision
            .map(|v| v.get())
            .or(event.map(|v| v.get()))
            .ok_or(OperationsRepositoryError::InvalidStored)?;
        let sql = format!(
            "UPDATE operations_notification_outbox SET job_payload=replace(replace(job_payload,'\"state\":\"'||state||'\"','\"state\":\"'||$1||'\"'),'\"terminal_at_ms\":null','\"terminal_at_ms\":'||CAST($2 AS TEXT)),state=$1,terminal_at=$2 WHERE state IN ('PENDING','RETRY_PENDING') AND {predicate}"
        );
        let count = self
            .execute(
                &sql,
                vec![label(&state)?.into(), now.into(), identity.into()],
            )
            .await?;
        self.execute(
            "UPDATE operations_notification_gate SET pending_count=pending_count-$1 WHERE id=1",
            vec![(count as i64).into()],
        )
        .await?;
        Ok(count)
    }
    async fn append_audit(&mut self, audit: &DatabaseMutationAudit) -> Result<()> {
        self.check_budget().await?;
        append_in_transaction(self.conn, audit.operation(), audit.stage()).await?;
        Ok(())
    }
    async fn update_settings(
        &mut self,
        expected: SettingsRevision,
        mut candidate: StoredNotificationSettings,
        audit: DatabaseMutationAudit,
    ) -> Result<StoredNotificationSettings> {
        candidate.validate()?;
        let current = self.settings().await?;
        if current.settings.revision != expected || candidate.settings.revision != expected {
            return Err(OperationsRepositoryError::Conflict);
        }
        if !preserves_retired_rules(&current.settings.rules, &candidate.settings.rules) {
            return Err(OperationsError::InvalidParameters.into());
        }
        candidate.settings.revision = expected.next()?;
        if audit.operation().kind() != OperationKind::NotificationSettingsUpdate
            || audit.operation().target() != &(OperationTarget::NotificationSettings {})
            || audit.operation().revision() != Some(candidate.settings.revision.get())
            || !matches!(audit.operation().summary(),AuditSummary::NotificationSettings {webhook_enabled,email_enabled,secret_changed}
                if *webhook_enabled==candidate.settings.webhook.enabled && *email_enabled==candidate.settings.smtp.as_ref().is_some_and(|s|s.enabled) && *secret_changed==(candidate.secrets!=current.secrets))
        {
            return Err(OperationsRepositoryError::InvalidStored);
        }
        self.execute("UPDATE operations_notification_settings SET revision=$1,settings_payload=$2,secrets_payload=$3,updated_at=$4 WHERE id=1",vec![candidate.settings.revision.get().into(),json(&candidate.settings)?.into(),candidate.secrets.encode()?.into(),candidate.updated_at_ms.into()]).await?;
        self.cancel_unsent(
            DeliveryState::Superseded,
            candidate.updated_at_ms,
            Some(candidate.settings.revision),
            None,
        )
        .await?;
        self.append_audit(&audit).await?;
        Ok(candidate)
    }
    async fn admit(&mut self, request: NotificationRequest, now: i64) -> Result<AdmissionDecision> {
        request.key.validate()?;
        let settings = self.settings().await?;
        if request.key.settings_revision != settings.settings.revision {
            return Err(OperationsRepositoryError::Conflict);
        }
        let (event_id, version, silenced, permits) = match request.key.subject {
            NotificationSubject::Event { id, version } => {
                let event = self.event(id).await?.event;
                let phase_valid = if request.key.phase == NotificationPhase::Recovery {
                    event.lifecycle() == EventLifecycle::Recovered
                } else if request.key.phase == NotificationPhase::Resend {
                    matches!(
                        event.lifecycle(),
                        EventLifecycle::Active | EventLifecycle::Recovered
                    )
                } else {
                    event.lifecycle() == EventLifecycle::Active
                };
                if event.version() != version || !phase_valid {
                    return Err(OperationsRepositoryError::Conflict);
                }
                (
                    Some(id),
                    Some(version),
                    event.is_silenced(now),
                    event.key().permits_notification(),
                )
            }
            NotificationSubject::Test {} => (None, None, false, true),
        };
        let destination = json(&request.key.destination)?;
        let event_value = event_id.map(|v| v.get().to_string()).unwrap_or_default();
        let version_value = version.map(|v| v.get().to_string()).unwrap_or_default();
        let existing=self.rows("SELECT CAST(id AS TEXT) AS payload,'' AS auxiliary FROM operations_notification_admission WHERE ((event_id=CAST(NULLIF($1,'') AS BIGINT)) OR (event_id IS NULL AND $1='')) AND ((event_version=CAST(NULLIF($2,'') AS BIGINT)) OR (event_version IS NULL AND $2='')) AND phase=$3 AND notice_sequence=$4 AND settings_revision=$5 AND destination_key=$6",vec![event_value.clone().into(),version_value.clone().into(),label(&request.key.phase)?.into(),request.key.sequence.get().into(),request.key.settings_revision.get().into(),destination.clone().into()]).await?;
        if !existing.is_empty() {
            return Ok(AdmissionDecision::AlreadyRecorded);
        }
        let (configured, enabled) = match &request.key.destination {
            NotificationDestination::Webhook {} => (
                settings.settings.webhook.endpoint_configured,
                settings.settings.webhook.enabled,
            ),
            NotificationDestination::Smtp { recipient } => {
                let smtp = settings.settings.smtp.as_ref();
                if smtp.is_some_and(|s| !s.recipients.contains(recipient)) {
                    return Err(OperationsRepositoryError::InvalidStored);
                }
                (smtp.is_some(), smtp.is_some_and(|s| s.enabled))
            }
        };
        let admission = notification_admission(
            configured,
            enabled,
            silenced,
            self.queue().await?.pending as usize,
            permits,
        );
        let decision = match admission {
            Ok(()) => "QUEUED".into(),
            Err(reason) => label(&reason)?,
        };
        self.execute("INSERT INTO operations_notification_admission(id,event_id,event_version,phase,notice_sequence,settings_revision,destination_key,decision,occurred_at) VALUES($1,CAST(NULLIF($2,'') AS BIGINT),CAST(NULLIF($3,'') AS BIGINT),$4,$5,$6,$7,$8,$9)",vec![request.id.get().into(),event_value.into(),version_value.into(),label(&request.key.phase)?.into(),request.key.sequence.get().into(),request.key.settings_revision.get().into(),destination.into(),decision.into(),now.into()]).await?;
        if let Err(reason) = admission {
            return Ok(AdmissionDecision::Suppressed(reason));
        }
        let job = DeliveryJob::new(request.id, request.key, now)?;
        self.execute("INSERT INTO operations_notification_outbox(id,event_id,settings_revision,state,created_at,expires_at,next_attempt_at,job_payload) VALUES($1,CAST(NULLIF($2,'') AS BIGINT),$3,'PENDING',$4,$5,$4,$6)",vec![job.id().get().into(),event_id.map(|id|id.get().to_string()).unwrap_or_default().into(),job.key().settings_revision.get().into(),now.into(),job.expires_at_ms().into(),json(&job)?.into()]).await?;
        self.execute(
            "UPDATE operations_notification_gate SET pending_count=pending_count+1 WHERE id=1",
            vec![],
        )
        .await?;
        Ok(AdmissionDecision::Queued)
    }
    async fn apply_event(
        &mut self,
        event: OperationsEvent,
        expected: Option<i64>,
        notices: Vec<NotificationRequest>,
        audit: Option<DatabaseMutationAudit>,
        now: i64,
    ) -> Result<StoredOperationsEvent> {
        if notices.len() > 21 {
            return Err(OperationsError::InvalidParameters.into());
        }
        // Verify the persisted domain shape before a single durable write.
        let event: OperationsEvent = decode(&json(&event)?)?;
        if event.last_seen_ms() > now
            || event.terminal_at_ms().is_some_and(|at| at > now)
            || (expected.is_none()
                && (event.lifecycle() != EventLifecycle::Active || event.version().get() != 1))
        {
            return Err(OperationsRepositoryError::InvalidStored);
        }
        let mut append_stage = true;
        let next_revision = if let Some(expected) = expected {
            let old = self.event(event.id()).await?;
            if old.row_revision != expected
                || old.event.key() != event.key()
                || old.event.lifecycle() != EventLifecycle::Active
                || old.event.occurred_at_ms() != event.occurred_at_ms()
                || old.event.last_seen_ms() > event.last_seen_ms()
            {
                return Err(OperationsRepositoryError::Conflict);
            }
            append_stage = old.event.lifecycle() != event.lifecycle();
            let expected_version = if append_stage {
                old.event.version().next()?
            } else {
                old.event.version()
            };
            if expected_version != event.version() {
                return Err(OperationsRepositoryError::Conflict);
            }
            let next = expected.checked_add(1).ok_or(OperationsError::Overflow)?;
            self.execute("UPDATE operations_event SET version=$1,row_revision=$2,lifecycle=$3,observation=$4,last_seen=$5,terminal_at=CAST(NULLIF($6,'') AS BIGINT),event_payload=$7 WHERE id=$8",vec![event.version().get().into(),next.into(),label(&event.lifecycle())?.into(),label(&event.observation())?.into(),event.last_seen_ms().into(),event.terminal_at_ms().map(|t|t.to_string()).unwrap_or_default().into(),json(&event)?.into(),event.id().get().into()]).await?;
            if event.lifecycle() != EventLifecycle::Active {
                self.cancel_unsent(DeliveryState::Cancelled, now, None, Some(event.id()))
                    .await?;
            }
            next
        } else {
            self.execute("INSERT INTO operations_event(id,event_key,version,row_revision,lifecycle,observation,occurred_at,last_seen,terminal_at,event_payload) VALUES($1,$2,$3,1,$4,$5,$6,$7,CAST(NULLIF($8,'') AS BIGINT),$9)",vec![event.id().get().into(),json(&event.key())?.into(),event.version().get().into(),label(&event.lifecycle())?.into(),label(&event.observation())?.into(),event.occurred_at_ms().into(),event.last_seen_ms().into(),event.terminal_at_ms().map(|t|t.to_string()).unwrap_or_default().into(),json(&event)?.into()]).await?;
            1
        };
        if append_stage {
            self.execute("INSERT INTO operations_event_stage(event_id,sequence,lifecycle,occurred_at) VALUES($1,$2,$3,$4)",vec![event.id().get().into(),event.version().get().into(),label(&event.lifecycle())?.into(),now.into()]).await?;
        }
        for request in notices {
            if request.key.subject
                != (NotificationSubject::Event {
                    id: event.id(),
                    version: event.version(),
                })
            {
                return Err(OperationsRepositoryError::InvalidStored);
            }
            self.admit(request, now).await?;
        }
        if let Some(audit) = audit {
            if audit.operation().revision() != Some(next_revision) {
                return Err(OperationsRepositoryError::InvalidStored);
            }
            let expected_summary = match audit.operation().kind() {
                OperationKind::OperationsEventSilence => {
                    let silence = event
                        .silence_state()
                        .ok_or(OperationsRepositoryError::InvalidStored)?;
                    AuditSummary::Event {
                        silence_until: Some(silence.until_ms),
                        reason: Some(silence.reason),
                    }
                }
                OperationKind::OperationsEventUnsilence => {
                    if event.silence_state().is_some() {
                        return Err(OperationsRepositoryError::InvalidStored);
                    }
                    AuditSummary::Event {
                        silence_until: None,
                        reason: None,
                    }
                }
                _ => return Err(OperationsRepositoryError::InvalidStored),
            };
            if audit.operation().summary() != &expected_summary
                || event.lifecycle() != EventLifecycle::Active
            {
                return Err(OperationsRepositoryError::InvalidStored);
            }
            if audit.operation().target()
                != &(OperationTarget::OperationsEvent {
                    id: event.id().get(),
                })
                || audit.operation().kind().permission()
                    != cyder_domain::user::UserOperation::OperationsEventManage
            {
                return Err(OperationsRepositoryError::InvalidStored);
            }
            self.append_audit(&audit).await?;
        }
        Ok(StoredOperationsEvent {
            event,
            row_revision: next_revision,
        })
    }
    async fn finish(
        &mut self,
        id: NotificationId,
        attempt: AttemptId,
        result: DeliveryResult,
        now: i64,
        jitter: i64,
    ) -> Result<DeliveryJob> {
        let mut job = self.job(id).await?;
        if job.current_attempt() != Some(attempt) {
            return Err(OperationsRepositoryError::StaleLease);
        }
        result.validate(&job.key().destination)?;
        let previous = job.state();
        job.finish_attempt(attempt, result.outcome, now, jitter, result.retry_after_ms)?;
        let changed=self.execute("UPDATE operations_notification_attempt SET finished_at=$1,outcome=$2,result_payload=$3 WHERE id=$4 AND notification_id=$5 AND finished_at IS NULL",vec![now.into(),label(&result.outcome)?.into(),json(&result)?.into(),attempt.get().into(),id.get().into()]).await?;
        if changed != 1 {
            return Err(OperationsRepositoryError::StaleLease);
        }
        self.save_job(previous, &job).await?;
        Ok(job)
    }
    async fn claim(&mut self, attempt: AttemptId, now: i64) -> Result<Option<NotificationClaim>> {
        let expired=self.rows("SELECT CAST(id AS TEXT) AS payload,'' AS auxiliary FROM operations_notification_outbox WHERE state='DISPATCHING' AND lease_until<=$1 ORDER BY lease_until,id LIMIT 4",vec![now.into()]).await?;
        for row in expired {
            let id = NotificationId::new(
                row.payload
                    .parse()
                    .map_err(|_| OperationsRepositoryError::InvalidStored)?,
            )?;
            let job = self.job(id).await?;
            self.finish(
                id,
                job.current_attempt()
                    .ok_or(OperationsRepositoryError::InvalidStored)?,
                DeliveryResult::uncertain(DeliveryCode::LeaseExpired),
                now,
                0,
            )
            .await?;
        }
        if self.queue().await?.dispatching >= SENDER_LIMIT as i64 {
            return Ok(None);
        }
        let settings = self.settings().await?;
        // A durable bounded scan cursor prevents 500 silenced head entries
        // from starving later destinations. Wrap only after exhausting a page.
        let cursor = self.one("SELECT CAST(scan_due_at AS TEXT) AS payload,CAST(scan_id AS TEXT) AS auxiliary FROM operations_notification_gate WHERE id=1", vec![]).await?;
        let due: i64 = cursor
            .payload
            .parse()
            .map_err(|_| OperationsRepositoryError::InvalidStored)?;
        let after: i64 = cursor
            .auxiliary
            .parse()
            .map_err(|_| OperationsRepositoryError::InvalidStored)?;
        let query = "SELECT CAST(id AS TEXT) AS payload,CAST(next_attempt_at AS TEXT) AS auxiliary FROM operations_notification_outbox WHERE state IN ('PENDING','RETRY_PENDING') AND next_attempt_at<=$1 AND (next_attempt_at>$2 OR (next_attempt_at=$2 AND id>$3)) ORDER BY next_attempt_at,id LIMIT 500";
        let mut ready = self
            .rows(query, vec![now.into(), due.into(), after.into()])
            .await?;
        if ready.is_empty() && (due != 0 || after != 0) {
            ready = self
                .rows(query, vec![now.into(), 0_i64.into(), 0_i64.into()])
                .await?;
        }
        let mut scanned = None;
        for row in ready {
            let id = NotificationId::new(
                row.payload
                    .parse()
                    .map_err(|_| OperationsRepositoryError::InvalidStored)?,
            )?;
            let due: i64 = row
                .auxiliary
                .parse()
                .map_err(|_| OperationsRepositoryError::InvalidStored)?;
            scanned = Some((due, id.get()));
            let mut job = self.job(id).await?;
            let previous = job.state();
            let event = match job.key().subject {
                NotificationSubject::Event { id, .. } => Some(self.event(id).await?.event),
                NotificationSubject::Test {} => None,
            };
            // This fence applies before startup's bounded close scan finishes.
            // Only unsent work reaches this branch; DISPATCHING lease recovery
            // above preserves its actual or unknown attempt outcome.
            if event.as_ref().is_some_and(|event| event.key().is_retired()) {
                job.cancel_unsent(DeliveryState::Cancelled, now)?;
                self.save_job(previous, &job).await?;
                continue;
            }
            let enabled = match &job.key().destination {
                NotificationDestination::Webhook {} => settings.settings.webhook.enabled,
                NotificationDestination::Smtp { recipient } => settings
                    .settings
                    .smtp
                    .as_ref()
                    .is_some_and(|s| s.enabled && s.recipients.contains(recipient)),
            };
            let context = DispatchContext {
                settings_revision: settings.settings.revision,
                channel_enabled: enabled,
                event: event.as_ref().map(|e| (e.version(), e.lifecycle())),
                silenced: event.as_ref().is_some_and(|e| e.is_silenced(now)),
            };
            let decision = job.begin_attempt(context, attempt, now)?;
            if job.state() != previous {
                self.save_job(previous, &job).await?;
            }
            if decision == DispatchDecision::Started {
                self.execute(
                    "UPDATE operations_notification_gate SET scan_due_at=$1,scan_id=$2 WHERE id=1",
                    vec![due.into(), id.get().into()],
                )
                .await?;
                self.execute("INSERT INTO operations_notification_attempt(id,notification_id,attempt_number,started_at) VALUES($1,$2,$3,$4)",vec![attempt.get().into(),job.id().get().into(),i64::from(job.attempt_count()).into(),now.into()]).await?;
                return Ok(Some(NotificationClaim {
                    event,
                    job,
                    attempt_id: attempt,
                    settings,
                }));
            }
        }
        if let Some((due, id)) = scanned {
            self.execute(
                "UPDATE operations_notification_gate SET scan_due_at=$1,scan_id=$2 WHERE id=1",
                vec![due.into(), id.into()],
            )
            .await?;
        }
        Ok(None)
    }
    async fn cleanup(&mut self, now: i64, limit: usize) -> Result<CleanupResult> {
        if limit == 0 || limit > SOURCE_PAGE_LIMIT {
            return Err(OperationsError::InvalidParameters.into());
        }
        let mut result = CleanupResult::default();
        let attempts=self.rows("SELECT CAST(a.id AS TEXT) AS payload,CAST(n.terminal_at AS TEXT) AS auxiliary FROM operations_notification_attempt a JOIN operations_notification_outbox n ON n.id=a.notification_id WHERE n.terminal_at<=$1 ORDER BY n.terminal_at,a.id LIMIT $2",vec![(now - ATTEMPT_RETENTION_MS).into(),(limit as i64).into()]).await?;
        let cursor = |row: &Row, layer| -> Result<CleanupCursor> {
            Ok(CleanupCursor {
                layer,
                terminal_at_ms: row
                    .auxiliary
                    .parse()
                    .map_err(|_| OperationsRepositoryError::InvalidStored)?,
                id: row
                    .payload
                    .parse()
                    .map_err(|_| OperationsRepositoryError::InvalidStored)?,
            })
        };
        if let Some(last) = attempts.last() {
            result.last_cursor = Some(cursor(last, CleanupLayer::Attempt)?);
            let ids: Vec<Bind> = attempts
                .iter()
                .map(|row| {
                    row.payload
                        .parse::<i64>()
                        .map(Into::into)
                        .map_err(|_| OperationsRepositoryError::InvalidStored)
                })
                .collect::<Result<_>>()?;
            let slots = (1..=ids.len())
                .map(|i| format!("${i}"))
                .collect::<Vec<_>>()
                .join(",");
            result.attempt_details = self
                .execute(
                    &format!("DELETE FROM operations_notification_attempt WHERE id IN ({slots})"),
                    ids,
                )
                .await?;
        }
        result.deleted_rows = result.attempt_details;
        let mut remaining = limit - result.attempt_details;
        if remaining == 0 {
            return Ok(result);
        }
        // Remove only child summaries of expired terminal parents (or old test
        // commands). Active parents and any unfinished sibling protect all.
        let eligible = "((n.event_id IS NULL AND n.terminal_at<=$1) OR EXISTS(SELECT 1 FROM operations_event e WHERE e.id=n.event_id AND e.lifecycle<>'ACTIVE' AND e.terminal_at<=$1 AND NOT EXISTS(SELECT 1 FROM operations_notification_outbox u WHERE u.event_id=e.id AND u.terminal_at IS NULL)))";
        let rows=self.rows(&format!("SELECT CAST(n.id AS TEXT) AS payload,CAST(n.terminal_at AS TEXT) AS auxiliary FROM operations_notification_outbox n WHERE n.terminal_at IS NOT NULL AND {eligible} AND NOT EXISTS(SELECT 1 FROM operations_notification_attempt a WHERE a.notification_id=n.id) ORDER BY n.terminal_at,n.id LIMIT $2"),vec![(now - EVENT_RETENTION_MS).into(),(remaining as i64).into()]).await?;
        // Admission and outbox are two actual rows. Cascades contain no attempts.
        for row in rows.into_iter().take(remaining / 2) {
            result.last_cursor = Some(cursor(&row, CleanupLayer::Delivery)?);
            let id: i64 = row
                .payload
                .parse()
                .map_err(|_| OperationsRepositoryError::InvalidStored)?;
            self.execute(
                "DELETE FROM operations_notification_admission WHERE id=$1",
                vec![id.into()],
            )
            .await?;
            result.terminal_jobs += 1;
            result.deleted_rows += 2;
            remaining -= 2;
        }
        if remaining == 0 {
            return Ok(result);
        }
        // Suppressed tests have neither an event nor an outbox row. Their
        // admission decision is terminal, so retain it from occurred_at.
        let admissions=self.rows("SELECT CAST(a.id AS TEXT) AS payload,CAST(a.occurred_at AS TEXT) AS auxiliary FROM operations_notification_admission a WHERE a.event_id IS NULL AND a.occurred_at<=$1 AND NOT EXISTS(SELECT 1 FROM operations_notification_outbox n WHERE n.id=a.id) ORDER BY a.occurred_at,a.id LIMIT $2",vec![(now - EVENT_RETENTION_MS).into(),(remaining as i64).into()]).await?;
        if let Some(last) = admissions.last() {
            result.last_cursor = Some(cursor(last, CleanupLayer::Admission)?);
            let ids: Vec<Bind> = admissions
                .iter()
                .map(|row| {
                    row.payload
                        .parse::<i64>()
                        .map(Into::into)
                        .map_err(|_| OperationsRepositoryError::InvalidStored)
                })
                .collect::<Result<_>>()?;
            let slots = (1..=ids.len())
                .map(|i| format!("${i}"))
                .collect::<Vec<_>>()
                .join(",");
            let deleted = self
                .execute(
                    &format!("DELETE FROM operations_notification_admission WHERE id IN ({slots})"),
                    ids,
                )
                .await?;
            result.deleted_rows += deleted;
            remaining -= deleted;
        }
        if remaining == 0 {
            return Ok(result);
        }
        let parents=self.rows("SELECT CAST(id AS TEXT) AS payload,CAST(terminal_at AS TEXT) AS auxiliary FROM operations_event e WHERE lifecycle<>'ACTIVE' AND terminal_at<=$1 AND NOT EXISTS(SELECT 1 FROM operations_notification_outbox n WHERE n.event_id=e.id) ORDER BY terminal_at,id LIMIT $2",vec![(now - EVENT_RETENTION_MS).into(),(remaining as i64).into()]).await?;
        for row in parents {
            if remaining == 0 {
                break;
            }
            result.last_cursor = Some(cursor(&row, CleanupLayer::Event)?);
            let id: i64 = row
                .payload
                .parse()
                .map_err(|_| OperationsRepositoryError::InvalidStored)?;
            let stages=self.execute("DELETE FROM operations_event_stage WHERE event_id=$1 AND sequence IN(SELECT sequence FROM operations_event_stage WHERE event_id=$1 ORDER BY sequence LIMIT $2)",vec![id.into(),(remaining as i64).into()]).await?;
            remaining -= stages;
            result.deleted_rows += stages;
            if remaining == 0 {
                break;
            }
            let admissions=self.execute("DELETE FROM operations_notification_admission WHERE event_id=$1 AND id IN(SELECT id FROM operations_notification_admission WHERE event_id=$1 ORDER BY id LIMIT $2)",vec![id.into(),(remaining as i64).into()]).await?;
            remaining -= admissions;
            result.deleted_rows += admissions;
            if remaining == 0 {
                break;
            }
            let deleted=self.execute("DELETE FROM operations_event WHERE id=$1 AND NOT EXISTS(SELECT 1 FROM operations_event_stage s WHERE s.event_id=$1) AND NOT EXISTS(SELECT 1 FROM operations_notification_admission a WHERE a.event_id=$1)",vec![id.into()]).await?;
            remaining -= deleted;
            result.terminal_events += deleted;
            result.deleted_rows += deleted;
        }
        Ok(result)
    }
}

enum Command {
    Test(
        SettingsRevision,
        NotificationSequence,
        Vec<NotificationId>,
        cyder_domain::operation_audit::AuditedOperation,
    ),
    SettingsUpdate(
        SettingsRevision,
        StoredNotificationSettings,
        DatabaseMutationAudit,
    ),
    ApplyEvent(
        OperationsEvent,
        Option<i64>,
        Vec<NotificationRequest>,
        Option<DatabaseMutationAudit>,
    ),
    Admit(NotificationRequest),
    Claim(AttemptId),
    Finish(NotificationId, AttemptId, DeliveryResult, i64),
    Cleanup(usize),
    EventNotice(
        OperationsEvent,
        Option<i64>,
        SettingsRevision,
        Option<NotificationPhase>,
        Vec<NotificationId>,
        Option<DatabaseMutationAudit>,
    ),
    EventResend(
        EventId,
        i64,
        SettingsRevision,
        Vec<NotificationId>,
        DatabaseMutationAudit,
    ),
}
enum Response {
    Test(NotificationTestReceipt),
    Settings(StoredNotificationSettings),
    Event(StoredOperationsEvent),
    Admission(AdmissionDecision),
    Claim(Option<NotificationClaim>),
    Job(DeliveryJob),
    Cleanup(CleanupResult),
    EventNotice(OperationsEventWriteReceipt),
}
pub struct OperationsRepository;
impl OperationsRepository {
    /// A bounded restart/discovery page and per-key lookup share the absolute
    /// evaluation budget and the runtime's actual backend ownership.
    pub async fn active_page_with_budget(
        database: &DatabaseRuntime,
        after: i64,
        budget: OperationsReadBudget,
    ) -> Result<Vec<OperationsEventHead>> {
        Self::read_active_with_budget(database, None, after, budget).await
    }
    pub async fn active_event_with_budget(
        database: &DatabaseRuntime,
        key: EventKey,
        budget: OperationsReadBudget,
    ) -> Result<Option<OperationsEventHead>> {
        Ok(
            Self::read_active_with_budget(database, Some(key), 0, budget)
                .await?
                .into_iter()
                .next(),
        )
    }
    async fn read_active_with_budget(
        database: &DatabaseRuntime,
        key: Option<EventKey>,
        after: i64,
        budget: OperationsReadBudget,
    ) -> Result<Vec<OperationsEventHead>> {
        let backend = database.backend();
        let remaining = budget.remaining_ms(backend)?;
        let mut caller = budget.caller_guard();
        let owner = budget.owner_guard();
        let work = database.run_domain_error(DatabaseWorkload::Background, move |connection| {
            Box::pin(async move {
                let _owner = owner;
                let lease = super::budget::prepare(connection, &budget).await?;
                let completed = budget.clone();
                let result = db_execute!(connection as conn, no_models, {
                    conn.transaction::<_, OperationsRepositoryError, _>(async move |conn| {
                        if backend == DatabaseBackendKind::Postgres {
                            diesel_async::RunQueryDsl::execute(
                                diesel::sql_query(
                                    "SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY",
                                ),
                                &mut *conn,
                            )
                            .await?;
                        }
                        let mut store = Store {
                            conn,
                            budget: Some((budget, backend)),
                        };
                        match key {
                            Some(key) => Ok(store.active_event(key).await?.into_iter().collect()),
                            None => store.active_page(after).await,
                        }
                    })
                    .await
                });
                super::budget::restore(connection, lease).await?;
                completed.check(backend)?;
                result
            })
        });
        let result = tokio::time::timeout(std::time::Duration::from_millis(remaining), work)
            .await
            .unwrap_or(Err(
                crate::error::PersistenceError::OperationDeadlineExceeded {
                    backend,
                    workload: DatabaseWorkload::Background,
                }
                .into(),
            ));
        if result.is_ok() {
            caller.disarm();
        }
        result
    }
    pub async fn queue_observation_with_budget(
        database: &DatabaseRuntime,
        budget: OperationsReadBudget,
    ) -> Result<NotificationQueueObservation> {
        let backend = database.backend();
        let remaining = budget.remaining_ms(backend)?;
        let mut caller = budget.caller_guard();
        let owner = budget.owner_guard();
        let work = database.run_domain_error(DatabaseWorkload::Background, move |connection| {
            Box::pin(async move {
                let _owner = owner;
                let lease = super::budget::prepare(connection, &budget).await?;
                let completed = budget.clone();
                let result = db_execute!(connection as conn, no_models, {
                    conn.transaction::<_, OperationsRepositoryError, _>(async move |conn| {
                        if backend == DatabaseBackendKind::Postgres {
                            diesel_async::RunQueryDsl::execute(
                                diesel::sql_query(
                                    "SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY",
                                ),
                                &mut *conn,
                            )
                            .await?;
                        }
                        let mut store = Store {
                            conn,
                            budget: Some((budget, backend)),
                        };
                        store.queue_observation().await
                    })
                    .await
                });
                super::budget::restore(connection, lease).await?;
                completed.check(backend)?;
                result
            })
        });
        let result = tokio::time::timeout(std::time::Duration::from_millis(remaining), work)
            .await
            .unwrap_or(Err(
                crate::error::PersistenceError::OperationDeadlineExceeded {
                    backend,
                    workload: DatabaseWorkload::Background,
                }
                .into(),
            ));
        if result.is_ok() {
            caller.disarm();
        }
        result
    }
    pub async fn delivery_due_with_budget(
        database: &DatabaseRuntime,
        now: i64,
        budget: OperationsReadBudget,
    ) -> Result<bool> {
        let backend = database.backend();
        let remaining = budget.remaining_ms(backend)?;
        let mut caller = budget.caller_guard();
        let owner = budget.owner_guard();
        let work = database.run_domain_error(DatabaseWorkload::Background, move |connection| {
            Box::pin(async move {
                let _owner = owner;
                let lease = super::budget::prepare(connection, &budget).await?;
                let completed = budget.clone();
                let result = db_execute!(connection as conn, no_models, {
                    conn.transaction::<_, OperationsRepositoryError, _>(async move |conn| {
                        if backend == DatabaseBackendKind::Postgres {
                            diesel_async::RunQueryDsl::execute(
                                diesel::sql_query(
                                    "SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY",
                                ),
                                &mut *conn,
                            )
                            .await?;
                        }
                        let mut store = Store {
                            conn,
                            budget: Some((budget, backend)),
                        };
                        let row = store.one("SELECT CASE WHEN EXISTS (SELECT 1 FROM operations_notification_outbox WHERE state IN ('PENDING','RETRY_PENDING') AND next_attempt_at<=$1) OR EXISTS (SELECT 1 FROM operations_notification_outbox WHERE state='DISPATCHING' AND lease_until<=$1) THEN '1' ELSE '0' END AS payload,'' AS auxiliary", vec![now.into()]).await?;
                        Ok(row.payload == "1")
                    })
                    .await
                });
                super::budget::restore(connection, lease).await?;
                completed.check(backend)?;
                result
            })
        });
        let result = tokio::time::timeout(std::time::Duration::from_millis(remaining), work)
            .await
            .unwrap_or(Err(
                crate::error::PersistenceError::OperationDeadlineExceeded {
                    backend,
                    workload: DatabaseWorkload::Background,
                }
                .into(),
            ));
        if result.is_ok() {
            caller.disarm();
        }
        result
    }
    pub async fn apply_event_with_notification_budget(
        database: &DatabaseRuntime,
        event: OperationsEvent,
        expected: Option<i64>,
        revision: SettingsRevision,
        phase: Option<NotificationPhase>,
        now: i64,
        budget: OperationsReadBudget,
    ) -> Result<OperationsEventWriteReceipt> {
        let ids = (0..21)
            .map(|_| NotificationId::new(database.id_generator().generate_id()))
            .collect::<std::result::Result<Vec<_>, _>>()?;
        match Self::write_with_budget(
            database,
            DatabaseWorkload::Background,
            Command::EventNotice(event, expected, revision, phase, ids, None),
            now,
            Some(budget),
        )
        .await?
        {
            Response::EventNotice(receipt) => Ok(receipt),
            _ => unreachable!(),
        }
    }
    async fn write(
        database: &DatabaseRuntime,
        workload: DatabaseWorkload,
        command: Command,
        now: i64,
    ) -> Result<Response> {
        Self::write_with_budget(database, workload, command, now, None).await
    }
    async fn write_with_budget(
        database: &DatabaseRuntime,
        workload: DatabaseWorkload,
        command: Command,
        now: i64,
        budget: Option<OperationsReadBudget>,
    ) -> Result<Response> {
        time(now)?;
        let backend = database.backend();
        let remaining = budget
            .as_ref()
            .map(|b| b.remaining_ms(backend))
            .transpose()?;
        let mut caller = budget.as_ref().map(OperationsReadBudget::caller_guard);
        let owner = budget.as_ref().map(OperationsReadBudget::owner_guard);
        let work = database.run_domain_error(workload, move |connection| {
            Box::pin(async move {
                let _owner = owner;
                let lease = if let Some(b) = &budget {
                    Some(super::budget::prepare(connection, b).await?)
                } else {
                    None
                };
                let tx_budget = budget.clone();
                let result = db_execute!(
                    connection as conn,
                    no_models,
                    write_transaction(OperationsRepositoryError),
                    async move |conn| {
                        let mut store = Store {
                            conn,
                            budget: tx_budget.map(|b| (b, backend)),
                        };
                        store.lock().await?;
                        let result = match command {
                            Command::Test(revision, sequence, ids, audit) => Ok(Response::Test(
                                store
                                    .admit_test(revision, sequence, ids, audit, now)
                                    .await?,
                            )),
                            Command::SettingsUpdate(expected, candidate, audit) => {
                                Ok(Response::Settings(
                                    store.update_settings(expected, candidate, audit).await?,
                                ))
                            }
                            Command::ApplyEvent(event, revision, notices, audit) => {
                                Ok(Response::Event(
                                    store
                                        .apply_event(event, revision, notices, audit, now)
                                        .await?,
                                ))
                            }
                            Command::Admit(request) => {
                                Ok(Response::Admission(store.admit(request, now).await?))
                            }
                            Command::Claim(attempt) => {
                                Ok(Response::Claim(store.claim(attempt, now).await?))
                            }
                            Command::Finish(id, attempt, result, jitter) => Ok(Response::Job(
                                store.finish(id, attempt, result, now, jitter).await?,
                            )),
                            Command::Cleanup(limit) => {
                                Ok(Response::Cleanup(store.cleanup(now, limit).await?))
                            }
                            Command::EventNotice(event, expected, revision, phase, ids, audit) => {
                                Ok(Response::EventNotice(
                                    store
                                        .apply_event_notice(
                                            event, expected, revision, phase, ids, audit, now,
                                        )
                                        .await?,
                                ))
                            }
                            Command::EventResend(id, expected, revision, ids, audit) => {
                                Ok(Response::EventNotice(
                                    store
                                        .resend_event(id, expected, revision, ids, audit, now)
                                        .await?,
                                ))
                            }
                        };
                        store.check_budget().await?;
                        result
                    }
                );
                if let Some(lease) = lease {
                    super::budget::restore(connection, lease).await?;
                }
                result
            })
        });
        let result = if let Some(ms) = remaining {
            tokio::time::timeout(std::time::Duration::from_millis(ms), work)
                .await
                .unwrap_or(Err(
                    crate::error::PersistenceError::OperationDeadlineExceeded { backend, workload }
                        .into(),
                ))
        } else {
            work.await
        };
        if result.is_ok() {
            if let Some(caller) = &mut caller {
                caller.disarm();
            }
        }
        result
    }
    pub async fn settings(database: &DatabaseRuntime) -> Result<StoredNotificationSettings> {
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    db_execute!(connection as conn, no_models, {
                        Store {
                            conn: &mut **conn,
                            budget: None,
                        }
                        .settings()
                        .await
                    })
                })
            })
            .await
    }
    pub async fn queue(database: &DatabaseRuntime) -> Result<NotificationQueueState> {
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    db_execute!(connection as conn, no_models, {
                        Store {
                            conn: &mut **conn,
                            budget: None,
                        }
                        .queue()
                        .await
                    })
                })
            })
            .await
    }
    pub async fn event(database: &DatabaseRuntime, id: EventId) -> Result<StoredOperationsEvent> {
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    db_execute!(connection as conn, no_models, {
                        Store {
                            conn: &mut **conn,
                            budget: None,
                        }
                        .event(id)
                        .await
                    })
                })
            })
            .await
    }
    pub async fn event_head(
        database: &DatabaseRuntime,
        id: EventId,
    ) -> Result<OperationsEventHead> {
        let postgres = database.backend() == DatabaseBackendKind::Postgres;
        database
            .run_domain_error(DatabaseWorkload::Background, move |connection| {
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
                            Store { conn, budget: None }.event_head(id).await
                        })
                        .await
                    })
                })
            })
            .await
    }
    pub async fn active_event(
        database: &DatabaseRuntime,
        key: EventKey,
    ) -> Result<Option<OperationsEventHead>> {
        let postgres = database.backend() == DatabaseBackendKind::Postgres;
        database
            .run_domain_error(DatabaseWorkload::Background, move |connection| {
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
                            Store { conn, budget: None }.active_event(key).await
                        })
                        .await
                    })
                })
            })
            .await
    }
    pub async fn apply_event_with_notification(
        database: &DatabaseRuntime,
        event: OperationsEvent,
        expected: Option<i64>,
        revision: SettingsRevision,
        phase: Option<NotificationPhase>,
        audit: Option<DatabaseMutationAudit>,
        now: i64,
    ) -> Result<OperationsEventWriteReceipt> {
        let ids = (0..21)
            .map(|_| NotificationId::new(database.id_generator().generate_id()))
            .collect::<std::result::Result<Vec<_>, _>>()?;
        match Self::write(
            database,
            DatabaseWorkload::Background,
            Command::EventNotice(event, expected, revision, phase, ids, audit),
            now,
        )
        .await?
        {
            Response::EventNotice(receipt) => Ok(receipt),
            _ => unreachable!(),
        }
    }
    pub async fn resend_event(
        database: &DatabaseRuntime,
        id: EventId,
        expected: i64,
        revision: SettingsRevision,
        audit: DatabaseMutationAudit,
        now: i64,
    ) -> Result<OperationsEventWriteReceipt> {
        let ids = (0..21)
            .map(|_| NotificationId::new(database.id_generator().generate_id()))
            .collect::<std::result::Result<Vec<_>, _>>()?;
        match Self::write(
            database,
            DatabaseWorkload::Background,
            Command::EventResend(id, expected, revision, ids, audit),
            now,
        )
        .await?
        {
            Response::EventNotice(receipt) => Ok(receipt),
            _ => unreachable!(),
        }
    }
    pub async fn job(database: &DatabaseRuntime, id: NotificationId) -> Result<DeliveryJob> {
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    db_execute!(connection as conn, no_models, {
                        Store {
                            conn: &mut **conn,
                            budget: None,
                        }
                        .job(id)
                        .await
                    })
                })
            })
            .await
    }
    pub async fn update_settings(
        database: &DatabaseRuntime,
        expected: SettingsRevision,
        candidate: StoredNotificationSettings,
        audit: DatabaseMutationAudit,
    ) -> Result<StoredNotificationSettings> {
        let now = candidate.updated_at_ms;
        match Self::write(
            database,
            DatabaseWorkload::Foreground,
            Command::SettingsUpdate(expected, candidate, audit),
            now,
        )
        .await?
        {
            Response::Settings(v) => Ok(v),
            _ => unreachable!(),
        }
    }
    pub async fn apply_event(
        database: &DatabaseRuntime,
        event: OperationsEvent,
        expected: Option<i64>,
        notices: Vec<NotificationRequest>,
        audit: Option<DatabaseMutationAudit>,
        now: i64,
    ) -> Result<StoredOperationsEvent> {
        match Self::write(
            database,
            DatabaseWorkload::Background,
            Command::ApplyEvent(event, expected, notices, audit),
            now,
        )
        .await?
        {
            Response::Event(v) => Ok(v),
            _ => unreachable!(),
        }
    }
    pub async fn admit(
        database: &DatabaseRuntime,
        request: NotificationRequest,
        now: i64,
    ) -> Result<AdmissionDecision> {
        match Self::write(
            database,
            DatabaseWorkload::Background,
            Command::Admit(request),
            now,
        )
        .await?
        {
            Response::Admission(v) => Ok(v),
            _ => unreachable!(),
        }
    }
    pub async fn claim(
        database: &DatabaseRuntime,
        attempt: AttemptId,
        now: i64,
    ) -> Result<Option<NotificationClaim>> {
        match Self::write(
            database,
            DatabaseWorkload::Background,
            Command::Claim(attempt),
            now,
        )
        .await?
        {
            Response::Claim(v) => Ok(v),
            _ => unreachable!(),
        }
    }
    pub async fn finish(
        database: &DatabaseRuntime,
        id: NotificationId,
        attempt: AttemptId,
        outcome: DeliveryOutcome,
        now: i64,
        jitter: i64,
        retry_after: Option<i64>,
    ) -> Result<DeliveryJob> {
        match Self::write(
            database,
            DatabaseWorkload::Background,
            Command::Finish(
                id,
                attempt,
                DeliveryResult {
                    retry_after_ms: retry_after,
                    ..DeliveryResult::outcome_only(outcome)
                },
                jitter,
            ),
            now,
        )
        .await?
        {
            Response::Job(v) => Ok(v),
            _ => unreachable!(),
        }
    }
    pub async fn claim_with_budget(
        database: &DatabaseRuntime,
        attempt: AttemptId,
        now: i64,
        budget: OperationsReadBudget,
    ) -> Result<Option<NotificationClaim>> {
        match Self::write_with_budget(
            database,
            DatabaseWorkload::Background,
            Command::Claim(attempt),
            now,
            Some(budget),
        )
        .await?
        {
            Response::Claim(value) => Ok(value),
            _ => unreachable!(),
        }
    }
    pub async fn finish_result_with_budget(
        database: &DatabaseRuntime,
        id: NotificationId,
        attempt: AttemptId,
        result: DeliveryResult,
        now: i64,
        jitter: i64,
        budget: OperationsReadBudget,
    ) -> Result<DeliveryJob> {
        match Self::write_with_budget(
            database,
            DatabaseWorkload::Background,
            Command::Finish(id, attempt, result, jitter),
            now,
            Some(budget),
        )
        .await?
        {
            Response::Job(value) => Ok(value),
            _ => unreachable!(),
        }
    }
    /// At most the five recorded attempts for one known notification.
    pub async fn attempts(
        database: &DatabaseRuntime,
        id: NotificationId,
    ) -> Result<Vec<StoredNotificationAttempt>> {
        database.run_domain_error(DatabaseWorkload::Background, move |connection| {
            Box::pin(async move {
                db_execute!(connection as conn, no_models, {
                    let mut store = Store { conn, budget: None };
                    let job = store.job(id).await?;
                    let rows = store.rows("SELECT CAST(id AS TEXT)||':'||CAST(attempt_number AS TEXT)||':'||CAST(started_at AS TEXT)||':'||COALESCE(CAST(finished_at AS TEXT),'') AS auxiliary,COALESCE(result_payload,'') AS payload FROM operations_notification_attempt WHERE notification_id=$1 ORDER BY attempt_number LIMIT 5", vec![id.get().into()]).await?;
                    rows.into_iter().map(|row| {
                        let parts: Vec<_> = row.auxiliary.split(':').collect();
                        if parts.len() != 4 { return Err(OperationsRepositoryError::InvalidStored); }
                        let number = |index: usize| parts[index].parse::<i64>().map_err(|_| OperationsRepositoryError::InvalidStored);
                        let result: Option<DeliveryResult> = if row.payload.is_empty() { None } else { Some(decode(&row.payload)?) };
                        if let Some(result) = &result { result.validate(&job.key().destination)?; }
                        Ok(StoredNotificationAttempt { id: AttemptId::new(number(0)?)?, notification_id: id, attempt_number: u8::try_from(number(1)?).map_err(|_| OperationsRepositoryError::InvalidStored)?, started_at_ms: number(2)?, finished_at_ms: if parts[3].is_empty() { None } else { Some(number(3)?) }, result })
                    }).collect()
                })
            })
        }).await
    }
    pub async fn cleanup(
        database: &DatabaseRuntime,
        now: i64,
        limit: usize,
    ) -> Result<CleanupResult> {
        Self::cleanup_with_optional_budget(database, now, limit, None).await
    }
    /// Independent bounded background step, retaining actual backend ownership
    /// through rollback and session timeout restoration after caller cancellation.
    pub async fn cleanup_with_budget(
        database: &DatabaseRuntime,
        now: i64,
        limit: usize,
        budget: OperationsReadBudget,
    ) -> Result<CleanupResult> {
        Self::cleanup_with_optional_budget(database, now, limit, Some(budget)).await
    }
    async fn cleanup_with_optional_budget(
        database: &DatabaseRuntime,
        now: i64,
        limit: usize,
        budget: Option<OperationsReadBudget>,
    ) -> Result<CleanupResult> {
        match Self::write_with_budget(
            database,
            DatabaseWorkload::Background,
            Command::Cleanup(limit),
            now,
            budget,
        )
        .await?
        {
            Response::Cleanup(v) => Ok(v),
            _ => unreachable!(),
        }
    }
}
