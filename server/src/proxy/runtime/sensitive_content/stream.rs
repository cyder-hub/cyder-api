use super::*;
use crate::config::SseResponseConfig;
use cyder_domain::enums::DownstreamProtocol;
use cyder_transform::{
    SseEvent,
    sensitive_content::stream::{SensitiveStreamRestorer, StreamLimits, StreamRestoreError},
};

pub(crate) struct SensitiveContentStreamRestoration {
    context: Arc<RequestSensitiveContent>,
    inner: Option<SensitiveStreamRestorer>,
    limits: StreamLimits,
    closed: bool,
}
impl Drop for SensitiveContentStreamRestoration {
    fn drop(&mut self) {
        if let Some(inner) = &mut self.inner {
            inner.cancel();
        }
        self.context.release();
    }
}
pub(crate) struct RestoredEvents(pub(crate) Vec<SseEvent>);
impl std::fmt::Debug for RestoredEvents {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RestoredEvents")
            .field("events", &self.0.len())
            .finish()
    }
}
impl Drop for RestoredEvents {
    fn drop(&mut self) {
        for event in &mut self.0 {
            event.data.zeroize();
        }
    }
}
pub(crate) struct RestoredEvent(SseEvent);
impl std::ops::Deref for RestoredEvent {
    type Target = SseEvent;
    fn deref(&self) -> &SseEvent {
        &self.0
    }
}
impl Drop for RestoredEvent {
    fn drop(&mut self) {
        self.0.data.zeroize();
    }
}
impl RestoredEvent {
    fn into_raw(mut self) -> SseEvent {
        std::mem::take(&mut self.0)
    }
}
pub(crate) struct RestoredEventIter(std::vec::IntoIter<SseEvent>);
impl Iterator for RestoredEventIter {
    type Item = RestoredEvent;
    fn next(&mut self) -> Option<Self::Item> {
        self.0.next().map(RestoredEvent)
    }
}
impl Drop for RestoredEventIter {
    fn drop(&mut self) {
        for mut event in self.0.by_ref() {
            event.data.zeroize();
        }
    }
}
impl IntoIterator for RestoredEvents {
    type Item = RestoredEvent;
    type IntoIter = RestoredEventIter;
    fn into_iter(mut self) -> Self::IntoIter {
        RestoredEventIter(std::mem::take(&mut self.0).into_iter())
    }
}
impl SensitiveContentStreamRestoration {
    pub(crate) fn close(&mut self) {
        self.closed = true;
        if let Some(mut inner) = self.inner.take() {
            inner.cancel();
        }
        self.context.release();
    }
    pub(crate) fn new(
        context: Arc<RequestSensitiveContent>,
        protocol: DownstreamProtocol,
        config: &SseResponseConfig,
    ) -> Result<Self, ProxyError> {
        let limits = StreamLimits {
            line_limit_bytes: config.line_limit_bytes,
            event_limit_bytes: config.event_limit_bytes,
            buffer_limit_bytes: config.buffer_limit_bytes,
            frame_count_limit: config.frame_count_limit,
            upstream_body_limit_bytes: config.upstream_body_limit_bytes,
            downstream_body_limit_bytes: config.downstream_body_limit_bytes,
        };
        let inner = context.take_response_mapping()?.and_then(|(map, mode)| {
            (!(map.is_empty() && mode == JsonOutputMode::Plain))
                .then(|| SensitiveStreamRestorer::new(protocol, map, mode, limits))
        });
        // The restorer now owns only the used map. Full policy/cache references
        // are unnecessary for response processing or safe summary collection.
        context.release();
        Ok(Self {
            context,
            inner,
            limits,
            closed: false,
        })
    }
    pub(crate) async fn process(
        &mut self,
        service: &SensitiveContentService,
        events: Vec<SseEvent>,
        finish_before: bool,
        cancel: &ProxyCancellationContext,
        visibility: ResponseVisibility,
    ) -> Result<RestoredEvents, ProxyError> {
        let events = RestoredEvents(events);
        if self.closed {
            return Err(processing_error());
        }
        let Some(mut inner) = self.inner.take() else {
            return Ok(events);
        };
        let request_cancel = cancel.clone();
        let buffer_limit = self.limits.buffer_limit_bytes;
        let result=service.run_cpu(move |token| {
            let cancelled=||token.is_cancelled()||request_cancel.is_cancelled();
            let mut output=RestoredEvents(Vec::new());let mut count=0_u64;let mut queued_bytes=0_usize;
            let processed=(|| {
                let mut append=|restored:cyder_transform::sensitive_content::stream::StreamRestoration,state:&SensitiveStreamRestorer|->Result<(),StreamRestoreError> {
                    let mut restored=RestoredEvents(restored.events);
                    let queued=restored.0.iter().try_fold(queued_bytes,|n,event|
                        n.checked_add(event.data.capacity())
                        .and_then(|n|n.checked_add(event.id.as_ref().map_or(0,String::capacity)))
                        .and_then(|n|n.checked_add(event.event.as_ref().map_or(0,String::capacity)))
                        .and_then(|n|n.checked_add(std::mem::size_of::<SseEvent>())).ok_or(StreamRestoreError::TemporaryBytes))?;
                    if queued.checked_add(state.buffered_bytes()).is_none_or(|n|n>buffer_limit) { return Err(StreamRestoreError::TemporaryBytes); }
                    output.0.try_reserve_exact(restored.0.len()).map_err(|_|StreamRestoreError::TemporaryBytes)?;
                    output.0.append(&mut restored.0);queued_bytes=queued;Ok(())
                };
                if finish_before { let restored=inner.finish_source(&cancelled)?;count=count.checked_add(restored.restorations).ok_or(StreamRestoreError::Inconsistent)?;append(restored,&inner)?; }
                for event in events {
                    let restored=inner.process_event(event.into_raw(),&cancelled)?;
                    count=count.checked_add(restored.restorations).ok_or(StreamRestoreError::Inconsistent)?;
                    append(restored,&inner)?;
                }
                Ok(())
            })();
            if processed.is_err() { inner.cancel(); }
            Ok((inner,processed.map(|()|(output,count))))
        }).await;
        match result {
            Ok((inner, Ok((events, count)))) => {
                self.inner = Some(inner);
                if let Err(error) = self.context.add_restorations(count) {
                    self.close();
                    return Err(error);
                }
                Ok(events)
            }
            Ok((_inner, Err(error))) => {
                self.close();
                Err(self
                    .context
                    .response_stream_failure(error, cancel, visibility))
            }
            Err(error) => {
                self.close();
                Err(self
                    .context
                    .response_service_failure(error, cancel, visibility))
            }
        }
    }
}
impl RequestSensitiveContent {
    fn response_stream_failure(
        &self,
        error: StreamRestoreError,
        cancel: &ProxyCancellationContext,
        visibility: ResponseVisibility,
    ) -> ProxyError {
        match error {
            StreamRestoreError::Core(error) => {
                self.response_text_failure(TextProtectionFailure::from(error), cancel, visibility)
            }
            StreamRestoreError::InvalidJson
            | StreamRestoreError::InvalidUtf8
            | StreamRestoreError::Inconsistent => self.response_failed(
                ProxyErrorCode::UpstreamResponseError,
                FailureReason::ProcessingFailed,
                visibility,
            ),
            _ => self.response_failed(
                ProxyErrorCode::SensitiveContentLimitExceeded,
                FailureReason::LimitExceeded,
                visibility,
            ),
        }
    }
}
