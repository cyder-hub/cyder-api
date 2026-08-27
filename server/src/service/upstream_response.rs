use crate::domain::request_evidence::ArtifactFailureCodeV4;
use std::io::{self, Write};

use bytes::{Bytes, BytesMut};
use flate2::write::MultiGzDecoder;
use futures::StreamExt;
use reqwest::{
    Response,
    header::{
        ACCEPT_ENCODING, CONTENT_ENCODING, CONTENT_LENGTH, CONTENT_TYPE, HeaderMap, HeaderValue,
    },
};
use thiserror::Error;
use tokio::time::{Duration, Instant, timeout_at};

use crate::{
    config::NonStreamResponseConfig,
    proxy::TimeoutPhase,
    service::artifact::{ArtifactPlaintextReservation, ArtifactStore},
};

const MAX_CONTENT_TYPE_BYTES: usize = 256;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum UpstreamContentEncoding {
    Identity,
    Gzip,
}

impl UpstreamContentEncoding {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Identity => "identity",
            Self::Gzip => "gzip",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum UpstreamHttpErrorKind {
    Timeout,
    Connect,
    Body,
    Decode,
    Request,
    Status,
    Other,
}

impl UpstreamHttpErrorKind {
    pub(crate) fn from_reqwest(error: &reqwest::Error) -> Self {
        if error.is_timeout() {
            Self::Timeout
        } else if error.is_connect() {
            Self::Connect
        } else if error.is_body() {
            Self::Body
        } else if error.is_decode() {
            Self::Decode
        } else if error.is_request() {
            Self::Request
        } else if error.status().is_some() {
            Self::Status
        } else {
            Self::Other
        }
    }

    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Timeout => "timeout",
            Self::Connect => "connect",
            Self::Body => "body",
            Self::Decode => "decode",
            Self::Request => "request",
            Self::Status => "status",
            Self::Other => "other",
        }
    }
}

#[cfg(test)]
pub(crate) fn safe_http_error_message(context: &'static str, error: &reqwest::Error) -> String {
    format!(
        "{context} ({})",
        UpstreamHttpErrorKind::from_reqwest(error).as_str()
    )
}

pub(crate) fn apply_upstream_accept_encoding(headers: &mut HeaderMap, is_stream: bool) {
    let value = if is_stream {
        HeaderValue::from_static("identity")
    } else {
        HeaderValue::from_static("gzip, identity")
    };
    headers.insert(ACCEPT_ENCODING, value);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ResponseBodyLimitKind {
    Raw,
    Decoded,
}

impl ResponseBodyLimitKind {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Raw => "raw",
            Self::Decoded => "decoded",
        }
    }
}

#[derive(Debug)]
pub(crate) struct CompleteResponseBody {
    pub(crate) bytes: Bytes,
    pub(crate) raw_bytes: usize,
    pub(crate) decoded_bytes: usize,
    pub(crate) encoding: UpstreamContentEncoding,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ResponseBodyReadTimeouts {
    pub(crate) first_byte: Duration,
    pub(crate) response_idle: Duration,
}

impl ResponseBodyReadTimeouts {
    fn for_next_chunk(self, saw_nonempty_chunk: bool) -> (Duration, TimeoutPhase) {
        if saw_nonempty_chunk {
            (self.response_idle, TimeoutPhase::ResponseIdle)
        } else {
            (self.first_byte, TimeoutPhase::FirstByte)
        }
    }
}

pub(crate) struct CapturedErrorBody {
    pub(crate) captured: Bytes,
    pub(crate) raw_bytes: usize,
    pub(crate) decoded_bytes: usize,
    pub(crate) encoding: UpstreamContentEncoding,
    pub(crate) truncated: bool,
    pub(crate) hard_limit_reached: Option<ResponseBodyLimitKind>,
    pub(crate) artifact: UpstreamResponseArtifactBody,
}

pub(crate) enum UpstreamResponseArtifactBody {
    Complete {
        bytes: Bytes,
        plaintext_reservation: ArtifactPlaintextReservation,
    },
    Failed {
        failure_code: ArtifactFailureCodeV4,
        original_size_bytes: Option<i64>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct NormalizedContentType {
    pub(crate) essence: String,
    pub(crate) value: String,
}

#[derive(Clone, Debug, Error, PartialEq, Eq)]
pub(crate) enum UpstreamResponseReadError {
    #[error("upstream response timed out during {phase:?}")]
    Timeout { phase: TimeoutPhase },
    #[error("upstream response Content-Encoding is invalid or unsupported")]
    InvalidContentEncoding,
    #[error("upstream response Content-Length is invalid or conflicting")]
    InvalidContentLength,
    #[error(
        "upstream raw response body exceeded {limit_bytes} bytes (observed at least {observed_bytes})"
    )]
    RawBodyLimitExceeded {
        limit_bytes: usize,
        observed_bytes: usize,
    },
    #[error(
        "upstream decoded response body exceeded {limit_bytes} bytes (observed at least {observed_bytes})"
    )]
    DecodedBodyLimitExceeded {
        limit_bytes: usize,
        observed_bytes: usize,
    },
    #[error("upstream gzip response body is truncated, corrupt, or has trailing data")]
    InvalidGzip,
    #[error("upstream response transport failed ({kind})")]
    Transport { kind: &'static str },
}

impl UpstreamResponseReadError {
    fn transport(error: &reqwest::Error) -> Self {
        Self::Transport {
            kind: UpstreamHttpErrorKind::from_reqwest(error).as_str(),
        }
    }

    pub(crate) fn is_timeout(&self) -> bool {
        match self {
            Self::Timeout { .. } => true,
            Self::Transport { kind } => *kind == UpstreamHttpErrorKind::Timeout.as_str(),
            _ => false,
        }
    }

    pub(crate) fn timeout_phase(&self) -> Option<TimeoutPhase> {
        match self {
            Self::Timeout { phase } => Some(*phase),
            _ => None,
        }
    }

    pub(crate) const fn artifact_failure_code(&self) -> ArtifactFailureCodeV4 {
        match self {
            Self::InvalidContentEncoding | Self::InvalidGzip => {
                ArtifactFailureCodeV4::BodyDecodeFailed
            }
            Self::RawBodyLimitExceeded { .. } | Self::DecodedBodyLimitExceeded { .. } => {
                ArtifactFailureCodeV4::BodyLimitExceeded
            }
            Self::Timeout { .. } | Self::InvalidContentLength | Self::Transport { .. } => {
                ArtifactFailureCodeV4::BodyReadFailed
            }
        }
    }
}

pub(crate) fn parse_content_encoding(
    headers: &HeaderMap,
) -> Result<UpstreamContentEncoding, UpstreamResponseReadError> {
    let values = headers.get_all(CONTENT_ENCODING);
    let mut iter = values.iter();
    let Some(value) = iter.next() else {
        return Ok(UpstreamContentEncoding::Identity);
    };
    if iter.next().is_some() {
        return Err(UpstreamResponseReadError::InvalidContentEncoding);
    }

    let token = value
        .to_str()
        .map_err(|_| UpstreamResponseReadError::InvalidContentEncoding)?
        .trim();
    if token.is_empty() || token.contains(',') {
        return Err(UpstreamResponseReadError::InvalidContentEncoding);
    }
    if token.eq_ignore_ascii_case("identity") {
        Ok(UpstreamContentEncoding::Identity)
    } else if token.eq_ignore_ascii_case("gzip") {
        Ok(UpstreamContentEncoding::Gzip)
    } else {
        Err(UpstreamResponseReadError::InvalidContentEncoding)
    }
}

pub(crate) fn normalize_content_type(headers: &HeaderMap) -> Option<NormalizedContentType> {
    let values = headers.get_all(CONTENT_TYPE);
    let mut iter = values.iter();
    let value = iter.next()?;
    if iter.next().is_some() {
        return None;
    }
    let raw = value.to_str().ok()?.trim();
    if raw.is_empty() || raw.len() > MAX_CONTENT_TYPE_BYTES {
        return None;
    }

    let parsed = raw.parse::<mime::Mime>().ok()?;
    let essence = parsed.essence_str().to_ascii_lowercase();
    let preserve_utf8 = parsed
        .params()
        .filter(|(name, _)| *name == mime::CHARSET)
        .all(|(_, value)| value.as_str().eq_ignore_ascii_case("utf-8"))
        && parsed.params().any(|(name, _)| name == mime::CHARSET);
    let value = if preserve_utf8 {
        format!("{essence}; charset=utf-8")
    } else {
        essence.clone()
    };
    Some(NormalizedContentType { essence, value })
}

pub(crate) async fn read_complete_response_body(
    response: Response,
    limits: &NonStreamResponseConfig,
) -> Result<CompleteResponseBody, UpstreamResponseReadError> {
    read_complete_response_body_with_timeouts(response, limits, None, |_, _, _| {}).await
}

pub(crate) async fn read_complete_response_body_with_timeouts<F>(
    response: Response,
    limits: &NonStreamResponseConfig,
    read_timeouts: Option<ResponseBodyReadTimeouts>,
    mut observe_chunk: F,
) -> Result<CompleteResponseBody, UpstreamResponseReadError>
where
    F: FnMut(&Bytes, Instant, Instant) + Send,
{
    let encoding = parse_content_encoding(response.headers())?;
    let declared_content_length = parse_content_length(response.headers())?;
    if let Some(content_length) = declared_content_length {
        if content_length > limits.raw_body_limit_bytes {
            return Err(UpstreamResponseReadError::RawBodyLimitExceeded {
                limit_bytes: limits.raw_body_limit_bytes,
                observed_bytes: content_length,
            });
        }
    }

    match read_response_body(
        response,
        limits,
        usize::MAX,
        false,
        encoding,
        declared_content_length,
        None,
        read_timeouts,
        &mut observe_chunk,
    )
    .await?
    {
        ReadBodyOutcome::Complete(body) => Ok(body),
        ReadBodyOutcome::Captured(_) => unreachable!("complete mode must return a complete body"),
    }
}

#[cfg(test)]
pub(crate) async fn capture_error_response_body(
    response: Response,
    limits: &NonStreamResponseConfig,
    disclosure_limit: usize,
    artifact_store: &dyn ArtifactStore,
) -> Result<CapturedErrorBody, UpstreamResponseReadError> {
    capture_error_response_body_with_timeouts(
        response,
        limits,
        disclosure_limit,
        artifact_store,
        None,
        |_, _, _| {},
    )
    .await
}

pub(crate) async fn capture_error_response_body_with_timeouts<F>(
    response: Response,
    limits: &NonStreamResponseConfig,
    disclosure_limit: usize,
    artifact_store: &dyn ArtifactStore,
    read_timeouts: Option<ResponseBodyReadTimeouts>,
    mut observe_chunk: F,
) -> Result<CapturedErrorBody, UpstreamResponseReadError>
where
    F: FnMut(&Bytes, Instant, Instant) + Send,
{
    let encoding = parse_content_encoding(response.headers())?;
    let declared_content_length = parse_content_length(response.headers())?;
    let reservation_bytes = match (encoding, declared_content_length) {
        (UpstreamContentEncoding::Identity, Some(content_length)) => content_length,
        _ => limits.decoded_body_limit_bytes,
    };
    let artifact_retention = match artifact_store.try_reserve_plaintext(reservation_bytes) {
        Ok(reservation) => ErrorBodyArtifactRetention::Reserved(reservation),
        Err(failure_code) => ErrorBodyArtifactRetention::Unavailable(failure_code),
    };
    match read_response_body(
        response,
        limits,
        disclosure_limit,
        true,
        encoding,
        declared_content_length,
        Some(artifact_retention),
        read_timeouts,
        &mut observe_chunk,
    )
    .await?
    {
        ReadBodyOutcome::Captured(body) => Ok(body),
        ReadBodyOutcome::Complete(_) => unreachable!("capture mode must return a captured body"),
    }
}

enum ReadBodyOutcome {
    Complete(CompleteResponseBody),
    Captured(CapturedErrorBody),
}

enum ErrorBodyArtifactRetention {
    Reserved(ArtifactPlaintextReservation),
    Unavailable(ArtifactFailureCodeV4),
}

async fn read_response_body(
    response: Response,
    limits: &NonStreamResponseConfig,
    capture_limit: usize,
    capture_mode: bool,
    encoding: UpstreamContentEncoding,
    declared_content_length: Option<usize>,
    artifact_retention: Option<ErrorBodyArtifactRetention>,
    read_timeouts: Option<ResponseBodyReadTimeouts>,
    observe_chunk: &mut (dyn FnMut(&Bytes, Instant, Instant) + Send),
) -> Result<ReadBodyOutcome, UpstreamResponseReadError> {
    let retain_complete_artifact = matches!(
        artifact_retention,
        Some(ErrorBodyArtifactRetention::Reserved(_))
    );
    let collector_capture_limit = if retain_complete_artifact {
        limits.decoded_body_limit_bytes
    } else {
        capture_limit
    };
    let collector = DecodedCollector::new(limits.decoded_body_limit_bytes, collector_capture_limit);
    let mut decoder = ResponseDecoder::new(encoding, collector);
    let mut raw_bytes = 0usize;
    let mut stream = response.bytes_stream();

    let mut saw_nonempty_chunk = false;
    let mut active_wait_deadline = None;
    loop {
        let wait_started_at = Instant::now();
        let next_chunk = stream.next();
        let chunk = match read_timeouts {
            Some(timeouts) => {
                let (duration, phase) = timeouts.for_next_chunk(saw_nonempty_chunk);
                let deadline =
                    *active_wait_deadline.get_or_insert_with(|| wait_started_at + duration);
                match timeout_at(deadline, next_chunk).await {
                    Ok(Some(chunk)) => chunk,
                    Ok(None) => break,
                    Err(_) => return Err(UpstreamResponseReadError::Timeout { phase }),
                }
            }
            None => match next_chunk.await {
                Some(chunk) => chunk,
                None => break,
            },
        };
        let chunk = chunk.map_err(|error| UpstreamResponseReadError::transport(&error))?;
        let received_at = Instant::now();
        observe_chunk(&chunk, wait_started_at, received_at);
        if !chunk.is_empty() {
            saw_nonempty_chunk = true;
            active_wait_deadline = None;
        }
        if let Some(declared_content_length) = declared_content_length {
            let remaining_declared = declared_content_length.saturating_sub(raw_bytes);
            if chunk.len() > remaining_declared {
                return Err(UpstreamResponseReadError::InvalidContentLength);
            }
        }
        let remaining_raw = limits.raw_body_limit_bytes.saturating_sub(raw_bytes);
        if chunk.len() > remaining_raw {
            if !capture_mode {
                return Err(UpstreamResponseReadError::RawBodyLimitExceeded {
                    limit_bytes: limits.raw_body_limit_bytes,
                    observed_bytes: limits.raw_body_limit_bytes.saturating_add(1),
                });
            }
            if remaining_raw > 0 {
                match decoder.write_all(&chunk[..remaining_raw]) {
                    Ok(()) => {}
                    Err(DecodeFailure::DecodedLimit) => {
                        return Ok(ReadBodyOutcome::Captured(captured_from_decoder(
                            &decoder,
                            raw_bytes.saturating_add(chunk.len()),
                            encoding,
                            capture_limit,
                            Some(ResponseBodyLimitKind::Decoded),
                        )));
                    }
                    Err(DecodeFailure::InvalidGzip) => {
                        return Err(UpstreamResponseReadError::InvalidGzip);
                    }
                }
            }
            return Ok(ReadBodyOutcome::Captured(captured_from_decoder(
                &decoder,
                limits.raw_body_limit_bytes.saturating_add(1),
                encoding,
                capture_limit,
                Some(ResponseBodyLimitKind::Raw),
            )));
        }

        raw_bytes = raw_bytes.saturating_add(chunk.len());
        match decoder.write_all(&chunk) {
            Ok(()) => {}
            Err(DecodeFailure::DecodedLimit) if capture_mode => {
                return Ok(ReadBodyOutcome::Captured(captured_from_decoder(
                    &decoder,
                    raw_bytes,
                    encoding,
                    capture_limit,
                    Some(ResponseBodyLimitKind::Decoded),
                )));
            }
            Err(DecodeFailure::DecodedLimit) => {
                return Err(UpstreamResponseReadError::DecodedBodyLimitExceeded {
                    limit_bytes: limits.decoded_body_limit_bytes,
                    observed_bytes: limits.decoded_body_limit_bytes.saturating_add(1),
                });
            }
            Err(DecodeFailure::InvalidGzip) => {
                return Err(UpstreamResponseReadError::InvalidGzip);
            }
        }
    }

    let finished = decoder.finish();
    if let Some(declared_content_length) = declared_content_length
        && raw_bytes != declared_content_length
    {
        return Err(UpstreamResponseReadError::InvalidContentLength);
    }
    match finished {
        Ok(collector) => {
            if capture_mode {
                let decoded_bytes = collector.decoded_bytes;
                let retained = collector.bytes.freeze();
                let captured_len = retained.len().min(capture_limit);
                let captured = retained.slice(..captured_len);
                let artifact = match artifact_retention
                    .expect("capture mode must define Artifact retention")
                {
                    ErrorBodyArtifactRetention::Reserved(mut reservation) => {
                        reservation
                            .shrink_to(decoded_bytes)
                            .expect("decoded Body cannot exceed its validated reservation");
                        UpstreamResponseArtifactBody::Complete {
                            bytes: retained,
                            plaintext_reservation: reservation,
                        }
                    }
                    ErrorBodyArtifactRetention::Unavailable(failure_code) => {
                        UpstreamResponseArtifactBody::Failed {
                            failure_code,
                            original_size_bytes: i64::try_from(decoded_bytes).ok(),
                        }
                    }
                };
                Ok(ReadBodyOutcome::Captured(CapturedErrorBody {
                    truncated: decoded_bytes > capture_limit,
                    captured,
                    raw_bytes,
                    decoded_bytes,
                    encoding,
                    hard_limit_reached: None,
                    artifact,
                }))
            } else {
                let decoded_bytes = collector.decoded_bytes;
                Ok(ReadBodyOutcome::Complete(CompleteResponseBody {
                    bytes: collector.bytes.freeze(),
                    raw_bytes,
                    decoded_bytes,
                    encoding,
                }))
            }
        }
        Err(DecodeFailure::DecodedLimit) if capture_mode => {
            Ok(ReadBodyOutcome::Captured(captured_from_decoder(
                &decoder,
                raw_bytes,
                encoding,
                capture_limit,
                Some(ResponseBodyLimitKind::Decoded),
            )))
        }
        Err(DecodeFailure::DecodedLimit) => {
            Err(UpstreamResponseReadError::DecodedBodyLimitExceeded {
                limit_bytes: limits.decoded_body_limit_bytes,
                observed_bytes: limits.decoded_body_limit_bytes.saturating_add(1),
            })
        }
        Err(DecodeFailure::InvalidGzip) => Err(UpstreamResponseReadError::InvalidGzip),
    }
}

fn captured_from_decoder(
    decoder: &ResponseDecoder,
    raw_bytes: usize,
    encoding: UpstreamContentEncoding,
    disclosure_limit: usize,
    hard_limit_reached: Option<ResponseBodyLimitKind>,
) -> CapturedErrorBody {
    let collector = decoder.collector();
    let captured_bytes = collector.bytes.len().min(disclosure_limit);
    CapturedErrorBody {
        captured: Bytes::copy_from_slice(&collector.bytes[..captured_bytes]),
        raw_bytes,
        decoded_bytes: collector.decoded_bytes,
        encoding,
        truncated: true,
        hard_limit_reached,
        artifact: UpstreamResponseArtifactBody::Failed {
            failure_code: ArtifactFailureCodeV4::BodyLimitExceeded,
            original_size_bytes: None,
        },
    }
}

fn parse_content_length(headers: &HeaderMap) -> Result<Option<usize>, UpstreamResponseReadError> {
    let mut parsed = None;
    for value in headers.get_all(CONTENT_LENGTH) {
        let raw = value
            .to_str()
            .map_err(|_| UpstreamResponseReadError::InvalidContentLength)?;
        for item in raw.split(',') {
            let item = item.trim();
            if item.is_empty() || !item.bytes().all(|byte| byte.is_ascii_digit()) {
                return Err(UpstreamResponseReadError::InvalidContentLength);
            }
            let current = item
                .parse::<usize>()
                .map_err(|_| UpstreamResponseReadError::InvalidContentLength)?;
            if let Some(previous) = parsed {
                if previous != current {
                    return Err(UpstreamResponseReadError::InvalidContentLength);
                }
            } else {
                parsed = Some(current);
            }
        }
    }
    Ok(parsed)
}

struct DecodedCollector {
    bytes: BytesMut,
    decoded_bytes: usize,
    decoded_limit: usize,
    capture_limit: usize,
    limit_reached: bool,
}

impl DecodedCollector {
    fn new(decoded_limit: usize, capture_limit: usize) -> Self {
        Self {
            bytes: BytesMut::new(),
            decoded_bytes: 0,
            decoded_limit,
            capture_limit,
            limit_reached: false,
        }
    }
}

impl Write for DecodedCollector {
    fn write(&mut self, input: &[u8]) -> io::Result<usize> {
        if input.is_empty() {
            return Ok(0);
        }
        let remaining = self.decoded_limit.saturating_sub(self.decoded_bytes);
        let accepted = input.len().min(remaining);
        let capture_remaining = self.capture_limit.saturating_sub(self.bytes.len());
        let captured = accepted.min(capture_remaining);
        self.bytes.extend_from_slice(&input[..captured]);
        self.decoded_bytes = self.decoded_bytes.saturating_add(accepted);
        if accepted < input.len() {
            self.decoded_bytes = self.decoded_limit.saturating_add(1);
            self.limit_reached = true;
            return Err(io::Error::other("decoded response body limit reached"));
        }
        Ok(accepted)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

enum ResponseDecoder {
    Identity(DecodedCollector),
    Gzip(MultiGzDecoder<DecodedCollector>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DecodeFailure {
    DecodedLimit,
    InvalidGzip,
}

impl ResponseDecoder {
    fn new(encoding: UpstreamContentEncoding, collector: DecodedCollector) -> Self {
        match encoding {
            UpstreamContentEncoding::Identity => Self::Identity(collector),
            UpstreamContentEncoding::Gzip => Self::Gzip(MultiGzDecoder::new(collector)),
        }
    }

    fn collector(&self) -> &DecodedCollector {
        match self {
            Self::Identity(collector) => collector,
            Self::Gzip(decoder) => decoder.get_ref(),
        }
    }

    fn write_all(&mut self, input: &[u8]) -> Result<(), DecodeFailure> {
        let result = match self {
            Self::Identity(collector) => collector.write_all(input),
            Self::Gzip(decoder) => decoder.write_all(input),
        };
        result.map_err(|_| {
            if self.collector().limit_reached {
                DecodeFailure::DecodedLimit
            } else {
                DecodeFailure::InvalidGzip
            }
        })
    }

    fn finish(&mut self) -> Result<DecodedCollector, DecodeFailure> {
        match self {
            Self::Identity(_) => {
                let Self::Identity(collector) =
                    std::mem::replace(self, Self::Identity(DecodedCollector::new(0, 0)))
                else {
                    unreachable!()
                };
                Ok(collector)
            }
            Self::Gzip(decoder) => {
                if decoder.try_finish().is_err() {
                    return Err(if decoder.get_ref().limit_reached {
                        DecodeFailure::DecodedLimit
                    } else {
                        DecodeFailure::InvalidGzip
                    });
                }
                let Self::Gzip(decoder) =
                    std::mem::replace(self, Self::Identity(DecodedCollector::new(0, 0)))
                else {
                    unreachable!()
                };
                decoder.finish().map_err(|_| DecodeFailure::InvalidGzip)
            }
        }
    }
}

#[cfg(test)]
mod tests;
