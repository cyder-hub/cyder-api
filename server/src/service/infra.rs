use std::fmt;
use std::future::Future;
use std::panic::AssertUnwindSafe;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};
use std::time::Duration;

use futures::FutureExt;
use reqwest::{Client, Proxy, Url, redirect};

use crate::config::{OutboundHttpConfig, ProxyRequestConfig};
use crate::service::provider_http::parse_proxy_url;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ProviderHttpClientError {
    ProxyNotConfigured,
}

impl fmt::Display for ProviderHttpClientError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ProxyNotConfigured => formatter
                .write_str("provider requires the global proxy, but no proxy is configured"),
        }
    }
}

#[derive(Clone)]
pub struct HttpClientBundle {
    pub client: Arc<Client>,
    proxy_client: Option<Arc<Client>>,
    auxiliary_client: Arc<Client>,
    auxiliary_proxy_client: Option<Arc<Client>>,
    pub outbound_http: OutboundHttpConfig,
    pub proxy_request: ProxyRequestConfig,
}

impl HttpClientBundle {
    pub fn build(
        outbound_http: OutboundHttpConfig,
        proxy_request: ProxyRequestConfig,
        proxy: Option<String>,
    ) -> Result<HttpClientBundle, String> {
        outbound_http.validate()?;
        proxy_request.validate()?;
        // The shared configuration resolver enforces this before service construction.
        // Keep this check as a defensive invariant for direct test/internal callers.
        if let Some(proxy) = proxy.as_deref() {
            crate::config::validate_proxy_url(proxy)
                .map_err(|_| "invalid proxy URL in configuration".to_string())?;
        }
        let proxy_url = proxy
            .as_deref()
            .map(parse_proxy_url)
            .transpose()
            .map_err(|error| format!("invalid proxy URL in configuration: {error}"))?;
        let client = Arc::new(build_http_client(
            "default",
            &outbound_http,
            &proxy_request,
            None,
        )?);
        let proxy_client = proxy_url
            .as_ref()
            .map(|proxy_url| {
                build_http_client("proxy", &outbound_http, &proxy_request, Some(proxy_url))
            })
            .transpose()?
            .map(Arc::new);

        Ok(HttpClientBundle {
            client,
            proxy_client,
            auxiliary_client: Arc::new(build_auxiliary_http_client(
                &outbound_http,
                &proxy_request,
                None,
            )?),
            auxiliary_proxy_client: proxy_url
                .as_ref()
                .map(|url| build_auxiliary_http_client(&outbound_http, &proxy_request, Some(url)))
                .transpose()?
                .map(Arc::new),
            outbound_http,
            proxy_request,
        })
    }

    #[cfg(test)]
    pub(crate) fn build_with_unvalidated_proxy_request_for_test(
        outbound_http: OutboundHttpConfig,
        proxy_request: ProxyRequestConfig,
    ) -> Result<HttpClientBundle, String> {
        outbound_http.validate()?;
        let client = Arc::new(build_http_client(
            "default",
            &outbound_http,
            &proxy_request,
            None,
        )?);
        Ok(HttpClientBundle {
            client,
            proxy_client: None,
            auxiliary_client: Arc::new(build_auxiliary_http_client(
                &outbound_http,
                &proxy_request,
                None,
            )?),
            auxiliary_proxy_client: None,
            outbound_http,
            proxy_request,
        })
    }

    #[cfg(test)]
    pub(crate) fn build_with_test_resolver(
        outbound_http: OutboundHttpConfig,
        proxy_request: ProxyRequestConfig,
        proxy: Option<String>,
        resolver: Arc<dyn reqwest::dns::Resolve>,
    ) -> Result<HttpClientBundle, String> {
        outbound_http.validate()?;
        proxy_request.validate()?;
        if let Some(proxy) = proxy.as_deref() {
            crate::config::validate_proxy_url(proxy)
                .map_err(|_| "invalid proxy URL in configuration".to_string())?;
        }
        let proxy_url = proxy
            .as_deref()
            .map(parse_proxy_url)
            .transpose()
            .map_err(|error| format!("invalid proxy URL in configuration: {error}"))?;
        let client = Arc::new(build_http_client_with_resolver(
            "default",
            &outbound_http,
            &proxy_request,
            None,
            Arc::clone(&resolver),
        )?);
        let proxy_client = proxy_url
            .as_ref()
            .map(|proxy_url| {
                build_http_client_with_resolver(
                    "proxy",
                    &outbound_http,
                    &proxy_request,
                    Some(proxy_url),
                    Arc::clone(&resolver),
                )
            })
            .transpose()?
            .map(Arc::new);

        Ok(HttpClientBundle {
            client,
            proxy_client,
            auxiliary_client: Arc::new(
                configured_http_client_builder("auxiliary", &outbound_http, &proxy_request, None)?
                    .retry(reqwest::retry::never())
                    .dns_resolver2(Arc::clone(&resolver))
                    .build()
                    .map_err(|_| "failed to build auxiliary client".to_string())?,
            ),
            auxiliary_proxy_client: proxy_url
                .as_ref()
                .map(|url| {
                    configured_http_client_builder(
                        "auxiliary-proxy",
                        &outbound_http,
                        &proxy_request,
                        Some(url),
                    )?
                    .retry(reqwest::retry::never())
                    .dns_resolver2(Arc::clone(&resolver))
                    .build()
                    .map_err(|_| "failed to build auxiliary proxy client".to_string())
                })
                .transpose()?
                .map(Arc::new),
            outbound_http,
            proxy_request,
        })
    }

    pub(crate) fn provider_client(
        &self,
        use_proxy: bool,
    ) -> Result<Arc<Client>, ProviderHttpClientError> {
        if !use_proxy {
            return Ok(Arc::clone(&self.client));
        }

        self.proxy_client
            .as_ref()
            .map(Arc::clone)
            .ok_or(ProviderHttpClientError::ProxyNotConfigured)
    }
}

pub struct AppInfra {
    model_discovery_admission: Arc<super::model_discovery::service::DirectoryAdmission>,
    http_clients: Arc<HttpClientBundle>,
    #[cfg(test)]
    provider_url_rewrite: Mutex<Option<(String, String)>>,
    request_cleanup_accepting: AtomicBool,
    request_cleanup_tasks: Mutex<Vec<tokio::task::JoinHandle<()>>>,
}

impl AppInfra {
    pub(crate) async fn new_with_config(
        outbound_http: OutboundHttpConfig,
        proxy_request: ProxyRequestConfig,
        proxy: Option<String>,
    ) -> Self {
        let http_clients = Arc::new(
            HttpClientBundle::build(outbound_http, proxy_request, proxy)
                .expect("failed to build initial HTTP client bundle"),
        );
        Self {
            http_clients,
            model_discovery_admission: Arc::new(
                super::model_discovery::service::DirectoryAdmission::default(),
            ),
            #[cfg(test)]
            provider_url_rewrite: Mutex::new(None),
            request_cleanup_accepting: AtomicBool::new(true),
            request_cleanup_tasks: Mutex::new(Vec::new()),
        }
    }

    #[cfg(test)]
    pub(crate) fn new_with_unvalidated_proxy_request_for_test(
        outbound_http: OutboundHttpConfig,
        proxy_request: ProxyRequestConfig,
    ) -> Self {
        let http_clients = Arc::new(
            HttpClientBundle::build_with_unvalidated_proxy_request_for_test(
                outbound_http,
                proxy_request,
            )
            .expect("failed to build test HTTP client bundle"),
        );
        Self {
            http_clients,
            model_discovery_admission: Arc::new(
                super::model_discovery::service::DirectoryAdmission::default(),
            ),
            provider_url_rewrite: Mutex::new(None),
            request_cleanup_accepting: AtomicBool::new(true),
            request_cleanup_tasks: Mutex::new(Vec::new()),
        }
    }

    pub(crate) async fn client_bundle(&self) -> Arc<HttpClientBundle> {
        Arc::clone(&self.http_clients)
    }

    pub(crate) fn model_discovery_admission(
        &self,
    ) -> &Arc<super::model_discovery::service::DirectoryAdmission> {
        &self.model_discovery_admission
    }

    #[cfg(test)]
    pub(crate) fn set_provider_url_rewrite_for_test(&self, from: &str, to: &str) {
        *self
            .provider_url_rewrite
            .lock()
            .expect("provider URL rewrite lock poisoned") = Some((
            from.trim_end_matches('/').to_string(),
            to.trim_end_matches('/').to_string(),
        ));
    }

    #[cfg(test)]
    pub(crate) fn rewrite_provider_url_for_test(&self, url: &str) -> String {
        let rewrite = self
            .provider_url_rewrite
            .lock()
            .expect("provider URL rewrite lock poisoned");
        let Some((from, to)) = rewrite.as_ref() else {
            return url.to_string();
        };
        url.strip_prefix(from)
            .map_or_else(|| url.to_string(), |suffix| format!("{to}{suffix}"))
    }

    pub(crate) async fn provider_client(
        &self,
        use_proxy: bool,
    ) -> Result<Arc<Client>, ProviderHttpClientError> {
        self.http_clients.provider_client(use_proxy)
    }

    pub(crate) async fn auxiliary_client(
        &self,
        use_proxy: bool,
    ) -> Result<Arc<Client>, ProviderHttpClientError> {
        // Auxiliary requests share the same direct/proxy transport selection,
        // while their total lifetime is enforced by auxiliary_http helpers.
        if use_proxy {
            self.http_clients
                .auxiliary_proxy_client
                .as_ref()
                .map(Arc::clone)
                .ok_or(ProviderHttpClientError::ProxyNotConfigured)
        } else {
            Ok(Arc::clone(&self.http_clients.auxiliary_client))
        }
    }

    pub(crate) fn auxiliary_total_timeout(&self) -> Duration {
        self.http_clients.outbound_http.auxiliary_total_timeout()
    }

    pub(crate) fn proxy_request_config(&self) -> &ProxyRequestConfig {
        &self.http_clients.proxy_request
    }

    pub(crate) fn spawn_background_task<F>(&self, future: F) -> tokio::task::JoinHandle<F::Output>
    where
        F: Future + Send + 'static,
        F::Output: Send + 'static,
    {
        tokio::spawn(future)
    }

    pub(crate) fn spawn_request_cleanup(&self, future: impl Future<Output = ()> + Send + 'static) {
        if !self.request_cleanup_accepting.load(Ordering::Acquire) {
            crate::error_event!("persistence.request_cleanup_rejected_after_close");
            return;
        }
        let handle = tokio::spawn(async move {
            if AssertUnwindSafe(future).catch_unwind().await.is_err() {
                crate::error_event!("persistence.request_cleanup_panicked");
            }
        });
        let mut tasks = self
            .request_cleanup_tasks
            .lock()
            .expect("request cleanup task registry lock poisoned");
        if !self.request_cleanup_accepting.load(Ordering::Acquire) {
            handle.abort();
            crate::error_event!("persistence.request_cleanup_rejected_after_close");
            return;
        }
        tasks.retain(|task| !task.is_finished());
        tasks.push(handle);
    }

    pub(crate) fn close_request_cleanup_admission(&self) {
        self.request_cleanup_accepting
            .store(false, Ordering::Release);
    }

    #[cfg(test)]
    pub(crate) async fn drain_request_cleanup_tasks(
        &self,
        overdue_after: Duration,
    ) -> RequestCleanupDrainReport {
        self.drain_request_cleanup_tasks_until(tokio::time::Instant::now() + overdue_after)
            .await
    }

    pub(crate) async fn drain_request_cleanup_tasks_until(
        &self,
        deadline: tokio::time::Instant,
    ) -> RequestCleanupDrainReport {
        self.close_request_cleanup_admission();
        let tasks = {
            let mut tasks = self
                .request_cleanup_tasks
                .lock()
                .expect("request cleanup task registry lock poisoned");
            std::mem::take(&mut *tasks)
        };
        let task_count = tasks.len();
        let mut report = RequestCleanupDrainReport::default();
        let mut retained = Vec::new();
        let mut tasks = tasks.into_iter();
        while let Some(mut task) = tasks.next() {
            let result = match tokio::time::timeout_at(deadline, &mut task).await {
                Ok(result) => result,
                Err(_) => {
                    task.abort();
                    report.aborted = report.aborted.saturating_add(1);
                    report.unfinished = report.unfinished.saturating_add(1);
                    retained.push(task);
                    for task in tasks {
                        task.abort();
                        report.aborted = report.aborted.saturating_add(1);
                        report.unfinished = report.unfinished.saturating_add(1);
                        retained.push(task);
                    }
                    report.timed_out = true;
                    crate::warn_event!(
                        "persistence.request_cleanup_drain_overdue",
                        unfinished = report.unfinished,
                    );
                    break;
                }
            };
            report.completed_count = report.completed_count.saturating_add(1);
            if let Err(_error) = result {
                crate::error_event!("persistence.request_cleanup_join_failed",);
            }
        }
        self.request_cleanup_tasks
            .lock()
            .expect("request cleanup task registry lock poisoned")
            .extend(retained);
        report.completed = !report.timed_out && report.completed_count == task_count;
        report
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct RequestCleanupDrainReport {
    pub(crate) completed: bool,
    pub(crate) timed_out: bool,
    pub(crate) completed_count: usize,
    pub(crate) aborted: usize,
    pub(crate) unfinished: usize,
}

fn duration_to_millis(duration: Duration) -> u64 {
    duration.as_millis().min(u64::MAX as u128) as u64
}

fn configured_http_client_builder(
    client_kind: &'static str,
    outbound_http: &OutboundHttpConfig,
    proxy_request_config: &ProxyRequestConfig,
    proxy_url: Option<&Url>,
) -> Result<reqwest::ClientBuilder, String> {
    let connect_timeout = outbound_http.connect_timeout();

    let mut builder = Client::builder()
        .connect_timeout(connect_timeout)
        .no_proxy()
        .no_gzip()
        .no_brotli()
        .no_deflate()
        .no_zstd()
        .redirect(redirect::Policy::none());

    if let Some(proxy_url) = proxy_url {
        let proxy = Proxy::all(proxy_url.clone())
            .map_err(|_| "invalid proxy URL in configuration".to_string())?;
        builder = builder.proxy(proxy);
    }

    crate::info_event!(
        "startup.http_client_built",
        client_kind = client_kind,
        use_proxy = proxy_url.is_some(),
        connect_timeout_ms = duration_to_millis(connect_timeout),
        auxiliary_total_timeout_ms = duration_to_millis(outbound_http.auxiliary_total_timeout()),
        request_send_timeout_ms = duration_to_millis(proxy_request_config.timeouts.request_send()),
        first_byte_timeout_ms = duration_to_millis(proxy_request_config.timeouts.first_byte()),
        response_idle_timeout_ms =
            duration_to_millis(proxy_request_config.timeouts.response_idle()),
        total_timeout_ms = duration_to_millis(proxy_request_config.timeouts.total()),
    );

    Ok(builder)
}

fn build_http_client(
    client_kind: &'static str,
    outbound_http: &OutboundHttpConfig,
    proxy_request_config: &ProxyRequestConfig,
    proxy_url: Option<&Url>,
) -> Result<Client, String> {
    configured_http_client_builder(client_kind, outbound_http, proxy_request_config, proxy_url)?
        .build()
        .map_err(|_| {
            if proxy_url.is_some() {
                "failed to build proxy reqwest client".to_string()
            } else {
                "failed to build default reqwest client".to_string()
            }
        })
}

fn build_auxiliary_http_client(
    outbound_http: &OutboundHttpConfig,
    proxy_request: &ProxyRequestConfig,
    proxy_url: Option<&Url>,
) -> Result<Client, String> {
    configured_http_client_builder("auxiliary", outbound_http, proxy_request, proxy_url)?
        .retry(reqwest::retry::never())
        .build()
        .map_err(|_| "failed to build auxiliary HTTP client".to_string())
}

#[cfg(test)]
fn build_http_client_with_resolver(
    client_kind: &'static str,
    outbound_http: &OutboundHttpConfig,
    proxy_request_config: &ProxyRequestConfig,
    proxy_url: Option<&Url>,
    resolver: Arc<dyn reqwest::dns::Resolve>,
) -> Result<Client, String> {
    configured_http_client_builder(client_kind, outbound_http, proxy_request_config, proxy_url)?
        .dns_resolver2(resolver)
        .build()
        .map_err(|_| {
            if proxy_url.is_some() {
                "failed to build proxy reqwest client".to_string()
            } else {
                "failed to build default reqwest client".to_string()
            }
        })
}

#[cfg(test)]
mod tests {
    use std::io::Write as _;
    use std::process::Command;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    use axum::{
        Router,
        body::Body,
        extract::{Path, State},
        http::{
            StatusCode,
            header::{CONTENT_ENCODING, LOCATION},
        },
        response::Response,
        routing::{any, get},
    };
    use flate2::{Compression, write::GzEncoder};
    use tokio::net::TcpListener;

    use super::*;
    use crate::proxy::runtime::transport::test_support::ControlledResolver;

    #[tokio::test(start_paused = true)]
    async fn cleanup_expired_deadline_aborts_retains_and_reaps_without_post_close_orphans() {
        let infra = AppInfra::new_with_config(
            OutboundHttpConfig::default(),
            ProxyRequestConfig::default(),
            None,
        )
        .await;
        infra.spawn_request_cleanup(async { std::future::pending::<()>().await });

        let report = infra
            .drain_request_cleanup_tasks_until(tokio::time::Instant::now())
            .await;
        assert!(!report.completed);
        assert!(report.timed_out);
        assert_eq!(report.completed_count, 0);
        assert_eq!(report.aborted, 1);
        assert_eq!(report.unfinished, 1);
        assert_eq!(
            infra
                .request_cleanup_tasks
                .lock()
                .expect("request cleanup registry should not poison")
                .len(),
            1
        );

        let post_close_polled = Arc::new(AtomicBool::new(false));
        infra.spawn_request_cleanup({
            let post_close_polled = Arc::clone(&post_close_polled);
            async move {
                post_close_polled.store(true, Ordering::Release);
            }
        });
        tokio::task::yield_now().await;
        assert!(!post_close_polled.load(Ordering::Acquire));

        let repeated = infra
            .drain_request_cleanup_tasks_until(tokio::time::Instant::now() + Duration::from_secs(1))
            .await;
        assert!(repeated.completed);
        assert_eq!(repeated.completed_count, 1);
        assert!(
            infra
                .request_cleanup_tasks
                .lock()
                .expect("request cleanup registry should not poison")
                .is_empty()
        );
    }

    #[test]
    fn http_client_bundle_rejects_invalid_proxy_url() {
        let err = match HttpClientBundle::build(
            OutboundHttpConfig::default(),
            ProxyRequestConfig::default(),
            Some("socks5://127.0.0.1:1080".to_string()),
        ) {
            Ok(_) => panic!("invalid proxy scheme should fail"),
            Err(err) => err,
        };

        assert!(err.contains("invalid proxy URL"));
        assert!(!err.contains("127.0.0.1"));
    }

    #[test]
    fn http_client_bundle_rejects_proxy_paths_queries_and_fragments_without_echoing_credentials() {
        for proxy in [
            "http://user:secret@proxy.example/gateway",
            "http://user:secret@proxy.example?region=cn",
            "http://user:secret@proxy.example#internal",
        ] {
            let err = match HttpClientBundle::build(
                OutboundHttpConfig::default(),
                ProxyRequestConfig::default(),
                Some(proxy.to_string()),
            ) {
                Ok(_) => panic!("ambiguous proxy URL should fail"),
                Err(error) => error,
            };
            assert!(err.contains("invalid proxy URL"));
            assert!(!err.contains("user"));
            assert!(!err.contains("secret"));
            assert!(!err.contains("proxy.example"));
        }
    }

    #[test]
    fn provider_client_fails_closed_when_proxy_is_required_but_unconfigured() {
        let bundle = HttpClientBundle::build(
            OutboundHttpConfig::default(),
            ProxyRequestConfig::default(),
            None,
        )
        .expect("default client bundle should build");

        assert!(bundle.provider_client(false).is_ok());
        assert_eq!(
            bundle
                .provider_client(true)
                .expect_err("proxy requirement must not fall back to direct"),
            ProviderHttpClientError::ProxyNotConfigured
        );
    }

    #[tokio::test]
    async fn test_only_dns_resolver_is_injected_without_changing_client_policy() {
        let resolver = Arc::new(ControlledResolver::immediate_failure());
        let bundle = HttpClientBundle::build_with_test_resolver(
            OutboundHttpConfig::default(),
            ProxyRequestConfig::default(),
            None,
            Arc::clone(&resolver) as Arc<dyn reqwest::dns::Resolve>,
        )
        .expect("test resolver client bundle should build");

        let error = bundle
            .client
            .get("http://r3-dns-failure.invalid/")
            .send()
            .await
            .expect_err("controlled DNS failure should fail before connecting");

        assert!(error.is_connect());
        assert_eq!(resolver.resolve_call_count(), 1);
    }

    async fn redirect_response(
        Path(status): Path<u16>,
        State(target): State<String>,
    ) -> Response<Body> {
        Response::builder()
            .status(StatusCode::from_u16(status).expect("test redirect status"))
            .header(LOCATION, target)
            .body(Body::from("redirect"))
            .expect("redirect response should build")
    }

    async fn target_response(State(hits): State<Arc<AtomicUsize>>) -> StatusCode {
        hits.fetch_add(1, Ordering::SeqCst);
        StatusCode::NO_CONTENT
    }

    async fn proxy_capture_response(State(hits): State<Arc<AtomicUsize>>) -> StatusCode {
        hits.fetch_add(1, Ordering::SeqCst);
        StatusCode::IM_A_TEAPOT
    }

    async fn gzip_response(State(encoded): State<Vec<u8>>) -> Response<Body> {
        Response::builder()
            .status(StatusCode::OK)
            .header(CONTENT_ENCODING, "gzip")
            .body(Body::from(encoded))
            .expect("gzip fixture response should build")
    }

    #[tokio::test]
    async fn shared_http_client_never_automatically_decodes_gzip() {
        let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
        encoder.write_all(b"encoded fixture").unwrap();
        let encoded = encoder.finish().unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let expected = encoded.clone();
        let task = tokio::spawn(async move {
            axum::serve(
                listener,
                Router::new()
                    .route("/gzip", get(gzip_response))
                    .with_state(encoded),
            )
            .await
            .unwrap();
        });

        let bundle = HttpClientBundle::build(
            OutboundHttpConfig::default(),
            ProxyRequestConfig::default(),
            None,
        )
        .unwrap();
        let response = bundle
            .client
            .get(format!("http://{address}/gzip"))
            .send()
            .await
            .unwrap();
        assert_eq!(response.headers().get(CONTENT_ENCODING).unwrap(), "gzip");
        assert_eq!(
            response.bytes().await.unwrap().as_ref(),
            expected.as_slice()
        );
        task.abort();
    }

    #[tokio::test]
    async fn shared_http_client_never_follows_any_redirect_status() {
        let target_hits = Arc::new(AtomicUsize::new(0));
        let target_listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("target listener should bind");
        let target_addr = target_listener.local_addr().expect("target address");
        let target_hits_server = Arc::clone(&target_hits);
        let target_task = tokio::spawn(async move {
            axum::serve(
                target_listener,
                Router::new()
                    .fallback(any(target_response))
                    .with_state(target_hits_server),
            )
            .await
            .expect("target server should run");
        });

        let redirect_listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("redirect listener should bind");
        let redirect_addr = redirect_listener.local_addr().expect("redirect address");
        let redirect_task = tokio::spawn(async move {
            axum::serve(
                redirect_listener,
                Router::new()
                    .route("/{status}", any(redirect_response))
                    .with_state(format!("http://{target_addr}/credential-capture")),
            )
            .await
            .expect("redirect server should run");
        });

        let bundle = HttpClientBundle::build(
            OutboundHttpConfig::default(),
            ProxyRequestConfig::default(),
            None,
        )
        .expect("client bundle should build");
        for status in [301, 302, 303, 307, 308] {
            let response = bundle
                .client
                .post(format!("http://{redirect_addr}/{status}"))
                .header("authorization", "Bearer provider-secret")
                .header("x-api-key", "provider-secret")
                .header("x-goog-api-key", "provider-secret")
                .body("provider-request-body")
                .send()
                .await
                .expect("redirect response should be returned without following");
            assert_eq!(response.status().as_u16(), status);
        }

        assert_eq!(target_hits.load(Ordering::SeqCst), 0);
        redirect_task.abort();
        target_task.abort();
    }

    #[tokio::test]
    async fn unavailable_configured_proxy_never_falls_back_to_direct_access() {
        let target_hits = Arc::new(AtomicUsize::new(0));
        let target_listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("target listener should bind");
        let target_addr = target_listener.local_addr().expect("target address");
        let target_hits_server = Arc::clone(&target_hits);
        let target_task = tokio::spawn(async move {
            axum::serve(
                target_listener,
                Router::new()
                    .fallback(any(target_response))
                    .with_state(target_hits_server),
            )
            .await
            .expect("target server should run");
        });

        let unavailable_proxy_listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("temporary proxy listener should bind");
        let unavailable_proxy_addr = unavailable_proxy_listener
            .local_addr()
            .expect("temporary proxy address");
        drop(unavailable_proxy_listener);

        let bundle = HttpClientBundle::build(
            OutboundHttpConfig::default(),
            ProxyRequestConfig::default(),
            Some(format!("http://{unavailable_proxy_addr}")),
        )
        .expect("proxy client bundle should build");
        let error = bundle
            .provider_client(true)
            .expect("configured proxy client should resolve")
            .get(format!("http://{target_addr}/must-not-be-reached"))
            .send()
            .await
            .expect_err("unavailable proxy should fail the request");

        assert!(error.is_connect());
        assert_eq!(target_hits.load(Ordering::SeqCst), 0);
        target_task.abort();
    }

    #[tokio::test]
    async fn r97_http_client_environment_proxy_child() {
        let Ok(target_url) = std::env::var("CYDER_R97_PROXY_CHILD_TARGET") else {
            return;
        };
        let explicit_proxy = std::env::var("CYDER_R97_PROXY_CHILD_EXPLICIT").ok();
        let bundle = HttpClientBundle::build(
            OutboundHttpConfig::default(),
            ProxyRequestConfig::default(),
            explicit_proxy.clone(),
        )
        .expect("child HTTP client bundle should build");
        let response = bundle
            .provider_client(explicit_proxy.is_some())
            .expect("child transport selection should resolve")
            .get(target_url)
            .send()
            .await
            .expect("child request should reach the configured transport");
        let expected = if explicit_proxy.is_some() {
            StatusCode::IM_A_TEAPOT
        } else {
            StatusCode::NO_CONTENT
        };
        assert_eq!(response.status(), expected);
    }

    async fn run_environment_proxy_child(
        target_url: String,
        environment_proxy_url: String,
        explicit_proxy_url: Option<String>,
    ) {
        let output = tokio::task::spawn_blocking(move || {
            let executable = std::env::current_exe().expect("test executable should resolve");
            let mut command = Command::new(executable);
            command
                .arg("service::infra::tests::r97_http_client_environment_proxy_child")
                .arg("--exact")
                .arg("--nocapture")
                .env("CYDER_R97_PROXY_CHILD_TARGET", target_url)
                .env_remove("CYDER_R97_PROXY_CHILD_EXPLICIT");
            for name in [
                "HTTP_PROXY",
                "http_proxy",
                "HTTPS_PROXY",
                "https_proxy",
                "ALL_PROXY",
                "all_proxy",
            ] {
                command.env(name, &environment_proxy_url);
            }
            command.env("NO_PROXY", "").env("no_proxy", "");
            if let Some(explicit_proxy_url) = explicit_proxy_url {
                command.env("CYDER_R97_PROXY_CHILD_EXPLICIT", explicit_proxy_url);
            }
            command.output().expect("proxy child process should run")
        })
        .await
        .expect("proxy child process task should join");

        assert!(
            output.status.success(),
            "proxy child failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(
            String::from_utf8_lossy(&output.stdout).contains("1 passed"),
            "proxy child must execute exactly one test"
        );
    }

    #[tokio::test]
    async fn r97_environment_proxy_variables_cannot_bypass_yaml_transport_selection() {
        let target_hits = Arc::new(AtomicUsize::new(0));
        let target_listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("direct target listener should bind");
        let target_address = target_listener.local_addr().expect("direct target address");
        let target_hits_server = Arc::clone(&target_hits);
        let target_task = tokio::spawn(async move {
            axum::serve(
                target_listener,
                Router::new()
                    .fallback(any(target_response))
                    .with_state(target_hits_server),
            )
            .await
            .expect("direct target should run");
        });

        let environment_proxy_hits = Arc::new(AtomicUsize::new(0));
        let environment_proxy_listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("environment proxy listener should bind");
        let environment_proxy_address = environment_proxy_listener
            .local_addr()
            .expect("environment proxy address");
        let environment_proxy_hits_server = Arc::clone(&environment_proxy_hits);
        let environment_proxy_task = tokio::spawn(async move {
            axum::serve(
                environment_proxy_listener,
                Router::new()
                    .fallback(any(proxy_capture_response))
                    .with_state(environment_proxy_hits_server),
            )
            .await
            .expect("environment proxy should run");
        });

        let explicit_proxy_hits = Arc::new(AtomicUsize::new(0));
        let explicit_proxy_listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("explicit proxy listener should bind");
        let explicit_proxy_address = explicit_proxy_listener
            .local_addr()
            .expect("explicit proxy address");
        let explicit_proxy_hits_server = Arc::clone(&explicit_proxy_hits);
        let explicit_proxy_task = tokio::spawn(async move {
            axum::serve(
                explicit_proxy_listener,
                Router::new()
                    .fallback(any(proxy_capture_response))
                    .with_state(explicit_proxy_hits_server),
            )
            .await
            .expect("explicit proxy should run");
        });

        let target_url = format!("http://{target_address}/provider-request");
        let environment_proxy_url = format!("http://{environment_proxy_address}");
        run_environment_proxy_child(target_url.clone(), environment_proxy_url.clone(), None).await;
        assert_eq!(target_hits.load(Ordering::SeqCst), 1);
        assert_eq!(environment_proxy_hits.load(Ordering::SeqCst), 0);
        assert_eq!(explicit_proxy_hits.load(Ordering::SeqCst), 0);

        run_environment_proxy_child(
            target_url,
            environment_proxy_url,
            Some(format!("http://{explicit_proxy_address}")),
        )
        .await;
        assert_eq!(target_hits.load(Ordering::SeqCst), 1);
        assert_eq!(environment_proxy_hits.load(Ordering::SeqCst), 0);
        assert_eq!(explicit_proxy_hits.load(Ordering::SeqCst), 1);

        explicit_proxy_task.abort();
        environment_proxy_task.abort();
        target_task.abort();
    }
}
