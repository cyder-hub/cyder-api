use std::fmt::{self, Write};
use std::{future::Future, sync::Arc};

use chrono::{DateTime, Local, SecondsFormat};
use log::{Level, LevelFilter, Log, Metadata, Record};

use crate::proxy::{ProxyError, ProxyLogLevel};

mod contract;
#[cfg(test)]
mod test_observer;

pub(crate) use contract::{
    RequestCompletionError, RequestCompletionFacts, RequestObservationContext,
    StructuredEventLevel, downstream_protocol_name, upstream_protocol_name,
};
#[cfg(test)]
pub(crate) use test_observer::TestEventObserver;

pub const THIRD_PARTY_DEBUG_ENV: &str = "CYDER_LOG_THIRD_PARTY_DEBUG";

static LOGGER: LocalLogger = LocalLogger;

tokio::task_local! {
    static REQUEST_OBSERVATION_SCOPE: Arc<RequestObservationContext>;
}

fn event_message(event: &str) -> EventMessage {
    EventMessage::new(event)
}

pub(crate) async fn with_request_observation_scope<F>(
    observation: Arc<RequestObservationContext>,
    future: F,
) -> F::Output
where
    F: Future,
{
    REQUEST_OBSERVATION_SCOPE.scope(observation, future).await
}

#[doc(hidden)]
pub fn event_message_with_fields(event: &str, fields: &[(&str, Option<String>)]) -> EventMessage {
    if let Ok(observation) = REQUEST_OBSERVATION_SCOPE.try_with(Arc::clone) {
        return event_message_with_context(Some(&observation), event, fields);
    }

    event_message_with_identity_fields(Vec::new(), event, fields)
}

fn event_message_with_context(
    observation: Option<&RequestObservationContext>,
    event: &str,
    fields: &[(&str, Option<String>)],
) -> EventMessage {
    event_message_with_identity_fields(
        observation
            .map(RequestObservationContext::identity_fields)
            .unwrap_or_default(),
        event,
        fields,
    )
}

fn event_message_with_identity_fields(
    identity_fields: Vec<(&'static str, String)>,
    event: &str,
    fields: &[(&str, Option<String>)],
) -> EventMessage {
    if let Some(duplicate_key) = duplicate_field_key(fields) {
        return rejected_event_message(event, duplicate_key);
    }

    let mut message = event_message(event);
    for (identity_key, identity_value) in identity_fields {
        let explicit_value = fields
            .iter()
            .find_map(|(key, value)| (*key == identity_key).then_some(value))
            .and_then(Option::as_ref);
        if let Some(value) = explicit_value {
            message.push_field(identity_key, value);
        } else if !fields.iter().any(|(key, _)| *key == identity_key) {
            message.push_field(identity_key, &identity_value);
        }
    }
    for (key, value) in fields {
        if contract::REQUEST_IDENTITY_FIELDS.contains(key) {
            if !message.has_field(key) {
                if let Some(value) = value {
                    message.push_field(key, value);
                }
            }
        } else if let Some(value) = value {
            message.push_field(key, value);
        }
    }
    message
}

fn duplicate_field_key<'a>(fields: &'a [(&'a str, Option<String>)]) -> Option<&'a str> {
    fields.iter().enumerate().find_map(|(index, (key, _))| {
        fields[index + 1..]
            .iter()
            .any(|(candidate, _)| candidate == key)
            .then_some(*key)
    })
}

fn rejected_event_message(original_event: &str, duplicate_key: &str) -> EventMessage {
    let mut message = event_message("logging.structured_event_rejected");
    message.push_field("original_event", original_event);
    message.push_field("reason_code", "duplicate_field");
    message.push_field("duplicate_field", duplicate_key);
    message
}

#[cfg(test)]
fn proxy_error_event_message(
    event: &'static str,
    downstream_protocol: cyder_domain::enums::DownstreamProtocol,
    error: &ProxyError,
) -> EventMessage {
    event_message_with_fields(event, &proxy_error_event_fields(downstream_protocol, error))
}

fn proxy_error_event_fields(
    downstream_protocol: cyder_domain::enums::DownstreamProtocol,
    error: &ProxyError,
) -> Vec<(&'static str, Option<String>)> {
    let upstream_error = error.upstream_error();
    vec![
        (
            "downstream_protocol",
            Some(contract::downstream_protocol_name(downstream_protocol).to_string()),
        ),
        ("error_code", Some(error.code().as_str().to_string())),
        ("stage", Some(error.stage().as_str().to_string())),
        (
            "timeout_phase",
            error
                .timeout_phase()
                .map(|phase| phase.as_str().to_string()),
        ),
        (
            "response_visibility",
            Some(error.response_visibility().as_str().to_string()),
        ),
        (
            "error_http_status",
            Some(error.status_code().as_u16().to_string()),
        ),
        (
            "upstream_status",
            upstream_error.map(|payload| payload.status().to_string()),
        ),
        (
            "upstream_payload_kind",
            upstream_error.map(|payload| payload.payload_kind().as_str().to_string()),
        ),
        (
            "upstream_captured_bytes",
            upstream_error.map(|payload| payload.captured_bytes().to_string()),
        ),
        (
            "upstream_limit_bytes",
            upstream_error.map(|payload| payload.limit_bytes().to_string()),
        ),
        (
            "upstream_truncated",
            upstream_error.map(|payload| payload.truncated().to_string()),
        ),
        (
            "operator_message",
            Some(error.operator_message().chars().take(2_000).collect()),
        ),
    ]
}

pub(crate) fn log_proxy_error_event(
    event: &'static str,
    downstream_protocol: cyder_domain::enums::DownstreamProtocol,
    error: &ProxyError,
) {
    let level = match error.operator_log_level() {
        ProxyLogLevel::Debug => StructuredEventLevel::Debug,
        ProxyLogLevel::Error => StructuredEventLevel::Error,
    };
    log_structured_event(
        level,
        event,
        &proxy_error_event_fields(downstream_protocol, error),
    );
}

pub(crate) fn log_structured_event(
    level: StructuredEventLevel,
    event: &'static str,
    fields: &[(&str, Option<String>)],
) {
    let message = validate_strict_event(event_message_with_fields(event, fields));
    observe_structured_event(level, &message, None);
    emit_structured_event(level, &message);
}

pub(crate) fn log_structured_event_for_context(
    observation: &RequestObservationContext,
    level: StructuredEventLevel,
    event: &'static str,
    fields: &[(&str, Option<String>)],
) {
    let message =
        validate_strict_event(event_message_with_context(Some(observation), event, fields));
    observe_structured_event(level, &message, Some(observation));
    emit_structured_event(level, &message);
}

fn validate_strict_event(message: EventMessage) -> EventMessage {
    let Some(schema) = contract::strict_event_schema(&message.event) else {
        return message;
    };

    if let Some(field) = schema
        .required_fields
        .iter()
        .find(|field| !message.has_field(field))
    {
        return rejected_schema_event_message(&message.event, "missing_required_field", field);
    }
    if let Some((field, _)) = message.fields.iter().find(|(field, _)| {
        !schema.required_fields.contains(&field.as_str())
            && !schema.optional_fields.contains(&field.as_str())
    }) {
        return rejected_schema_event_message(&message.event, "undeclared_field", field);
    }

    message
}

fn rejected_schema_event_message(
    original_event: &str,
    reason_code: &str,
    field: &str,
) -> EventMessage {
    let mut message = event_message("logging.structured_event_rejected");
    message.push_field("original_event", original_event);
    message.push_field("reason_code", reason_code);
    message.push_field("field", field);
    message
}

fn emit_structured_event(level: StructuredEventLevel, message: &EventMessage) {
    match level {
        StructuredEventLevel::Debug => log::debug!(target: "cyder_api::proxy", "{message}"),
        StructuredEventLevel::Info => log::info!(target: "cyder_api::proxy", "{message}"),
        StructuredEventLevel::Warning => log::warn!(target: "cyder_api::proxy", "{message}"),
        StructuredEventLevel::Error => log::error!(target: "cyder_api::proxy", "{message}"),
    }
}

fn observe_structured_event(
    _level: StructuredEventLevel,
    _message: &EventMessage,
    _observation: Option<&RequestObservationContext>,
) {
    #[cfg(test)]
    {
        if let Some(observer) = _observation.and_then(RequestObservationContext::test_observer) {
            observer.observe(_level, &_message.event, &_message.fields);
            return;
        }
        let _ = REQUEST_OBSERVATION_SCOPE.try_with(|observation| {
            if let Some(observer) = observation.test_observer() {
                observer.observe(_level, &_message.event, &_message.fields);
            }
        });
    }
}

#[cfg(test)]
pub(crate) fn render_structured_event(
    event: &'static str,
    fields: &[(&str, Option<String>)],
) -> String {
    event_message_with_fields(event, fields).to_string()
}

pub fn init(level: &str) {
    log::set_logger(&LOGGER).expect("local logger init");
    let level = parse_level(level).unwrap_or(LevelFilter::Info);
    log::set_max_level(level);
}

pub fn parse_level(level: &str) -> Result<LevelFilter, String> {
    match level.trim().to_ascii_lowercase().as_str() {
        "trace" => Ok(LevelFilter::Trace),
        "debug" => Ok(LevelFilter::Debug),
        "info" => Ok(LevelFilter::Info),
        "warn" => Ok(LevelFilter::Warn),
        "error" => Ok(LevelFilter::Error),
        _ => Err(format!(
            "invalid log level '{level}', expected trace, debug, info, warn, or error"
        )),
    }
}

pub fn set_level(level: &str) -> Result<(), String> {
    let level = parse_level(level)?;
    set_level_filter(level);
    Ok(())
}

pub fn set_level_filter(level: LevelFilter) {
    log::set_max_level(level);
}

struct LocalLogger;

#[doc(hidden)]
pub struct EventMessage {
    event: String,
    fields: Vec<(String, String)>,
}

impl EventMessage {
    fn new(event: &str) -> Self {
        Self {
            event: event.to_string(),
            fields: Vec::new(),
        }
    }

    fn push_field(&mut self, key: &str, value: &str) {
        self.fields.push((key.to_string(), single_line(value)));
    }

    fn has_field(&self, key: &str) -> bool {
        self.fields.iter().any(|(candidate, _)| candidate == key)
    }
}

impl fmt::Display for EventMessage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "event={}", self.event)?;
        for (key, value) in &self.fields {
            write!(f, " {key}={}", format_kv_value(value))?;
        }
        Ok(())
    }
}

impl Log for LocalLogger {
    fn enabled(&self, metadata: &Metadata) -> bool {
        if metadata.level().to_level_filter() > log::max_level() {
            return false;
        }

        if metadata.level() <= Level::Info {
            return true;
        }

        third_party_debug_enabled() || is_app_target(metadata.target())
    }

    fn log(&self, record: &Record) {
        if !self.enabled(record.metadata()) {
            return;
        }

        let current_time: DateTime<Local> = Local::now();
        let time_string = current_time.to_rfc3339_opts(SecondsFormat::Millis, true);
        let output = format_log_line(record, &time_string);
        println!("{}", output);
    }

    fn flush(&self) {}
}

fn format_log_line(record: &Record<'_>, time_string: &str) -> String {
    let mut output = String::with_capacity(time_string.len() + record.target().len() + 64);
    write!(
        &mut output,
        "[{}] {:>5} target={} {}",
        time_string,
        record.metadata().level(),
        record.target(),
        normalize_log_body(&record.args().to_string())
    )
    .expect("format log line");
    output
}

fn normalize_log_body(message: &str) -> String {
    let message = single_line(message);
    if message.is_empty() {
        return "event=log.empty".to_string();
    }

    if message.starts_with("event=") {
        return message;
    }

    format!("event=log.legacy message={}", format_kv_value(&message))
}

fn single_line(value: impl AsRef<str>) -> String {
    let mut output = String::with_capacity(value.as_ref().len());
    for ch in value.as_ref().chars() {
        match ch {
            '\n' | '\r' | '\t' => output.push(' '),
            _ => output.push(ch),
        }
    }
    output.trim().to_string()
}

fn format_kv_value(value: &str) -> String {
    if value.is_empty() {
        return "\"\"".to_string();
    }

    if is_plain_value(value) {
        return value.to_string();
    }

    let mut quoted = String::with_capacity(value.len() + 2);
    quoted.push('"');
    for ch in value.chars() {
        match ch {
            '\\' => quoted.push_str("\\\\"),
            '"' => quoted.push_str("\\\""),
            '\n' => quoted.push_str("\\n"),
            '\r' => quoted.push_str("\\r"),
            '\t' => quoted.push_str("\\t"),
            _ => quoted.push(ch),
        }
    }
    quoted.push('"');
    quoted
}

fn is_plain_value(value: &str) -> bool {
    value.chars().all(|ch| {
        ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-' | '.' | ':' | '/' | '@' | '+' | ',')
    })
}

fn third_party_debug_enabled() -> bool {
    std::env::var(THIRD_PARTY_DEBUG_ENV)
        .ok()
        .map(|value| {
            matches!(
                value.trim().to_ascii_lowercase().as_str(),
                "1" | "true" | "yes" | "on"
            )
        })
        .unwrap_or(false)
}

fn is_app_target(target: &str) -> bool {
    target.starts_with("cyder_api") || target.starts_with("cyder_tools")
}

#[doc(hidden)]
pub trait EventFieldValue {
    fn into_event_field_value(self) -> Option<String>;
}

impl<T> EventFieldValue for &Option<T>
where
    T: fmt::Display,
{
    fn into_event_field_value(self) -> Option<String> {
        self.as_ref().map(|value| single_line(value.to_string()))
    }
}

impl<T> EventFieldValue for &&T
where
    T: fmt::Display + ?Sized,
{
    fn into_event_field_value(self) -> Option<String> {
        Some(single_line(self.to_string()))
    }
}

#[doc(hidden)]
#[macro_export]
macro_rules! __event_message {
    ($event:literal $(,)?) => {{
        $crate::logging::event_message_with_fields($event, &[])
    }};
    ($event:literal $(, $key:ident = $value:expr )* $(,)?) => {{
        use $crate::logging::EventFieldValue as _;
        let fields = [$( (stringify!($key), (&&$value).into_event_field_value()) ),*];
        $crate::logging::event_message_with_fields($event, &fields)
    }};
}

#[macro_export]
macro_rules! debug_event {
    ($($tt:tt)*) => {
        ::log::debug!("{}", $crate::__event_message!($($tt)*))
    };
}

#[macro_export]
macro_rules! info_event {
    ($($tt:tt)*) => {
        ::log::info!("{}", $crate::__event_message!($($tt)*))
    };
}

#[macro_export]
macro_rules! warn_event {
    ($($tt:tt)*) => {
        ::log::warn!("{}", $crate::__event_message!($($tt)*))
    };
}

#[macro_export]
macro_rules! error_event {
    ($($tt:tt)*) => {
        ::log::error!("{}", $crate::__event_message!($($tt)*))
    };
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use axum::http::{HeaderMap, HeaderValue, StatusCode};
    use log::{Level, LevelFilter, Record};

    use super::{
        RequestObservationContext, StructuredEventLevel, THIRD_PARTY_DEBUG_ENV, TestEventObserver,
        event_message_with_fields, format_log_line, is_app_target, log_structured_event,
        parse_level, proxy_error_event_message, set_level, third_party_debug_enabled,
        with_request_observation_scope,
    };
    use crate::proxy::{
        ExecutionStage, ProxyError, ProxyErrorCode, ProxyRequestContext, ResponseVisibility,
        TimeoutPhase, classify_upstream_status,
    };

    static LOG_LEVEL_TEST_LOCK: Mutex<()> = Mutex::new(());

    fn test_observation() -> (Arc<RequestObservationContext>, TestEventObserver) {
        let request_context = ProxyRequestContext::from_headers(&HeaderMap::new());
        let observer = TestEventObserver::default();
        let observation = Arc::new(RequestObservationContext::with_test_observer(
            request_context.request_id,
            observer.clone(),
        ));
        (observation, observer)
    }

    #[test]
    fn app_targets_are_recognized() {
        assert!(is_app_target("cyder_api::proxy::core"));
        assert!(is_app_target("cyder_tools::auth"));
        assert!(!is_app_target("aws_smithy_runtime::client"));
        assert!(!is_app_target("hyper_util::client::legacy::pool"));
    }

    #[test]
    fn legal_log_levels_parse() {
        assert_eq!(parse_level("trace"), Ok(LevelFilter::Trace));
        assert_eq!(parse_level("debug"), Ok(LevelFilter::Debug));
        assert_eq!(parse_level("info"), Ok(LevelFilter::Info));
        assert_eq!(parse_level("warn"), Ok(LevelFilter::Warn));
        assert_eq!(parse_level("error"), Ok(LevelFilter::Error));
        assert!(parse_level("off").is_err());
        assert!(parse_level("invalid").is_err());
    }

    #[test]
    fn set_level_updates_global_max_level_and_can_be_restored() {
        let _guard = LOG_LEVEL_TEST_LOCK.lock().expect("log level lock");
        let previous = log::max_level();

        set_level("debug").expect("debug level should apply");
        assert_eq!(log::max_level(), LevelFilter::Debug);

        log::set_max_level(previous);
    }

    #[test]
    fn third_party_debug_flag_is_opt_in() {
        unsafe {
            std::env::remove_var(THIRD_PARTY_DEBUG_ENV);
        }
        assert!(!third_party_debug_enabled());

        unsafe {
            std::env::set_var(THIRD_PARTY_DEBUG_ENV, "1");
        }
        assert!(third_party_debug_enabled());

        unsafe {
            std::env::remove_var(THIRD_PARTY_DEBUG_ENV);
        }
    }

    #[test]
    fn format_log_line_includes_target_and_structured_event_body() {
        let message = crate::__event_message!(
            "startup.server_started",
            target_addr = "127.0.0.1:8080",
            ui_root = "/app",
            management_api_root = "/api",
            proxy_root = "/ai",
            log_level = "debug",
        )
        .to_string();
        let args = format_args!("{message}");
        let record = Record::builder()
            .args(args)
            .level(Level::Info)
            .target("cyder_api::main")
            .build();

        let rendered = format_log_line(&record, "2026-04-23T10:00:00.000+08:00");
        assert_eq!(
            rendered,
            "[2026-04-23T10:00:00.000+08:00]  INFO target=cyder_api::main event=startup.server_started target_addr=127.0.0.1:8080 ui_root=/app management_api_root=/api proxy_root=/ai log_level=debug"
        );
    }

    #[test]
    fn format_log_line_wraps_legacy_messages_with_default_event() {
        let message =
            "Third-party debug logs are muted;\nset CYDER_LOG_THIRD_PARTY_DEBUG=1".to_string();
        let args = format_args!("{message}");
        let record = Record::builder()
            .args(args)
            .level(Level::Info)
            .target("cyder_api::main")
            .build();

        let rendered = format_log_line(&record, "2026-04-23T10:00:00.000+08:00");
        assert_eq!(
            rendered,
            "[2026-04-23T10:00:00.000+08:00]  INFO target=cyder_api::main event=log.legacy message=\"Third-party debug logs are muted; set CYDER_LOG_THIRD_PARTY_DEBUG=1\""
        );
    }

    #[test]
    fn structured_event_macro_omits_none_fields_and_accepts_trailing_comma() {
        let route_id: Option<i64> = None;
        let route_name = Some("primary");
        let message = crate::__event_message!(
            "proxy.request_failed",
            log_id = 42,
            route_id = route_id,
            route_name = route_name,
            error_code = Some("server_error"),
        )
        .to_string();

        assert_eq!(
            message,
            "event=proxy.request_failed log_id=42 route_name=primary error_code=server_error"
        );
    }

    #[test]
    fn structured_event_macro_supports_zero_fields() {
        let message = crate::__event_message!("logging.flush_waiter_dropped").to_string();
        assert_eq!(message, "event=logging.flush_waiter_dropped");
    }

    #[test]
    fn duplicate_structured_event_fields_are_explicitly_rejected() {
        let message = event_message_with_fields(
            "proxy.request_completed",
            &[
                ("request_status", Some("SUCCESS".to_string())),
                ("request_status", Some("ERROR".to_string())),
            ],
        )
        .to_string();

        assert_eq!(
            message,
            "event=logging.structured_event_rejected original_event=proxy.request_completed reason_code=duplicate_field duplicate_field=request_status"
        );
    }

    #[tokio::test]
    async fn request_observation_scope_enriches_events_without_overriding_explicit_fields() {
        let (observation, _) = test_observation();
        let request_id = observation.request_id().to_string();
        let (implicit, explicit) = with_request_observation_scope(observation, async {
            (
                crate::__event_message!("proxy.request_received").to_string(),
                crate::__event_message!(
                    "proxy.request_completed",
                    request_id = "late-request",
                    status = 200,
                )
                .to_string(),
            )
        })
        .await;

        assert_eq!(
            implicit,
            format!("event=proxy.request_received request_id={request_id}")
        );
        assert_eq!(
            explicit,
            "event=proxy.request_completed request_id=late-request status=200"
        );
        assert_eq!(
            crate::__event_message!("outside.request_scope").to_string(),
            "event=outside.request_scope"
        );
    }

    #[tokio::test]
    async fn proxy_error_event_contains_stable_facts_without_upstream_body() {
        let content_type = HeaderValue::from_static("application/json");
        let upstream_body =
            br#"{"error":{"message":"quota exceeded","details":["provider-secret-detail"]}}"#;
        let error = classify_upstream_status(
            StatusCode::TOO_MANY_REQUESTS,
            Some(&content_type),
            upstream_body,
            65_536,
            ResponseVisibility::NotVisible,
        );

        let (observation, _) = test_observation();
        let request_id = observation.request_id().to_string();
        let message = with_request_observation_scope(observation, async {
            proxy_error_event_message(
                "proxy.error_response",
                cyder_domain::enums::DownstreamProtocol::Openai,
                &error,
            )
            .to_string()
        })
        .await;

        let expected_fields = [
            "event=proxy.error_response".to_string(),
            format!("request_id={request_id}"),
            "downstream_protocol=openai".to_string(),
            "error_code=upstream_rate_limit_error".to_string(),
            "stage=upstream_response".to_string(),
            "response_visibility=not_visible".to_string(),
            "error_http_status=429".to_string(),
            "upstream_status=429".to_string(),
            "upstream_payload_kind=json".to_string(),
            "upstream_limit_bytes=65536".to_string(),
            "upstream_truncated=false".to_string(),
            "operator_message=\"Upstream returned 429: JSON error body with a message field (75 captured bytes)\"".to_string(),
        ];
        for expected in expected_fields {
            assert!(message.contains(&expected), "missing {expected}: {message}");
        }
        assert!(message.contains(&format!("upstream_captured_bytes={}", upstream_body.len())));
        assert!(!message.contains("quota exceeded"));
        assert!(!message.contains("provider-secret-detail"));
    }

    #[test]
    fn proxy_timeout_event_contains_the_typed_timeout_phase() {
        let error = ProxyError::upstream_timeout(
            TimeoutPhase::FirstByte,
            ExecutionStage::UpstreamResponse,
            ResponseVisibility::NotVisible,
            "first byte timeout",
        );
        let message = proxy_error_event_message(
            "proxy.timeout",
            cyder_domain::enums::DownstreamProtocol::Openai,
            &error,
        )
        .to_string();

        assert!(message.contains("error_code=upstream_timeout_error"));
        assert!(message.contains("timeout_phase=first_byte"));
        assert!(!message.contains("timeout_phase=total"));
        assert_eq!(error.code(), ProxyErrorCode::UpstreamTimeoutError);
    }

    #[tokio::test]
    async fn concurrent_request_observation_scopes_do_not_leak_between_tasks() {
        let (first_observation, _) = test_observation();
        let (second_observation, _) = test_observation();
        let first_request_id = first_observation.request_id().to_string();
        let second_request_id = second_observation.request_id().to_string();
        let (first, second) = tokio::join!(
            with_request_observation_scope(first_observation, async {
                tokio::task::yield_now().await;
                crate::__event_message!("proxy.concurrent").to_string()
            }),
            with_request_observation_scope(second_observation, async {
                tokio::task::yield_now().await;
                crate::__event_message!("proxy.concurrent").to_string()
            }),
        );

        assert_eq!(
            first,
            format!("event=proxy.concurrent request_id={first_request_id}"),
            "first scope must retain its own request id"
        );
        assert_eq!(
            second,
            format!("event=proxy.concurrent request_id={second_request_id}"),
            "second scope must retain its own request id"
        );
    }

    #[tokio::test]
    async fn explicit_request_id_survives_after_request_scope_ends() {
        let (observation, _) = test_observation();
        let request_id = observation.request_id().to_string();
        with_request_observation_scope(observation, async {
            assert_eq!(
                crate::__event_message!("proxy.handler_finished").to_string(),
                format!("event=proxy.handler_finished request_id={request_id}")
            );
        })
        .await;

        let late_event = crate::__event_message!(
            "logging.request_record_persisted",
            request_id = request_id,
            record_id = 42,
        )
        .to_string();

        assert_eq!(
            late_event,
            format!("event=logging.request_record_persisted request_id={request_id} record_id=42")
        );
    }

    #[tokio::test]
    async fn test_observer_captures_all_structured_event_levels_before_rendering() {
        let (observation, observer) = test_observation();
        with_request_observation_scope(observation, async {
            for level in [
                StructuredEventLevel::Debug,
                StructuredEventLevel::Info,
                StructuredEventLevel::Warning,
                StructuredEventLevel::Error,
            ] {
                log_structured_event(
                    level,
                    "proxy.level_contract",
                    &[("stage", Some("receive".to_string()))],
                );
            }
        })
        .await;

        let events = observer.events_for("proxy.level_contract");
        assert_eq!(events.len(), 4);
        assert_eq!(
            events.iter().map(|event| event.level).collect::<Vec<_>>(),
            vec![
                StructuredEventLevel::Debug,
                StructuredEventLevel::Info,
                StructuredEventLevel::Warning,
                StructuredEventLevel::Error,
            ]
        );
        assert!(
            events
                .iter()
                .all(|event| event.field("stage") == Some("receive"))
        );
    }

    #[tokio::test]
    async fn strict_event_schema_accepts_declared_fields_and_rejects_contract_drift() {
        let (observation, observer) = test_observation();
        with_request_observation_scope(observation, async {
            log_structured_event(
                StructuredEventLevel::Debug,
                "proxy.request_received",
                &[
                    ("downstream_protocol", Some("openai".to_string())),
                    ("query_param_count", Some("0".to_string())),
                ],
            );
            log_structured_event(
                StructuredEventLevel::Debug,
                "proxy.request_received",
                &[("downstream_protocol", Some("openai".to_string()))],
            );
            let forbidden_field = ["request", "path"].join("_");
            let forbidden_fields = vec![
                ("downstream_protocol", Some("openai".to_string())),
                ("query_param_count", Some("0".to_string())),
                (
                    forbidden_field.as_str(),
                    Some("/must-not-be-logged".to_string()),
                ),
            ];
            log_structured_event(
                StructuredEventLevel::Debug,
                "proxy.request_received",
                &forbidden_fields,
            );
        })
        .await;

        let accepted = observer.events_for("proxy.request_received");
        assert_eq!(accepted.len(), 1);
        assert_eq!(accepted[0].field("downstream_protocol"), Some("openai"));
        assert_eq!(accepted[0].field("query_param_count"), Some("0"));

        let rejected = observer.events_for("logging.structured_event_rejected");
        assert_eq!(rejected.len(), 2);
        assert_eq!(
            rejected[0].field("reason_code"),
            Some("missing_required_field")
        );
        assert_eq!(rejected[0].field("field"), Some("query_param_count"));
        assert_eq!(rejected[1].field("reason_code"), Some("undeclared_field"));
        assert_eq!(rejected[1].field("field"), Some("request_path"));
    }
}
