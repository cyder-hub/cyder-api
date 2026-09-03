use std::{
    pin::Pin,
    task::{Context, Poll},
};

use axum::{
    BoxError,
    body::{Body, HttpBody},
    response::Response,
};
use bytes::Bytes;
use hyper::body::{Frame, SizeHint};

use crate::service::lifecycle::ProxyRequestGuard;

pub(super) struct LifecycleBody<B> {
    inner: Pin<Box<B>>,
    guard: Option<ProxyRequestGuard>,
}

impl<B> LifecycleBody<B> {
    pub(super) fn new(inner: B, guard: ProxyRequestGuard) -> Self {
        Self {
            inner: Box::pin(inner),
            guard: Some(guard),
        }
    }

    fn complete(&mut self) {
        if let Some(guard) = self.guard.take() {
            guard.complete();
        }
    }
}

impl<B> HttpBody for LifecycleBody<B>
where
    B: HttpBody,
{
    type Data = B::Data;
    type Error = B::Error;

    fn poll_frame(
        self: Pin<&mut Self>,
        context: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Self::Data>, Self::Error>>> {
        let this = self.get_mut();
        let result = this.inner.as_mut().poll_frame(context);
        if matches!(&result, Poll::Ready(None) | Poll::Ready(Some(Err(_)))) {
            this.complete();
        }
        result
    }

    fn is_end_stream(&self) -> bool {
        self.inner.as_ref().is_end_stream()
    }

    fn size_hint(&self) -> SizeHint {
        self.inner.as_ref().size_hint()
    }
}

impl<B> Drop for LifecycleBody<B> {
    fn drop(&mut self) {
        self.complete();
    }
}

pub(super) fn guard_response_body<B>(
    response: Response<B>,
    guard: ProxyRequestGuard,
) -> Response<Body>
where
    B: HttpBody<Data = Bytes> + Send + 'static,
    B::Error: Into<BoxError>,
{
    let (parts, body) = response.into_parts();
    Response::from_parts(parts, Body::new(LifecycleBody::new(body, guard)))
}

#[cfg(test)]
mod tests {
    use std::{
        collections::VecDeque, convert::Infallible, error::Error, fmt, future::poll_fn, sync::Arc,
    };

    use axum::http::{HeaderMap, HeaderValue, Response, StatusCode};

    use super::*;
    use crate::{
        config::ShutdownConfig,
        service::lifecycle::{AppLifecycle, WorkerPolicy},
    };

    #[derive(Debug, PartialEq, Eq)]
    struct TestBodyError;

    impl fmt::Display for TestBodyError {
        fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
            formatter.write_str("test body error")
        }
    }

    impl Error for TestBodyError {}

    struct TestBody<E> {
        frames: VecDeque<Result<Frame<Bytes>, E>>,
        size_hint: SizeHint,
    }

    impl<E> TestBody<E> {
        fn new(frames: impl IntoIterator<Item = Result<Frame<Bytes>, E>>, exact: u64) -> Self {
            Self {
                frames: frames.into_iter().collect(),
                size_hint: SizeHint::with_exact(exact),
            }
        }
    }

    impl<E: Unpin> HttpBody for TestBody<E> {
        type Data = Bytes;
        type Error = E;

        fn poll_frame(
            mut self: Pin<&mut Self>,
            _context: &mut Context<'_>,
        ) -> Poll<Option<Result<Frame<Self::Data>, Self::Error>>> {
            Poll::Ready(self.frames.pop_front())
        }

        fn is_end_stream(&self) -> bool {
            self.frames.is_empty()
        }

        fn size_hint(&self) -> SizeHint {
            self.size_hint.clone()
        }
    }

    fn lifecycle() -> Arc<AppLifecycle> {
        Arc::new(AppLifecycle::new(
            WorkerPolicy::default(),
            ShutdownConfig::default(),
        ))
    }

    #[tokio::test]
    async fn eof_preserves_response_parts_data_trailers_and_size_hint_then_completes_once() {
        #[derive(Clone, Debug, PartialEq, Eq)]
        struct Marker;

        let lifecycle = lifecycle();
        let guard = lifecycle.register_proxy_request().unwrap();
        let mut trailers = HeaderMap::new();
        trailers.insert("x-stream-trailer", HeaderValue::from_static("done"));
        let response = Response::builder()
            .status(StatusCode::PARTIAL_CONTENT)
            .header("x-response-marker", "preserved")
            .extension(Marker)
            .body(TestBody::<Infallible>::new(
                [
                    Ok(Frame::data(Bytes::from_static(b"payload"))),
                    Ok(Frame::trailers(trailers)),
                ],
                7,
            ))
            .unwrap();
        let response = guard_response_body(response, guard);
        assert_eq!(response.status(), StatusCode::PARTIAL_CONTENT);
        assert_eq!(response.headers()["x-response-marker"], "preserved");
        assert_eq!(response.extensions().get::<Marker>(), Some(&Marker));
        assert_eq!(response.body().size_hint().exact(), Some(7));
        assert_eq!(lifecycle.lifecycle_snapshot().proxy_requests.active, 1);

        let mut body = Box::pin(response.into_body());
        let data = poll_fn(|context| body.as_mut().poll_frame(context))
            .await
            .expect("data frame should exist")
            .expect("data frame should succeed")
            .into_data()
            .expect("first frame should be data");
        assert_eq!(data, Bytes::from_static(b"payload"));
        assert_eq!(lifecycle.lifecycle_snapshot().proxy_requests.active, 1);

        let trailers = poll_fn(|context| body.as_mut().poll_frame(context))
            .await
            .expect("trailer frame should exist")
            .expect("trailer frame should succeed")
            .into_trailers()
            .expect("second frame should be trailers");
        assert_eq!(trailers["x-stream-trailer"], "done");
        assert_eq!(lifecycle.lifecycle_snapshot().proxy_requests.active, 1);

        assert!(
            poll_fn(|context| body.as_mut().poll_frame(context))
                .await
                .is_none()
        );
        assert_eq!(lifecycle.lifecycle_snapshot().proxy_requests.active, 0);
        drop(body);
        assert_eq!(lifecycle.lifecycle_snapshot().proxy_requests.active, 0);
    }

    #[tokio::test]
    async fn body_error_is_propagated_and_completes_registration() {
        let lifecycle = lifecycle();
        let guard = lifecycle.register_proxy_request().unwrap();
        let mut body = Box::pin(LifecycleBody::new(
            TestBody::new([Err(TestBodyError)], 0),
            guard,
        ));

        let error = poll_fn(|context| body.as_mut().poll_frame(context))
            .await
            .expect("error frame should exist")
            .expect_err("body error must propagate unchanged");
        assert_eq!(error, TestBodyError);
        assert_eq!(lifecycle.lifecycle_snapshot().proxy_requests.active, 0);
    }

    #[test]
    fn unpolled_body_drop_completes_registration_once() {
        let lifecycle = lifecycle();
        let guard = lifecycle.register_proxy_request().unwrap();
        let body = LifecycleBody::new(
            TestBody::<Infallible>::new([Ok(Frame::data(Bytes::from_static(b"late")))], 4),
            guard,
        );
        assert_eq!(lifecycle.lifecycle_snapshot().proxy_requests.active, 1);
        drop(body);
        assert_eq!(lifecycle.lifecycle_snapshot().proxy_requests.active, 0);
    }
}
