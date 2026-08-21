use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

use chrono::Utc;
use thiserror::Error;
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

use super::{
    ArtifactObjectStateV3, ArtifactReconcileTick, ArtifactWriter,
    local::{
        LocalArtifactFileError, LocalArtifactReadOpenError, LocalArtifactRoot,
        LocalArtifactScanCursor, LocalArtifactScanError, LocalArtifactScannedEntry,
        LocalFinalObjectKeyV1,
    },
};
use crate::{
    config::RequestArtifactConfig,
    database::{
        request_artifact::ArtifactLifecycleCursor, request_record::RequestRecordRepository,
        runtime::DatabaseRuntime,
    },
};

pub(crate) struct ArtifactReconciler {
    database: Arc<DatabaseRuntime>,
    writer: Arc<ArtifactWriter>,
    root: Arc<LocalArtifactRoot>,
    staging_cursor: Arc<Mutex<LocalArtifactScanCursor>>,
    final_cursor: Arc<Mutex<LocalArtifactScanCursor>>,
    database_cursor: Mutex<DatabaseCursorState>,
    batch_size: usize,
    orphan_grace_millis: i64,
    interval: Duration,
    cancellation: CancellationToken,
    worker: Mutex<Option<JoinHandle<()>>>,
    #[cfg(test)]
    tick_notify: tokio::sync::Notify,
}

impl ArtifactReconciler {
    pub(crate) fn new(
        database: Arc<DatabaseRuntime>,
        writer: Arc<ArtifactWriter>,
        root: Arc<LocalArtifactRoot>,
        config: &RequestArtifactConfig,
    ) -> Result<Self, ArtifactReconcilerError> {
        let orphan_grace_millis = i64::try_from(config.orphan_grace().as_millis())
            .map_err(|_| ArtifactReconcilerError::DurationOverflow)?;
        Ok(Self {
            database,
            writer,
            staging_cursor: Arc::new(Mutex::new(root.staging_scan_cursor()?)),
            final_cursor: Arc::new(Mutex::new(root.final_scan_cursor()?)),
            root,
            database_cursor: Mutex::new(DatabaseCursorState::default()),
            batch_size: config.reconcile_batch_size,
            orphan_grace_millis,
            interval: config.reconcile_interval(),
            cancellation: CancellationToken::new(),
            worker: Mutex::new(None),
            #[cfg(test)]
            tick_notify: tokio::sync::Notify::new(),
        })
    }

    pub(crate) fn start(self: &Arc<Self>) {
        let mut worker = self
            .worker
            .lock()
            .expect("Artifact Reconciler worker mutex poisoned");
        if worker.is_some() {
            return;
        }
        let reconciler = Arc::clone(self);
        *worker = Some(tokio::spawn(async move {
            reconciler.tick(now_millis()).await;
            let mut interval = tokio::time::interval_at(
                tokio::time::Instant::now() + reconciler.interval,
                reconciler.interval,
            );
            loop {
                tokio::select! {
                    biased;
                    () = reconciler.cancellation.cancelled() => break,
                    _ = interval.tick() => {
                        reconciler.tick(now_millis()).await;
                    },
                }
            }
        }));
    }

    pub(crate) async fn shutdown(&self) {
        self.cancellation.cancel();
        let worker = self
            .worker
            .lock()
            .expect("Artifact Reconciler worker mutex poisoned")
            .take();
        if let Some(worker) = worker {
            let _ = worker.await;
        }
    }

    pub(crate) async fn tick(&self, ran_at: i64) -> ArtifactReconcileTick {
        let mut tick = ArtifactReconcileTick {
            ran_at,
            ..ArtifactReconcileTick::default()
        };
        self.writer.probe_and_recover().await;
        self.reconcile_staging(ran_at, &mut tick).await;
        self.reconcile_final_orphans(ran_at, &mut tick).await;
        self.reconcile_present_rows(&mut tick).await;
        if tick.errors > 0 {
            self.writer.mark_observation_degraded();
            crate::warn_event!(
                "artifact.reconcile_tick_degraded",
                examined = tick.examined,
                deleted = tick.deleted,
                missing = tick.missing,
                corrupt = tick.corrupt,
                errors = tick.errors,
            );
        } else if tick.deleted > 0 || tick.missing > 0 || tick.corrupt > 0 {
            crate::debug_event!(
                "artifact.reconcile_tick_completed",
                examined = tick.examined,
                deleted = tick.deleted,
                missing = tick.missing,
                corrupt = tick.corrupt,
            );
        }
        tick.cursor_generation = self.cursor_generation();
        self.writer.record_reconcile_tick(tick);
        #[cfg(test)]
        self.tick_notify.notify_one();
        tick
    }

    #[cfg(test)]
    async fn wait_for_passes(&self, expected: u64) {
        while self.writer.runtime_snapshot().reconcile_passes < expected {
            self.tick_notify.notified().await;
        }
    }

    async fn reconcile_staging(&self, ran_at: i64, tick: &mut ArtifactReconcileTick) {
        let Some(permit) = self.writer.acquire_blocking_permit().await else {
            tick.errors = tick.errors.saturating_add(1);
            return;
        };
        let cursor = Arc::clone(&self.staging_cursor);
        let root = Arc::clone(&self.root);
        let writer = Arc::clone(&self.writer);
        let batch_size = self.batch_size;
        let grace = self.orphan_grace_millis;
        let result = tokio::task::spawn_blocking(move || {
            let _permit = permit;
            let mut cursor = cursor
                .lock()
                .map_err(|_| ArtifactReconcilerError::CursorPoisoned)?;
            let batch = root.scan_batch(&mut cursor, batch_size)?;
            let mut deleted = 0_u64;
            let mut errors = batch.unknown as u64;
            for entry in batch.entries {
                if let LocalArtifactScannedEntry::Staging {
                    key,
                    modified_at_millis,
                } = entry
                    && is_stale(ran_at, modified_at_millis, grace)
                    && !writer.owns_artifact(key.request_id(), key.artifact_kind())
                {
                    match root.remove_staging(&key) {
                        Ok(()) => deleted = deleted.saturating_add(1),
                        Err(_) => errors = errors.saturating_add(1),
                    }
                }
            }
            Ok::<_, ArtifactReconcilerError>((batch.examined as u64, deleted, errors))
        })
        .await;
        match result {
            Ok(Ok((examined, deleted, errors))) => {
                tick.examined = tick.examined.saturating_add(examined);
                tick.deleted = tick.deleted.saturating_add(deleted);
                tick.errors = tick.errors.saturating_add(errors);
            }
            _ => tick.errors = tick.errors.saturating_add(1),
        }
    }

    async fn reconcile_final_orphans(&self, ran_at: i64, tick: &mut ArtifactReconcileTick) {
        let Some(permit) = self.writer.acquire_blocking_permit().await else {
            tick.errors = tick.errors.saturating_add(1);
            return;
        };
        let cursor = Arc::clone(&self.final_cursor);
        let root = Arc::clone(&self.root);
        let batch_size = self.batch_size;
        let grace = self.orphan_grace_millis;
        let scanned = tokio::task::spawn_blocking(move || {
            let _permit = permit;
            let mut cursor = cursor
                .lock()
                .map_err(|_| ArtifactReconcilerError::CursorPoisoned)?;
            let batch = root.scan_batch(&mut cursor, batch_size)?;
            let candidates = batch
                .entries
                .into_iter()
                .filter_map(|entry| match entry {
                    LocalArtifactScannedEntry::Final {
                        key,
                        modified_at_millis,
                    } if is_stale(ran_at, modified_at_millis, grace) => Some(key),
                    _ => None,
                })
                .collect::<Vec<_>>();
            Ok::<_, ArtifactReconcilerError>((
                batch.examined as u64,
                batch.unknown as u64,
                candidates,
            ))
        })
        .await;
        let Ok(Ok((examined, errors, candidates))) = scanned else {
            tick.errors = tick.errors.saturating_add(1);
            return;
        };
        tick.examined = tick.examined.saturating_add(examined);
        tick.errors = tick.errors.saturating_add(errors);

        for key in candidates {
            if self
                .writer
                .owns_artifact(key.request_id(), key.artifact_kind())
            {
                continue;
            }
            let exists = RequestRecordRepository::final_artifact_reference_exists(
                &self.database,
                key.request_id(),
                key.artifact_kind(),
            )
            .await;
            match exists {
                Ok(true) => continue,
                Err(_) => {
                    tick.errors = tick.errors.saturating_add(1);
                    continue;
                }
                Ok(false) => {}
            }
            let Some(permit) = self.writer.acquire_blocking_permit().await else {
                tick.errors = tick.errors.saturating_add(1);
                continue;
            };
            let root = Arc::clone(&self.root);
            match tokio::task::spawn_blocking(move || {
                let _permit = permit;
                root.remove_final(&key)
            })
            .await
            {
                Ok(Ok(())) => tick.deleted = tick.deleted.saturating_add(1),
                Ok(Err(LocalArtifactFileError::NotFound)) => {}
                _ => tick.errors = tick.errors.saturating_add(1),
            }
        }
    }

    async fn reconcile_present_rows(&self, tick: &mut ArtifactReconcileTick) {
        let cursor = self
            .database_cursor
            .lock()
            .expect("Artifact database cursor mutex poisoned")
            .cursor
            .clone();
        let rows = match RequestRecordRepository::list_present_artifacts(
            &self.database,
            cursor,
            self.batch_size,
        )
        .await
        {
            Ok(rows) => rows,
            Err(_) => {
                tick.errors = tick.errors.saturating_add(1);
                return;
            }
        };
        tick.examined = tick.examined.saturating_add(rows.len() as u64);
        {
            let mut cursor = self
                .database_cursor
                .lock()
                .expect("Artifact database cursor mutex poisoned");
            if rows.len() < self.batch_size {
                cursor.cursor = None;
                cursor.generation = cursor.generation.saturating_add(1);
            } else if let Some(last) = rows.last() {
                cursor.cursor = Some(ArtifactLifecycleCursor {
                    request_record_id: last.artifact.request_record_id,
                    artifact_kind: last.artifact.initial_manifest.artifact_kind(),
                });
            }
        }

        for row in rows {
            let manifest = &row.artifact.initial_manifest;
            let Some(stored_size) = manifest
                .stored_size_bytes()
                .and_then(|value| u64::try_from(value).ok())
            else {
                tick.errors = tick.errors.saturating_add(1);
                continue;
            };
            let Some(object_key) = manifest.object_key() else {
                tick.errors = tick.errors.saturating_add(1);
                continue;
            };
            let Ok(final_key) = LocalFinalObjectKeyV1::parse_for_request(
                row.request_id.clone(),
                manifest.artifact_kind(),
                object_key.as_str(),
            ) else {
                tick.errors = tick.errors.saturating_add(1);
                continue;
            };
            let Some(permit) = self.writer.acquire_blocking_permit().await else {
                tick.errors = tick.errors.saturating_add(1);
                continue;
            };
            let root = Arc::clone(&self.root);
            let presence = tokio::task::spawn_blocking(move || {
                let _permit = permit;
                root.open_object_for_read(&final_key, stored_size)
                    .map(|opened| drop(opened))
            })
            .await;
            let transition = match presence {
                Ok(Ok(())) => continue,
                Ok(Err(LocalArtifactReadOpenError::NotFound)) => {
                    Some((ArtifactObjectStateV3::Missing, ReconcileTransition::Missing))
                }
                Ok(Err(
                    LocalArtifactReadOpenError::SizeMismatch
                    | LocalArtifactReadOpenError::SizeInvalid,
                )) => Some((ArtifactObjectStateV3::Corrupt, ReconcileTransition::Corrupt)),
                _ => {
                    tick.errors = tick.errors.saturating_add(1);
                    self.writer.mark_storage_degraded();
                    None
                }
            };
            let Some((next_state, transition)) = transition else {
                continue;
            };
            match RequestRecordRepository::transition_artifact_state(
                &self.database,
                &row.request_id,
                manifest.artifact_kind(),
                ArtifactObjectStateV3::Present,
                next_state,
                tick.ran_at,
            )
            .await
            {
                Ok(true) => match transition {
                    ReconcileTransition::Missing => tick.missing = tick.missing.saturating_add(1),
                    ReconcileTransition::Corrupt => tick.corrupt = tick.corrupt.saturating_add(1),
                },
                Ok(false) => {}
                Err(_) => tick.errors = tick.errors.saturating_add(1),
            }
        }
    }

    fn cursor_generation(&self) -> u64 {
        let staging = self
            .staging_cursor
            .lock()
            .expect("Artifact staging cursor mutex poisoned")
            .generation;
        let final_generation = self
            .final_cursor
            .lock()
            .expect("Artifact final cursor mutex poisoned")
            .generation;
        let database = self
            .database_cursor
            .lock()
            .expect("Artifact database cursor mutex poisoned")
            .generation;
        staging.max(final_generation).max(database)
    }
}

#[derive(Default)]
struct DatabaseCursorState {
    cursor: Option<ArtifactLifecycleCursor>,
    generation: u64,
}

enum ReconcileTransition {
    Missing,
    Corrupt,
}

fn is_stale(now: i64, modified_at: i64, grace: i64) -> bool {
    now.checked_sub(modified_at).is_some_and(|age| age > grace)
}

fn now_millis() -> i64 {
    Utc::now().timestamp_millis()
}

#[derive(Debug, Error)]
pub(crate) enum ArtifactReconcilerError {
    #[error("Artifact reconcile duration cannot be represented")]
    DurationOverflow,
    #[error("Artifact reconcile cursor lock is unavailable")]
    CursorPoisoned,
    #[error(transparent)]
    Scan(#[from] LocalArtifactScanError),
}

#[cfg(test)]
mod tests {
    use std::{fs, os::fd::AsFd, sync::Arc, time::UNIX_EPOCH};

    use bytes::Bytes;
    use rustix::io::write;

    use super::*;
    use crate::{
        database::{TestDatabase, request_record::models_list_record_fixture},
        service::{
            artifact::{
                ArtifactCaptureOutcomeV3, ArtifactCaptureRequestV3, ArtifactContentEncodingV3,
                ArtifactContentTypeV3, ArtifactKindV3, ArtifactPartialReasonV3,
                ArtifactStreamCaptureRequestV3, ArtifactStreamFinalOutcomeV3,
                local::{ArtifactStagingNonceV1, LocalArtifactRootPolicy, LocalStagingKeyV1},
            },
            request_evidence::{EvidenceEnvelopeV6, RequestRecordId},
        },
    };

    struct ReconcilerFixture {
        _temp: tempfile::TempDir,
        root_path: std::path::PathBuf,
        root: Arc<LocalArtifactRoot>,
        database: TestDatabase,
        writer: Arc<ArtifactWriter>,
        reconciler: Arc<ArtifactReconciler>,
    }

    fn config() -> RequestArtifactConfig {
        RequestArtifactConfig {
            min_free_bytes: 1,
            min_free_percent: 1,
            worker_concurrency: 2,
            reconcile_interval_seconds: 300,
            reconcile_batch_size: 128,
            orphan_grace_seconds: 3_600,
            ..RequestArtifactConfig::default()
        }
    }

    async fn fixture(name: &str) -> ReconcilerFixture {
        let database = TestDatabase::new_sqlite_default(name).await;
        let temp = tempfile::tempdir().unwrap();
        let root_path = temp.path().join("artifacts");
        let root = Arc::new(
            LocalArtifactRoot::bootstrap(&LocalArtifactRootPolicy::new(
                root_path.clone(),
                temp.path().join("data"),
                temp.path().join("config"),
                temp.path().join("db"),
                temp.path().join("repo"),
                None,
            ))
            .unwrap(),
        );
        let writer = Arc::new(ArtifactWriter::start(Arc::clone(&root), config()).await);
        let reconciler = Arc::new(
            ArtifactReconciler::new(
                database.runtime(),
                Arc::clone(&writer),
                Arc::clone(&root),
                &config(),
            )
            .unwrap(),
        );
        ReconcilerFixture {
            _temp: temp,
            root_path,
            root,
            database,
            writer,
            reconciler,
        }
    }

    async fn capture(
        fixture: &ReconcilerFixture,
        request_id: &str,
    ) -> super::super::ArtifactInitialManifestV3 {
        fixture
            .writer
            .capture(
                ArtifactCaptureRequestV3::try_new(
                    request_id,
                    ArtifactKindV3::DownstreamRequest,
                    ArtifactContentTypeV3::Json,
                    ArtifactContentEncodingV3::Identity,
                    Bytes::from_static(b"artifact reconcile body"),
                    1_700_000_000_030,
                )
                .unwrap(),
            )
            .resolve()
            .await
            .unwrap()
    }

    async fn persist(
        fixture: &ReconcilerFixture,
        request_id_value: &str,
        manifest: super::super::ArtifactInitialManifestV3,
    ) {
        let request_id = RequestRecordId::parse(request_id_value).unwrap();
        let record = models_list_record_fixture(request_id_value, 1_700_000_000_000);
        let envelope =
            EvidenceEnvelopeV6::try_new(request_id, record, Vec::new(), vec![manifest]).unwrap();
        RequestRecordRepository::persist_envelope(fixture.database.runtime().as_ref(), &envelope)
            .await
            .unwrap();
    }

    fn object_path(
        fixture: &ReconcilerFixture,
        manifest: &super::super::ArtifactInitialManifestV3,
    ) -> std::path::PathBuf {
        fixture
            .root_path
            .join(manifest.object_key().unwrap().as_str())
    }

    async fn persisted(
        fixture: &ReconcilerFixture,
        request_id: &str,
    ) -> crate::database::request_artifact::PersistedRequestArtifactV3 {
        RequestRecordRepository::get_artifact_by_request_and_kind(
            fixture.database.runtime().as_ref(),
            &RequestRecordId::parse(request_id).unwrap(),
            ArtifactKindV3::DownstreamRequest,
        )
        .await
        .unwrap()
        .unwrap()
    }

    #[tokio::test]
    async fn staging_grace_is_strict_and_unknown_content_is_preserved_and_degraded() {
        let fixture = fixture("artifact-reconcile-staging.sqlite").await;
        let staging_key = LocalStagingKeyV1::for_request(
            RequestRecordId::parse("1f1cc9e5-12f7-45eb-a020-71a0b742fef1").unwrap(),
            ArtifactKindV3::DownstreamRequest,
            ArtifactStagingNonceV1::from_bytes([0x22; 16]),
        );
        let file = fixture.root.create_staging_new(&staging_key).unwrap();
        write(file.into_fd().as_fd(), b"stale").unwrap();
        let path = fixture.root_path.join(staging_key.relative_key());
        let modified_at = i64::try_from(
            fs::metadata(&path)
                .unwrap()
                .modified()
                .unwrap()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_millis(),
        )
        .unwrap();
        let unknown = fixture.root_path.join("staging/v1/operator-note");
        fs::write(&unknown, b"preserve").unwrap();

        let boundary = fixture.reconciler.tick(modified_at + 3_600_000).await;
        assert!(path.exists(), "exact grace boundary is not stale");
        assert!(unknown.exists());
        assert!(boundary.errors >= 1);

        let expired = fixture.reconciler.tick(modified_at + 3_600_001).await;
        assert!(!path.exists());
        assert!(unknown.exists());
        assert_eq!(expired.deleted, 1);
        let snapshot = fixture.writer.runtime_snapshot();
        assert_eq!(snapshot.reconcile_passes, 2);
        assert!(snapshot.reconcile_errors >= 2);
        assert_eq!(
            snapshot.lifecycle,
            super::super::ArtifactRuntimeLifecycle::Degraded
        );
        fixture.writer.close_and_drain().await;
    }

    #[tokio::test]
    async fn active_stream_ownership_prevents_stale_staging_reconciliation() {
        let fixture = fixture("artifact-reconcile-active-stream.sqlite").await;
        let request_id = "9f1cc9e5-12f7-45eb-a020-71a0b742fef9";
        let (session, handle) = fixture
            .writer
            .start_stream(
                ArtifactStreamCaptureRequestV3::try_new(
                    request_id,
                    ArtifactKindV3::UpstreamResponse,
                    ArtifactContentTypeV3::Text,
                    ArtifactContentEncodingV3::Identity,
                    1_700_000_000_030,
                )
                .unwrap(),
            )
            .into_parts();
        let staging_parent = fixture.root_path.join("staging/v1").join(request_id);
        let staging_path = loop {
            if let Ok(mut entries) = fs::read_dir(&staging_parent)
                && let Some(Ok(entry)) = entries.next()
            {
                break entry.path();
            }
            tokio::task::yield_now().await;
        };
        let modified_at = i64::try_from(
            fs::metadata(&staging_path)
                .unwrap()
                .modified()
                .unwrap()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_millis(),
        )
        .unwrap();
        assert!(fixture.writer.owns_artifact(
            &RequestRecordId::parse(request_id).unwrap(),
            ArtifactKindV3::UpstreamResponse,
        ));

        let tick = fixture.reconciler.tick(modified_at + 3_600_001).await;
        assert_eq!(tick.deleted, 0);
        assert!(staging_path.is_file());

        session.abort();
        let _ = handle.resolve().await.unwrap();
        assert!(!staging_path.exists());
        fixture.writer.close_and_drain().await;
    }

    #[tokio::test]
    async fn finalized_orphan_is_deleted_only_after_database_confirms_absence() {
        let fixture = fixture("artifact-reconcile-final.sqlite").await;
        let orphan_id = "2f1cc9e5-12f7-45eb-a020-71a0b742fef2";
        let retained_id = "3f1cc9e5-12f7-45eb-a020-71a0b742fef3";
        let partial_id = "4f1cc9e5-12f7-45eb-a020-71a0b742fef4";
        let orphan = capture(&fixture, orphan_id).await;
        let retained = capture(&fixture, retained_id).await;
        persist(&fixture, retained_id, retained.clone()).await;
        let (partial_session, partial_handle) = fixture
            .writer
            .start_stream(
                ArtifactStreamCaptureRequestV3::try_new(
                    partial_id,
                    ArtifactKindV3::UpstreamResponse,
                    ArtifactContentTypeV3::Text,
                    ArtifactContentEncodingV3::Identity,
                    1_700_000_000_030,
                )
                .unwrap(),
            )
            .into_parts();
        partial_session.finish(ArtifactStreamFinalOutcomeV3::Partial(
            ArtifactPartialReasonV3::ExecutionInterrupted,
        ));
        let partial = partial_handle.resolve().await.unwrap();
        assert_eq!(partial.capture_outcome(), ArtifactCaptureOutcomeV3::Partial);
        persist(&fixture, partial_id, partial.clone()).await;
        let orphan_path = object_path(&fixture, &orphan);
        let retained_path = object_path(&fixture, &retained);
        let partial_path = object_path(&fixture, &partial);

        let tick = fixture.reconciler.tick(i64::MAX / 2).await;
        assert!(!orphan_path.exists());
        assert!(retained_path.exists());
        assert!(partial_path.exists());
        assert_eq!(tick.deleted, 1);
        fixture.writer.close_and_drain().await;
    }

    #[tokio::test]
    async fn finalized_object_is_preserved_while_evidence_persistence_owns_it() {
        let fixture = fixture("artifact-reconcile-finalizing.sqlite").await;
        let request_id = "8f1cc9e5-12f7-45eb-a020-71a0b742fef8";
        let request_id = RequestRecordId::parse(request_id).unwrap();
        let mut manifests = Vec::new();
        let mut ownership = Vec::new();
        for (index, kind) in ArtifactKindV3::ALL.into_iter().enumerate() {
            let resolved = fixture
                .writer
                .capture(
                    ArtifactCaptureRequestV3::try_new(
                        request_id.as_str(),
                        kind,
                        ArtifactContentTypeV3::Json,
                        ArtifactContentEncodingV3::Identity,
                        Bytes::from(format!("finalized stage {index} but not persisted")),
                        1_700_000_000_030 + index as i64,
                    )
                    .unwrap(),
                )
                .resolve_for_finalization(&CancellationToken::new())
                .await;
            let (manifest, guard) = resolved.into_parts();
            manifests.push(manifest);
            ownership.extend(guard);
        }
        let paths = manifests
            .iter()
            .map(|manifest| object_path(&fixture, manifest))
            .collect::<Vec<_>>();
        let envelope = EvidenceEnvelopeV6::try_new(
            request_id.clone(),
            models_list_record_fixture(request_id.as_str(), 1_700_000_000_000),
            Vec::new(),
            manifests,
        )
        .unwrap()
        .retain_artifact_ownership(ownership);

        let protected = fixture.reconciler.tick(i64::MAX / 2).await;
        assert!(paths.iter().all(|path| path.exists()));
        assert!(
            ArtifactKindV3::ALL
                .into_iter()
                .all(|kind| fixture.writer.owns_artifact(&request_id, kind))
        );
        assert_eq!(protected.deleted, 0);

        drop(envelope);
        let orphaned = fixture.reconciler.tick(i64::MAX / 2).await;
        assert!(paths.iter().all(|path| !path.exists()));
        assert!(
            ArtifactKindV3::ALL
                .into_iter()
                .all(|kind| !fixture.writer.owns_artifact(&request_id, kind))
        );
        assert_eq!(orphaned.deleted, 4);
        fixture.writer.close_and_drain().await;
    }

    #[tokio::test]
    async fn database_unavailable_never_deletes_finalized_object_bytes() {
        let fixture = fixture("artifact-reconcile-db-unavailable.sqlite").await;
        let manifest = capture(&fixture, "4f1cc9e5-12f7-45eb-a020-71a0b742fef4").await;
        let path = object_path(&fixture, &manifest);
        let before = fs::read(&path).unwrap();
        fixture.database.runtime().close_and_drain().await;

        let tick = fixture.reconciler.tick(i64::MAX / 2).await;
        assert!(tick.errors >= 1);
        assert_eq!(fs::read(&path).unwrap(), before);
        fixture.writer.close_and_drain().await;
    }

    #[tokio::test]
    async fn present_rows_transition_missing_or_corrupt_without_changing_initial_manifest() {
        let missing_fixture = fixture("artifact-reconcile-missing.sqlite").await;
        let missing_id = "6f1cc9e5-12f7-45eb-a020-71a0b742fef6";
        let missing_manifest = capture(&missing_fixture, missing_id).await;
        persist(&missing_fixture, missing_id, missing_manifest.clone()).await;
        fs::remove_file(object_path(&missing_fixture, &missing_manifest)).unwrap();
        let missing_tick = missing_fixture.reconciler.tick(i64::MAX / 2).await;
        let missing = persisted(&missing_fixture, missing_id).await;
        assert_eq!(missing_tick.missing, 1);
        assert_eq!(missing.object_state, ArtifactObjectStateV3::Missing);
        assert_eq!(missing.initial_manifest, missing_manifest);
        missing_fixture.writer.close_and_drain().await;

        let corrupt_fixture = fixture("artifact-reconcile-corrupt.sqlite").await;
        let corrupt_id = "7f1cc9e5-12f7-45eb-a020-71a0b742fef7";
        let corrupt_manifest = capture(&corrupt_fixture, corrupt_id).await;
        persist(&corrupt_fixture, corrupt_id, corrupt_manifest.clone()).await;
        let corrupt_path = object_path(&corrupt_fixture, &corrupt_manifest);
        let mut bytes = fs::read(&corrupt_path).unwrap();
        bytes.push(0);
        fs::write(corrupt_path, bytes).unwrap();
        let corrupt_tick = corrupt_fixture.reconciler.tick(i64::MAX / 2).await;
        let corrupt = persisted(&corrupt_fixture, corrupt_id).await;
        assert_eq!(corrupt_tick.corrupt, 1);
        assert_eq!(corrupt.object_state, ArtifactObjectStateV3::Corrupt);
        assert_eq!(corrupt.initial_manifest, corrupt_manifest);
        corrupt_fixture.writer.close_and_drain().await;
    }

    #[tokio::test(start_paused = true)]
    async fn supervisor_runs_on_startup_and_each_five_minute_boundary() {
        let fixture = fixture("artifact-reconcile-schedule.sqlite").await;
        fixture.reconciler.start();
        fixture.reconciler.wait_for_passes(1).await;
        assert_eq!(fixture.writer.runtime_snapshot().reconcile_passes, 1);

        tokio::time::advance(Duration::from_secs(299)).await;
        tokio::task::yield_now().await;
        assert_eq!(fixture.writer.runtime_snapshot().reconcile_passes, 1);
        tokio::time::advance(Duration::from_secs(1)).await;
        fixture.reconciler.wait_for_passes(2).await;
        assert_eq!(fixture.writer.runtime_snapshot().reconcile_passes, 2);

        fixture.reconciler.shutdown().await;
        fixture.writer.close_and_drain().await;
    }
}
