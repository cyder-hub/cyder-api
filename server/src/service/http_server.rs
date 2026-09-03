use std::{convert::Infallible, net::SocketAddr, sync::Arc};

use axum::{Router, extract::connect_info::IntoMakeServiceWithConnectInfo, response::Response};
use hyper::body::Incoming;
use hyper_util::{
    rt::{TokioExecutor, TokioIo},
    server::conn::auto::Builder,
    service::TowerToHyperService,
};
use tokio::{
    net::{TcpListener, TcpStream},
    sync::watch,
    task::{JoinError, JoinSet},
    time::Instant,
};
use tower::Service;

use super::{
    app_state::AppState,
    lifecycle::{LifecycleSnapshot, ShutdownPhase},
};

type MakeService = IntoMakeServiceWithConnectInfo<Router, SocketAddr>;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct HttpServerReport {
    pub accepted: usize,
    pub completed: usize,
    pub failed: usize,
    pub aborted: usize,
    pub unfinished: usize,
    pub accept_errors: usize,
}

pub async fn run(
    listener: TcpListener,
    make_service: MakeService,
    app_state: Arc<AppState>,
) -> HttpServerReport {
    let lifecycle = app_state.subscribe_lifecycle();
    run_owned(listener, make_service, lifecycle, Some(app_state)).await
}

async fn run_owned(
    listener: TcpListener,
    mut make_service: MakeService,
    mut lifecycle: watch::Receiver<LifecycleSnapshot>,
    deadline_driver: Option<Arc<AppState>>,
) -> HttpServerReport {
    let mut report = HttpServerReport::default();
    let mut connections = JoinSet::new();

    loop {
        if lifecycle.borrow().phase >= ShutdownPhase::Draining {
            break;
        }
        tokio::select! {
            biased;
            changed = lifecycle.changed() => {
                if changed.is_err() || lifecycle.borrow().phase >= ShutdownPhase::Draining {
                    break;
                }
            }
            joined = connections.join_next(), if !connections.is_empty() => {
                classify_join(joined.expect("non-empty JoinSet must yield"), &mut report);
            }
            accepted = listener.accept() => {
                let (stream, peer_addr) = match accepted {
                    Ok(accepted) => accepted,
                    Err(_) => {
                        report.accept_errors = report.accept_errors.saturating_add(1);
                        crate::warn_event!(
                            "network.http_accept_degraded",
                            component = "main_listener",
                            reason = "accept_failed",
                        );
                        tokio::task::yield_now().await;
                        continue;
                    }
                };
                if lifecycle.borrow().phase >= ShutdownPhase::Draining {
                    drop(stream);
                    break;
                }
                let service = match make_service.call(peer_addr).await {
                    Ok(service) => service,
                    Err(error) => match error {},
                };
                let connection_lifecycle = lifecycle.clone();
                connections.spawn(serve_connection(stream, service, connection_lifecycle));
                report.accepted = report.accepted.saturating_add(1);
            }
        }
    }
    drop(listener);

    let mut force_abort_requested = false;
    while !connections.is_empty() {
        let snapshot = *lifecycle.borrow();
        if snapshot.phase >= ShutdownPhase::ForceCancel && !force_abort_requested {
            connections.abort_all();
            force_abort_requested = true;
        }
        if snapshot.phase == ShutdownPhase::Exit
            || snapshot
                .global_deadline
                .is_some_and(|deadline| Instant::now() >= deadline)
        {
            connections.abort_all();
            while let Some(joined) = connections.try_join_next() {
                classify_join(joined, &mut report);
            }
            report.unfinished = connections.len();
            return report;
        }

        let next_deadline = match snapshot.phase {
            ShutdownPhase::RequestGrace => snapshot
                .request_grace_deadline
                .into_iter()
                .chain(snapshot.global_deadline)
                .min(),
            _ => snapshot.global_deadline,
        };
        tokio::select! {
            biased;
            changed = lifecycle.changed() => {
                if changed.is_err() {
                    connections.abort_all();
                    force_abort_requested = true;
                }
            }
            joined = connections.join_next() => {
                if let Some(joined) = joined {
                    classify_join(joined, &mut report);
                }
            }
            () = wait_until(next_deadline), if next_deadline.is_some() => {
                if let Some(app_state) = &deadline_driver {
                    app_state.advance_for_elapsed_shutdown_deadline();
                } else if snapshot.global_deadline.is_some_and(|deadline| Instant::now() >= deadline) {
                    connections.abort_all();
                    while let Some(joined) = connections.try_join_next() {
                        classify_join(joined, &mut report);
                    }
                    report.unfinished = connections.len();
                    return report;
                }
            }
        }
    }

    report
}

async fn wait_until(deadline: Option<Instant>) {
    match deadline {
        Some(deadline) => tokio::time::sleep_until(deadline).await,
        None => std::future::pending().await,
    }
}

async fn serve_connection<S>(
    stream: TcpStream,
    service: S,
    mut lifecycle: watch::Receiver<LifecycleSnapshot>,
) -> Result<(), ()>
where
    S: Service<hyper::Request<Incoming>, Response = Response, Error = Infallible>
        + Clone
        + Send
        + 'static,
    S::Future: Send + 'static,
{
    let io = TokioIo::new(stream);
    let service = TowerToHyperService::new(service);
    let builder = Builder::new(TokioExecutor::new());
    let connection = builder.serve_connection_with_upgrades(io, service);
    tokio::pin!(connection);

    if lifecycle.borrow().phase >= ShutdownPhase::Draining {
        connection.as_mut().graceful_shutdown();
    } else {
        loop {
            tokio::select! {
                result = &mut connection => return result.map_err(|_| ()),
                changed = lifecycle.changed() => {
                    if changed.is_err() || lifecycle.borrow().phase >= ShutdownPhase::Draining {
                        connection.as_mut().graceful_shutdown();
                        break;
                    }
                }
            }
        }
    }
    connection.await.map_err(|_| ())
}

fn classify_join(joined: Result<Result<(), ()>, JoinError>, report: &mut HttpServerReport) {
    match joined {
        Ok(Ok(())) => report.completed = report.completed.saturating_add(1),
        Ok(Err(())) => report.failed = report.failed.saturating_add(1),
        Err(error) if error.is_cancelled() => {
            report.aborted = report.aborted.saturating_add(1);
        }
        Err(_) => report.failed = report.failed.saturating_add(1),
    }
}

#[cfg(test)]
async fn run_for_test(
    listener: TcpListener,
    make_service: MakeService,
    lifecycle: Arc<super::lifecycle::AppLifecycle>,
) -> HttpServerReport {
    let receiver = lifecycle.subscribe_lifecycle();
    run_owned(listener, make_service, receiver, None).await
}

#[cfg(test)]
mod tests {
    use std::{
        sync::{
            Arc,
            atomic::{AtomicUsize, Ordering},
        },
        time::Duration,
    };

    use axum::{Router, extract::ConnectInfo, routing::get};
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::TcpStream,
        sync::Semaphore,
    };

    use super::*;
    use crate::{
        config::ShutdownConfig,
        service::lifecycle::{
            AppLifecycle, CriticalTaskFault, ShutdownCause, TaskFailureCategory, TaskId,
            WorkerPolicy,
        },
    };

    fn lifecycle() -> Arc<AppLifecycle> {
        Arc::new(AppLifecycle::new(
            WorkerPolicy::default(),
            ShutdownConfig {
                request_grace_seconds: 5,
                force_cancel_grace_seconds: 3,
                total_timeout_seconds: 30,
            },
        ))
    }

    fn make_service(router: Router) -> MakeService {
        router.into_make_service_with_connect_info::<SocketAddr>()
    }

    async fn bind() -> (TcpListener, SocketAddr) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        (listener, address)
    }

    async fn send_request(stream: &mut TcpStream, connection: &str) -> String {
        stream
            .write_all(
                format!("GET / HTTP/1.1\r\nHost: localhost\r\nConnection: {connection}\r\n\r\n")
                    .as_bytes(),
            )
            .await
            .unwrap();
        let mut response = Vec::new();
        let header_end = loop {
            if let Some(index) = response.windows(4).position(|window| window == b"\r\n\r\n") {
                break index + 4;
            }
            let mut buffer = [0_u8; 1024];
            let read = stream.read(&mut buffer).await.unwrap();
            assert!(read > 0, "connection closed before response headers");
            response.extend_from_slice(&buffer[..read]);
        };
        let headers = String::from_utf8(response[..header_end].to_vec()).unwrap();
        assert!(headers.starts_with("HTTP/1.1 200 OK"), "{headers}");
        let content_length = headers
            .lines()
            .find_map(|line| {
                line.to_ascii_lowercase()
                    .strip_prefix("content-length: ")
                    .and_then(|value| value.parse::<usize>().ok())
            })
            .expect("response should include content-length");
        while response.len() < header_end + content_length {
            let mut buffer = [0_u8; 1024];
            let read = stream.read(&mut buffer).await.unwrap();
            assert!(read > 0, "connection closed before response body");
            response.extend_from_slice(&buffer[..read]);
        }
        String::from_utf8(response[header_end..header_end + content_length].to_vec()).unwrap()
    }

    #[tokio::test]
    async fn loopback_connect_info_and_keep_alive_survive_custom_runtime() {
        let (listener, address) = bind().await;
        let lifecycle = lifecycle();
        let server = tokio::spawn(run_for_test(
            listener,
            make_service(Router::new().route(
                "/",
                get(|ConnectInfo(peer): ConnectInfo<SocketAddr>| async move { peer.to_string() }),
            )),
            Arc::clone(&lifecycle),
        ));
        let mut stream = TcpStream::connect(address).await.unwrap();
        let client_address = stream.local_addr().unwrap();

        assert_eq!(
            send_request(&mut stream, "keep-alive").await,
            client_address.to_string()
        );
        assert_eq!(
            send_request(&mut stream, "close").await,
            client_address.to_string()
        );
        lifecycle.begin_shutdown(ShutdownCause::ExternalSignal);
        lifecycle
            .advance_shutdown_phase(ShutdownPhase::RequestGrace)
            .unwrap();
        let report = server.await.unwrap();
        assert_eq!(report.accepted, 1);
        assert_eq!(report.completed, 1);
        assert_eq!(report.failed, 0);
        assert_eq!(report.aborted, 0);
        assert_eq!(report.unfinished, 0);
    }

    #[tokio::test]
    async fn draining_gracefully_closes_keep_alive_and_stops_accepting() {
        let calls = Arc::new(AtomicUsize::new(0));
        let (listener, address) = bind().await;
        let lifecycle = lifecycle();
        let server = tokio::spawn(run_for_test(
            listener,
            make_service(Router::new().route(
                "/",
                get({
                    let calls = Arc::clone(&calls);
                    move || {
                        let calls = Arc::clone(&calls);
                        async move {
                            calls.fetch_add(1, Ordering::AcqRel);
                            "ok"
                        }
                    }
                }),
            )),
            Arc::clone(&lifecycle),
        ));
        let mut existing = TcpStream::connect(address).await.unwrap();
        assert_eq!(send_request(&mut existing, "keep-alive").await, "ok");

        lifecycle.begin_shutdown(ShutdownCause::ExternalSignal);
        lifecycle
            .advance_shutdown_phase(ShutdownPhase::RequestGrace)
            .unwrap();
        let mut byte = [0_u8; 1];
        assert_eq!(
            tokio::time::timeout(Duration::from_secs(1), existing.read(&mut byte))
                .await
                .expect("graceful close should not hang")
                .unwrap(),
            0
        );
        let report = server.await.unwrap();
        assert_eq!(report.accepted, 1);
        assert_eq!(report.completed, 1);
        assert_eq!(calls.load(Ordering::Acquire), 1);
        assert!(
            TcpStream::connect(address).await.is_err(),
            "listener must be dropped after DRAINING"
        );
    }

    #[tokio::test]
    async fn force_cancel_aborts_slow_connection_and_reaps_the_join_set() {
        let entered = Arc::new(Semaphore::new(0));
        let release = Arc::new(Semaphore::new(0));
        let (listener, address) = bind().await;
        let lifecycle = lifecycle();
        let server = tokio::spawn(run_for_test(
            listener,
            make_service(Router::new().route(
                "/",
                get({
                    let entered = Arc::clone(&entered);
                    let release = Arc::clone(&release);
                    move || {
                        let entered = Arc::clone(&entered);
                        let release = Arc::clone(&release);
                        async move {
                            entered.add_permits(1);
                            release.acquire().await.unwrap().forget();
                            "late"
                        }
                    }
                }),
            )),
            Arc::clone(&lifecycle),
        ));
        let client = tokio::spawn(async move {
            let mut stream = TcpStream::connect(address).await.unwrap();
            stream
                .write_all(b"GET / HTTP/1.1\r\nHost: localhost\r\n\r\n")
                .await
                .unwrap();
            let mut byte = [0_u8; 1];
            stream.read(&mut byte).await.unwrap()
        });
        entered.acquire().await.unwrap().forget();

        lifecycle.begin_shutdown(ShutdownCause::ExternalSignal);
        lifecycle
            .advance_shutdown_phase(ShutdownPhase::RequestGrace)
            .unwrap();
        lifecycle.begin_shutdown(ShutdownCause::CriticalTask(CriticalTaskFault {
            task_id: TaskId::RequestEvidencePersistence,
            category: TaskFailureCategory::Panic,
        }));

        let report = tokio::time::timeout(Duration::from_secs(1), server)
            .await
            .expect("force cancel should bound connection drain")
            .unwrap();
        assert_eq!(report.accepted, 1);
        assert_eq!(report.aborted, 1);
        assert_eq!(report.unfinished, 0);
        assert_eq!(
            tokio::time::timeout(Duration::from_secs(1), client)
                .await
                .expect("aborted connection should close client")
                .unwrap(),
            0
        );
    }
}
