#[derive(Debug, Default)]
struct DropSignal {
    dropped: AtomicBool,
    notify: Notify,
}

impl DropSignal {
    fn mark(&self) {
        self.dropped.store(true, Ordering::SeqCst);
        self.notify.notify_waiters();
    }

    async fn wait(&self) {
        timeout(WAIT_TIMEOUT, async {
            while !self.dropped.load(Ordering::SeqCst) {
                self.notify.notified().await;
            }
        })
        .await
        .expect("upstream response body should close after downstream cancellation");
    }
}

struct ResponseBodyDropGuard(Arc<DropSignal>);

impl Drop for ResponseBodyDropGuard {
    fn drop(&mut self) {
        self.0.mark();
    }
}

#[derive(Debug, Default)]
struct BodyPollSignal {
    observed: AtomicBool,
    notify: Notify,
}

impl BodyPollSignal {
    fn mark(&self) {
        self.observed.store(true, Ordering::SeqCst);
        self.notify.notify_waiters();
    }

    async fn wait(&self) {
        timeout(WAIT_TIMEOUT, async {
            while !self.observed.load(Ordering::SeqCst) {
                self.notify.notified().await;
            }
        })
        .await
        .expect("upstream response body should be polled");
    }
}

#[derive(Debug, Default)]
struct UpstreamReplyGate {
    arrived: AtomicBool,
    arrived_notify: Notify,
    released: AtomicBool,
    released_notify: Notify,
}

impl UpstreamReplyGate {
    fn mark_arrived(&self) {
        self.arrived.store(true, Ordering::SeqCst);
        self.arrived_notify.notify_waiters();
    }

    async fn wait_arrived(&self) {
        timeout(WAIT_TIMEOUT, async {
            while !self.arrived.load(Ordering::SeqCst) {
                self.arrived_notify.notified().await;
            }
        })
        .await
        .expect("gated upstream request should arrive");
    }

    fn release(&self) {
        self.released.store(true, Ordering::SeqCst);
        self.released_notify.notify_waiters();
    }

    async fn wait_released(&self) {
        while !self.released.load(Ordering::SeqCst) {
            self.released_notify.notified().await;
        }
    }
}

#[derive(Clone)]
enum ScriptedReply {
    Json {
        status: StatusCode,
        body: Value,
    },
    GatedJson {
        status: StatusCode,
        body: Value,
        gate: Arc<UpstreamReplyGate>,
    },
    GatedSse {
        events: Vec<GoldenEvent>,
        gate: Arc<UpstreamReplyGate>,
    },
    JsonByPath {
        status: StatusCode,
        default_body: Value,
        path_bodies: BTreeMap<String, Value>,
    },
    Raw {
        status: StatusCode,
        content_type: Option<String>,
        content_encoding: Option<String>,
        body: Vec<u8>,
    },
    RawWithRetryAfter {
        status: StatusCode,
        content_type: Option<String>,
        body: Vec<u8>,
        retry_after: String,
    },
    Sse {
        events: Vec<GoldenEvent>,
    },
    ChunkedSse {
        content_encoding: Option<String>,
        chunks: Vec<Vec<u8>>,
        hang_after_chunks: bool,
        dropped: Option<Arc<DropSignal>>,
    },
    HangingSse {
        first_event: GoldenEvent,
        dropped: Arc<DropSignal>,
    },
    GatedHangingSse {
        first_event: GoldenEvent,
        gate: Arc<UpstreamReplyGate>,
        dropped: Arc<DropSignal>,
    },
    InterruptedSse {
        first_event: GoldenEvent,
    },
    InterruptedSseBeforeFirstEvent,
    InterruptedBody {
        content_type: String,
        first_chunk: Vec<u8>,
    },
    HangingBody {
        content_type: String,
        first_chunk: Vec<u8>,
        dropped: Arc<DropSignal>,
    },
    ObservedHangingBody {
        content_type: String,
        first_chunk: Vec<u8>,
        body_polled: Arc<BodyPollSignal>,
        dropped: Arc<DropSignal>,
    },
    Redirect {
        status: StatusCode,
        location: String,
    },
}

pub(super) struct TestUpstream {
    pub(super) base_url: String,
    captured: Arc<AsyncMutex<Vec<CapturedRequest>>>,
    shutdown_tx: Option<oneshot::Sender<()>>,
    task: JoinHandle<()>,
}

impl TestUpstream {
    pub(super) async fn spawn_json(status: StatusCode, body: Value) -> Self {
        Self::spawn(ScriptedReply::Json { status, body }).await
    }

    async fn spawn_gated_json(
        status: StatusCode,
        body: Value,
    ) -> (Self, Arc<UpstreamReplyGate>) {
        let gate = Arc::new(UpstreamReplyGate::default());
        let upstream = Self::spawn(ScriptedReply::GatedJson {
            status,
            body,
            gate: Arc::clone(&gate),
        })
        .await;
        (upstream, gate)
    }

    async fn spawn_gated_sse(
        events: Vec<GoldenEvent>,
    ) -> (Self, Arc<UpstreamReplyGate>) {
        let gate = Arc::new(UpstreamReplyGate::default());
        let upstream = Self::spawn(ScriptedReply::GatedSse {
            events,
            gate: Arc::clone(&gate),
        })
        .await;
        (upstream, gate)
    }

    async fn spawn(reply: ScriptedReply) -> Self {
        let captured = Arc::new(AsyncMutex::new(Vec::new()));
        let router = axum::Router::new().fallback(any({
            let captured = Arc::clone(&captured);
            move |request: Request<Body>| {
                let captured = Arc::clone(&captured);
                let reply = reply.clone();
                async move {
                    let (parts, body) = request.into_parts();
                    let body = axum::body::to_bytes(body, usize::MAX)
                        .await
                        .expect("upstream request body should be readable");
                    let request_path = parts.uri.path().to_string();
                    captured.lock().await.push(CapturedRequest {
                        method: parts.method,
                        path: request_path.clone(),
                        query: parts.uri.query().map(ToString::to_string),
                        headers: parts.headers,
                        body,
                    });

                    match reply {
                        ScriptedReply::Json { status, body } => Response::builder()
                            .status(status)
                            .header(CONTENT_TYPE, "application/json")
                            .header(&X_REQUEST_ID, "upstream-forged-request-id")
                            .header(&X_CLIENT_REQUEST_ID, "upstream-forged-client-id")
                            .body(Body::from(serde_json::to_vec(&body).unwrap()))
                            .unwrap(),
                        ScriptedReply::GatedJson { status, body, gate } => {
                            gate.mark_arrived();
                            gate.wait_released().await;
                            Response::builder()
                                .status(status)
                                .header(CONTENT_TYPE, "application/json")
                                .body(Body::from(serde_json::to_vec(&body).unwrap()))
                                .unwrap()
                        }
                        ScriptedReply::GatedSse { events, gate } => {
                            gate.mark_arrived();
                            gate.wait_released().await;
                            Response::builder()
                                .status(StatusCode::OK)
                                .header(CONTENT_TYPE, "text/event-stream")
                                .body(Body::from(events_to_sse_bytes(&events)))
                                .unwrap()
                        }
                        ScriptedReply::JsonByPath {
                            status,
                            default_body,
                            path_bodies,
                        } => {
                            let body = path_bodies
                                .get(&request_path)
                                .unwrap_or(&default_body);
                            Response::builder()
                                .status(status)
                                .header(CONTENT_TYPE, "application/json")
                                .body(Body::from(serde_json::to_vec(body).unwrap()))
                                .unwrap()
                        }
                        ScriptedReply::Raw {
                            status,
                            content_type,
                            content_encoding,
                            body,
                        } => {
                            let mut builder = Response::builder().status(status);
                            if let Some(content_type) = content_type {
                                builder = builder.header(CONTENT_TYPE, content_type);
                            }
                            if let Some(content_encoding) = content_encoding {
                                builder = builder.header("content-encoding", content_encoding);
                            }
                            builder.body(Body::from(body)).unwrap()
                        }
                        ScriptedReply::RawWithRetryAfter {
                            status,
                            content_type,
                            body,
                            retry_after,
                        } => {
                            let mut builder = Response::builder()
                                .status(status)
                                .header("retry-after", retry_after);
                            if let Some(content_type) = content_type {
                                builder = builder.header(CONTENT_TYPE, content_type);
                            }
                            builder.body(Body::from(body)).unwrap()
                        }
                        ScriptedReply::Sse { events } => Response::builder()
                            .status(StatusCode::OK)
                            .header(CONTENT_TYPE, "text/event-stream")
                            .body(Body::from(events_to_sse_bytes(&events)))
                            .unwrap(),
                        ScriptedReply::ChunkedSse {
                            content_encoding,
                            chunks,
                            hang_after_chunks,
                            dropped,
                        } => {
                            let stream = async_stream::stream! {
                                let _guard = dropped.map(ResponseBodyDropGuard);
                                for chunk in chunks {
                                    yield Ok::<Bytes, std::io::Error>(Bytes::from(chunk));
                                    tokio::time::sleep(Duration::from_millis(10)).await;
                                }
                                if hang_after_chunks {
                                    std::future::pending::<()>().await;
                                }
                            };
                            let mut builder = Response::builder()
                                .status(StatusCode::OK)
                                .header(CONTENT_TYPE, "text/event-stream");
                            if let Some(content_encoding) = content_encoding {
                                builder = builder.header("content-encoding", content_encoding);
                            }
                            builder.body(Body::from_stream(stream)).unwrap()
                        }
                        ScriptedReply::GatedHangingSse { first_event, gate, dropped } => {
                            let stream = async_stream::stream! {
                                let _guard = ResponseBodyDropGuard(dropped);
                                yield Ok::<Bytes, std::io::Error>(Bytes::from(events_to_sse_bytes(&[first_event.clone()])));
                                gate.mark_arrived();
                                gate.wait_released().await;
                                yield Ok::<Bytes, std::io::Error>(Bytes::from(events_to_sse_bytes(&[first_event])));
                                std::future::pending::<()>().await;
                            };
                            Response::builder()
                                .status(StatusCode::OK)
                                .header(CONTENT_TYPE, "text/event-stream")
                                .body(Body::from_stream(stream))
                                .unwrap()
                        }
                        ScriptedReply::HangingSse { first_event, dropped } => {
                            let stream = async_stream::stream! {
                                let _guard = ResponseBodyDropGuard(dropped);
                                yield Ok::<Bytes, std::io::Error>(Bytes::from(events_to_sse_bytes(&[first_event])));
                                std::future::pending::<()>().await;
                            };
                            Response::builder()
                                .status(StatusCode::OK)
                                .header(CONTENT_TYPE, "text/event-stream")
                                .body(Body::from_stream(stream))
                                .unwrap()
                        }
                        ScriptedReply::InterruptedSse { first_event } => {
                            let stream = async_stream::stream! {
                                yield Ok::<Bytes, std::io::Error>(Bytes::from(events_to_sse_bytes(&[first_event])));
                                tokio::time::sleep(Duration::from_millis(25)).await;
                                yield Err(std::io::Error::new(
                                    std::io::ErrorKind::ConnectionReset,
                                    "scripted upstream stream interruption",
                                ));
                            };
                            Response::builder()
                                .status(StatusCode::OK)
                                .header(CONTENT_TYPE, "text/event-stream")
                                .body(Body::from_stream(stream))
                                .unwrap()
                        }
                        ScriptedReply::InterruptedSseBeforeFirstEvent => {
                            let stream = async_stream::stream! {
                                tokio::time::sleep(Duration::from_millis(25)).await;
                                yield Err::<Bytes, std::io::Error>(std::io::Error::new(
                                    std::io::ErrorKind::ConnectionReset,
                                    "scripted upstream interruption before first event",
                                ));
                            };
                            Response::builder()
                                .status(StatusCode::OK)
                                .header(CONTENT_TYPE, "text/event-stream")
                                .body(Body::from_stream(stream))
                                .unwrap()
                        }
                        ScriptedReply::InterruptedBody {
                            content_type,
                            first_chunk,
                        } => {
                            let stream = async_stream::stream! {
                                yield Ok::<Bytes, std::io::Error>(Bytes::from(first_chunk));
                                tokio::time::sleep(Duration::from_millis(25)).await;
                                yield Err(std::io::Error::new(
                                    std::io::ErrorKind::ConnectionReset,
                                    "scripted upstream body interruption",
                                ));
                            };
                            Response::builder()
                                .status(StatusCode::OK)
                                .header(CONTENT_TYPE, content_type)
                                .body(Body::from_stream(stream))
                                .unwrap()
                        }
                        ScriptedReply::HangingBody {
                            content_type,
                            first_chunk,
                            dropped,
                        } => {
                            let stream = async_stream::stream! {
                                let _guard = ResponseBodyDropGuard(dropped);
                                yield Ok::<Bytes, std::io::Error>(Bytes::from(first_chunk));
                                std::future::pending::<()>().await;
                            };
                            Response::builder()
                                .status(StatusCode::OK)
                                .header(CONTENT_TYPE, content_type)
                                .body(Body::from_stream(stream))
                                .unwrap()
                        }
                        ScriptedReply::ObservedHangingBody {
                            content_type,
                            first_chunk,
                            body_polled,
                            dropped,
                        } => {
                            let stream = async_stream::stream! {
                                let _guard = ResponseBodyDropGuard(dropped);
                                yield Ok::<Bytes, std::io::Error>(Bytes::from(first_chunk));
                                body_polled.mark();
                                std::future::pending::<()>().await;
                            };
                            Response::builder()
                                .status(StatusCode::OK)
                                .header(CONTENT_TYPE, content_type)
                                .body(Body::from_stream(stream))
                                .unwrap()
                        }
                        ScriptedReply::Redirect { status, location } => Response::builder()
                            .status(status)
                            .header(LOCATION, location)
                            .body(Body::from("redirect"))
                            .unwrap(),
                    }
                }
            }
        }));
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("scripted upstream should bind");
        let addr = listener.local_addr().expect("upstream address");
        let (shutdown_tx, shutdown_rx) = oneshot::channel();
        let task = tokio::spawn(async move {
            serve(listener, router)
                .with_graceful_shutdown(async {
                    let _ = shutdown_rx.await;
                })
                .await
                .expect("scripted upstream should run");
        });
        Self {
            base_url: format!("http://{addr}"),
            captured,
            shutdown_tx: Some(shutdown_tx),
            task,
        }
    }

    pub(super) async fn requests(&self) -> Vec<CapturedRequest> {
        self.captured.lock().await.clone()
    }

    pub(super) async fn shutdown(mut self) {
        if let Some(tx) = self.shutdown_tx.take() {
            let _ = tx.send(());
        }
        timeout(WAIT_TIMEOUT, &mut self.task)
            .await
            .expect("scripted upstream should stop before deadline")
            .expect("scripted upstream task should join");
    }
}

impl Drop for TestUpstream {
    fn drop(&mut self) {
        if let Some(tx) = self.shutdown_tx.take() {
            let _ = tx.send(());
        }
        self.task.abort();
    }
}

pub(super) struct RouterFixture {
    context: TestDatabase,
    pub(super) app_state: Arc<AppState>,
    pub(super) downstream_key: String,
    pub(super) downstream_key_name: String,
    pub(super) downstream_api_key_id: i64,
    provider_id: i64,
    provider_key: String,
    provider_name: String,
    channel_type: ChannelType,
    request_contract: ApiRequestContractId,
    provider_key_id: i64,
    model_id: i64,
    model_name: String,
    canonical_request_ids: AsyncMutex<Vec<String>>,
}

#[derive(Default)]
struct RecordingPersistedSink {
    contexts: AsyncMutex<Vec<RequestRecordPersistedContext>>,
    persisted: Notify,
}

#[async_trait::async_trait]
impl RequestRecordPersistedSink for RecordingPersistedSink {
    async fn on_request_record_persisted(
        &self,
        context: RequestRecordPersistedContext,
    ) -> Result<(), RequestRecordPersistedSinkError> {
        self.contexts.lock().await.push(context);
        self.persisted.notify_waiters();
        Ok(())
    }
}

impl RecordingPersistedSink {
    async fn wait_for_count(&self, expected: usize) {
        timeout(WAIT_TIMEOUT, async {
            loop {
                let notified = self.persisted.notified();
                if self.contexts.lock().await.len() >= expected {
                    return;
                }
                notified.await;
            }
        })
        .await
        .expect("persisted RequestRecord sink should reach the expected count");
    }
}
