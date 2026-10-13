//! Untrusted browser measurements. Closed fields never become SERVER evidence.
use super::*;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub(crate) const CLIENT_BODY_BYTES: usize = 32 * 1024;
const MAX_BATCH: usize = 20;
const MAX_SESSIONS: usize = 1024;
const MAX_BATCHES_PER_MINUTE: u32 = 24;
const MAX_DURATION_US: u64 = 3_600_000_000;

#[derive(Clone, Copy, Debug, Serialize)]
pub(crate) struct ClientSettings {
    pub enabled: bool,
    pub slow_request_ms: u64,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum ClientKind {
    Http,
    Page,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ClientEvent {
    kind: ClientKind,
    operation: Operation,
    correlation_id: Uuid,
    parent_id: Option<Uuid>,
    server_correlation_id: Option<Uuid>,
    outcome: Outcome,
    duration_us: u64,
    stages: Vec<StageTiming>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ClientBatch {
    events: Vec<ClientEvent>,
    dropped: u64,
    #[serde(default)]
    dropped_unconfirmed: bool,
    #[serde(default)]
    dropped_saturated: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum ClientAdmissionError {
    Invalid,
    Busy,
}

#[derive(Serialize)]
pub(crate) struct ClientReceipt {
    enabled: bool,
    accepted: usize,
    dropped: usize,
    reported_loss_accepted: bool,
}

#[derive(Default)]
pub(super) struct ClientAdmission {
    windows: BTreeMap<i64, (Instant, u32)>,
}
impl ClientAdmission {
    fn admit(&mut self, session: i64, now: Instant) -> Result<(), ClientAdmissionError> {
        self.windows
            .retain(|_, (at, _)| now.duration_since(*at) < Duration::from_secs(60));
        if !self.windows.contains_key(&session) && self.windows.len() == MAX_SESSIONS {
            return Err(ClientAdmissionError::Busy);
        }
        let (_, count) = self.windows.entry(session).or_insert((now, 0));
        if *count >= MAX_BATCHES_PER_MINUTE {
            return Err(ClientAdmissionError::Busy);
        }
        *count += 1;
        Ok(())
    }
}

impl ClientBatch {
    fn validate(&self) -> Result<(), ClientAdmissionError> {
        if self.events.len() > MAX_BATCH
            || self.dropped > 1_000_000
            || (self.events.is_empty() && self.dropped == 0)
        {
            return Err(ClientAdmissionError::Invalid);
        }
        for event in &self.events {
            if !matches!(
                event.operation,
                Operation::ManagementStatistics
                    | Operation::Dashboard
                    | Operation::ProviderRuntime
                    | Operation::SelfHome
                    | Operation::SelfStatistics
                    | Operation::SelfCredit
                    | Operation::Records
                    | Operation::CostAnalysis
            ) || event.duration_us > MAX_DURATION_US
                || event.stages.len() > 3
                || event.stages.iter().any(|stage| {
                    !matches!(
                        stage.stage,
                        Stage::Http | Stage::DataProcessing | Stage::DomUpdate
                    ) || stage.count != 1
                        || stage.duration_us > MAX_DURATION_US
                })
            {
                return Err(ClientAdmissionError::Invalid);
            }
            for (index, timing) in event.stages.iter().enumerate() {
                if event.stages[..index]
                    .iter()
                    .any(|prior| prior.stage == timing.stage)
                {
                    return Err(ClientAdmissionError::Invalid);
                }
            }
            match event.kind {
                ClientKind::Http if event.stages.iter().any(|stage| stage.stage != Stage::Http) => {
                    return Err(ClientAdmissionError::Invalid);
                }
                ClientKind::Page if event.stages.iter().any(|stage| stage.stage == Stage::Http) => {
                    return Err(ClientAdmissionError::Invalid);
                }
                _ => {}
            }
        }
        Ok(())
    }
}

impl PerformanceLog {
    pub(crate) fn client_settings(&self) -> ClientSettings {
        ClientSettings {
            enabled: self.config.enabled,
            slow_request_ms: self.config.slow_request_ms,
        }
    }

    pub(crate) fn ingest_client(
        &self,
        user_id: i64,
        session_id: i64,
        batch: ClientBatch,
    ) -> Result<ClientReceipt, ClientAdmissionError> {
        batch.validate()?;
        let requested = batch.events.len();
        if !self.config.enabled {
            return Ok(ClientReceipt {
                enabled: false,
                accepted: 0,
                dropped: requested,
                reported_loss_accepted: false,
            });
        }
        self.client_admission
            .lock()
            .unwrap()
            .admit(session_id, Instant::now())?;
        let mut accepted = 0;
        for item in batch.events {
            let mut event =
                PerformanceEvent::summary(item.operation, item.duration_us, item.outcome);
            event.source = EventSource::Client;
            event.kind = match item.kind {
                ClientKind::Http => EventKind::Request,
                ClientKind::Page => EventKind::Page,
            };
            event.correlation_id = Some(item.correlation_id);
            event.parent_id = item.parent_id;
            event.server_correlation_id = item.server_correlation_id;
            event.user_id = Some(user_id);
            event.stages = item.stages;
            accepted += usize::from(self.record(event));
        }
        let mut reported_loss_accepted = true;
        if batch.dropped > 0 {
            let mut event = PerformanceEvent::summary(Operation::Collector, 0, Outcome::Success);
            event.source = EventSource::Client;
            event.kind = EventKind::Loss;
            event.user_id = Some(user_id);
            event.reported_client_loss = Some(batch.dropped);
            event.reported_client_loss_unconfirmed = batch.dropped_unconfirmed;
            event.reported_client_loss_saturated = batch.dropped_saturated;
            reported_loss_accepted = self.record(event);
        }
        Ok(ClientReceipt {
            enabled: true,
            accepted,
            dropped: requested - accepted,
            reported_loss_accepted,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn session_windows_have_finite_capacity_and_expire_without_user_crossover() {
        let mut limiter = ClientAdmission::default();
        let at = Instant::now();
        for _ in 0..MAX_BATCHES_PER_MINUTE {
            limiter.admit(1, at).unwrap();
        }
        assert_eq!(limiter.admit(1, at), Err(ClientAdmissionError::Busy));
        for id in 2..=MAX_SESSIONS as i64 {
            limiter.admit(id, at).unwrap();
        }
        assert_eq!(limiter.admit(1025, at), Err(ClientAdmissionError::Busy));
        limiter.admit(1, at + Duration::from_secs(60)).unwrap();
        assert_eq!(limiter.windows.len(), 1);
    }
    #[test]
    fn browser_fields_cannot_claim_sql_server_operations_or_free_text() {
        let base = serde_json::json!({"events":[{"kind":"HTTP","operation":"SELF_STATISTICS",
            "correlation_id":Uuid::new_v4(),"outcome":"SUCCESS","duration_us":1,"stages":[]}],"dropped":0});
        let valid: ClientBatch = serde_json::from_value(base.clone()).unwrap();
        valid.validate().unwrap();
        for field in [
            "user_id",
            "source",
            "url",
            "sql",
            "body",
            "error",
            "filter_text",
        ] {
            let mut raw = base.clone();
            raw["events"][0][field] = serde_json::json!("PRIVATE_CANARY");
            assert!(serde_json::from_value::<ClientBatch>(raw).is_err());
        }
        let mut raw = base.clone();
        raw["events"][0]["operation"] = serde_json::json!("TERMINAL_PERSISTENCE");
        assert_eq!(
            serde_json::from_value::<ClientBatch>(raw)
                .unwrap()
                .validate(),
            Err(ClientAdmissionError::Invalid)
        );
        let mut raw = base.clone();
        raw["events"][0]["stages"] = serde_json::json!([{"stage":"SQL","count":1,"duration_us":1}]);
        assert_eq!(
            serde_json::from_value::<ClientBatch>(raw)
                .unwrap()
                .validate(),
            Err(ClientAdmissionError::Invalid)
        );
        let mut raw = base.clone();
        raw["events"] = serde_json::json!(vec![base["events"][0].clone(); 21]);
        assert_eq!(
            serde_json::from_value::<ClientBatch>(raw)
                .unwrap()
                .validate(),
            Err(ClientAdmissionError::Invalid)
        );
    }

    #[tokio::test]
    async fn disabled_browser_collection_has_no_window_or_file_side_effects() {
        use crate::service::bootstrap::TestAppStateBuilder;
        use cyder_database::TestDatabase;
        let app = TestAppStateBuilder::new(
            TestDatabase::new_sqlite_default("disabled-client-performance.sqlite").await,
        )
        .performance_log_config(crate::config::PerformanceLogConfig {
            enabled: false,
            ..Default::default()
        })
        .build()
        .await;
        let batch: ClientBatch = serde_json::from_value(serde_json::json!({"events":[{
            "kind":"HTTP","operation":"SELF_HOME","correlation_id":Uuid::new_v4(),
            "outcome":"SUCCESS","duration_us":10,"stages":[]}],"dropped":0}))
        .unwrap();
        let receipt = app.performance_log().ingest_client(1, 1, batch).unwrap();
        assert!(!receipt.enabled);
        assert_eq!(receipt.accepted, 0);
        assert!(
            app.performance_log()
                .client_admission
                .lock()
                .unwrap()
                .windows
                .is_empty()
        );
        assert!(!app.performance_log().root().exists());
        app.shutdown_persistence().await;
    }
}
