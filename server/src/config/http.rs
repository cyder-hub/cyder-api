use serde::{Deserialize, Serialize, Serializer};
use std::{fmt, time::Duration};

// --- START PROXY REQUEST CONFIG ---

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct NonStreamResponseConfig {
    #[serde(default = "default_non_stream_raw_body_limit_bytes")]
    pub raw_body_limit_bytes: usize,
    #[serde(default = "default_non_stream_decoded_body_limit_bytes")]
    pub decoded_body_limit_bytes: usize,
}

impl Default for NonStreamResponseConfig {
    fn default() -> Self {
        Self {
            raw_body_limit_bytes: default_non_stream_raw_body_limit_bytes(),
            decoded_body_limit_bytes: default_non_stream_decoded_body_limit_bytes(),
        }
    }
}

impl NonStreamResponseConfig {
    pub const MIN_BODY_LIMIT_BYTES: usize = 1_048_576;
    pub const MAX_BODY_LIMIT_BYTES: usize = 536_870_912;

    fn validate(&self) -> Result<(), String> {
        for (field, value) in [
            ("raw_body_limit_bytes", self.raw_body_limit_bytes),
            ("decoded_body_limit_bytes", self.decoded_body_limit_bytes),
        ] {
            if !(Self::MIN_BODY_LIMIT_BYTES..=Self::MAX_BODY_LIMIT_BYTES).contains(&value) {
                return Err(format!(
                    "proxy_request.non_stream_response.{field} must be in {}..={}",
                    Self::MIN_BODY_LIMIT_BYTES,
                    Self::MAX_BODY_LIMIT_BYTES
                ));
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SseResponseConfig {
    #[serde(default = "default_sse_line_limit_bytes")]
    pub line_limit_bytes: usize,
    #[serde(default = "default_sse_event_limit_bytes")]
    pub event_limit_bytes: usize,
    #[serde(default = "default_sse_buffer_limit_bytes")]
    pub buffer_limit_bytes: usize,
    #[serde(default = "default_sse_frame_count_limit")]
    pub frame_count_limit: u64,
    #[serde(default = "default_sse_upstream_body_limit_bytes")]
    pub upstream_body_limit_bytes: usize,
    #[serde(default = "default_sse_downstream_body_limit_bytes")]
    pub downstream_body_limit_bytes: usize,
}

impl Default for SseResponseConfig {
    fn default() -> Self {
        Self {
            line_limit_bytes: default_sse_line_limit_bytes(),
            event_limit_bytes: default_sse_event_limit_bytes(),
            buffer_limit_bytes: default_sse_buffer_limit_bytes(),
            frame_count_limit: default_sse_frame_count_limit(),
            upstream_body_limit_bytes: default_sse_upstream_body_limit_bytes(),
            downstream_body_limit_bytes: default_sse_downstream_body_limit_bytes(),
        }
    }
}

impl SseResponseConfig {
    pub const MIN_BYTE_LIMIT: usize = 1_024;
    pub const MAX_BYTE_LIMIT: usize = 536_870_912;
    pub const MIN_BODY_LIMIT_BYTES: usize = 1_048_576;
    pub const MAX_BODY_LIMIT_BYTES: usize = 536_870_912;
    pub const MIN_FRAME_COUNT_LIMIT: u64 = 1;
    pub const MAX_FRAME_COUNT_LIMIT: u64 = 10_000_000;

    fn validate(&self) -> Result<(), String> {
        for (field, value) in [
            ("line_limit_bytes", self.line_limit_bytes),
            ("event_limit_bytes", self.event_limit_bytes),
            ("buffer_limit_bytes", self.buffer_limit_bytes),
        ] {
            if !(Self::MIN_BYTE_LIMIT..=Self::MAX_BYTE_LIMIT).contains(&value) {
                return Err(format!(
                    "proxy_request.sse_response.{field} must be in {}..={}",
                    Self::MIN_BYTE_LIMIT,
                    Self::MAX_BYTE_LIMIT
                ));
            }
        }
        if !(Self::MIN_FRAME_COUNT_LIMIT..=Self::MAX_FRAME_COUNT_LIMIT)
            .contains(&self.frame_count_limit)
        {
            return Err(format!(
                "proxy_request.sse_response.frame_count_limit must be in {}..={}",
                Self::MIN_FRAME_COUNT_LIMIT,
                Self::MAX_FRAME_COUNT_LIMIT
            ));
        }
        if self.line_limit_bytes > self.event_limit_bytes
            || self.event_limit_bytes > self.buffer_limit_bytes
        {
            return Err(
                "proxy_request.sse_response must satisfy line_limit_bytes <= event_limit_bytes <= buffer_limit_bytes"
                    .to_string(),
            );
        }
        for (field, value) in [
            ("upstream_body_limit_bytes", self.upstream_body_limit_bytes),
            (
                "downstream_body_limit_bytes",
                self.downstream_body_limit_bytes,
            ),
        ] {
            if !(Self::MIN_BODY_LIMIT_BYTES..=Self::MAX_BODY_LIMIT_BYTES).contains(&value) {
                return Err(format!(
                    "proxy_request.sse_response.{field} must be in {}..={}",
                    Self::MIN_BODY_LIMIT_BYTES,
                    Self::MAX_BODY_LIMIT_BYTES
                ));
            }
        }
        if self.event_limit_bytes > self.upstream_body_limit_bytes {
            return Err(
                "proxy_request.sse_response must satisfy event_limit_bytes <= upstream_body_limit_bytes"
                    .to_string(),
            );
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ImageSseFramingConfig {
    #[serde(default = "default_image_sse_line_limit_bytes")]
    pub line_limit_bytes: usize,
    #[serde(default = "default_image_sse_event_limit_bytes")]
    pub event_limit_bytes: usize,
    #[serde(default = "default_image_sse_buffer_limit_bytes")]
    pub buffer_limit_bytes: usize,
}

impl Default for ImageSseFramingConfig {
    fn default() -> Self {
        Self {
            line_limit_bytes: default_image_sse_line_limit_bytes(),
            event_limit_bytes: default_image_sse_event_limit_bytes(),
            buffer_limit_bytes: default_image_sse_buffer_limit_bytes(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ImageGenerationConfig {
    #[serde(default = "default_image_max_in_flight")]
    pub max_in_flight: usize,
    #[serde(default)]
    pub sse_framing: ImageSseFramingConfig,
}

impl Default for ImageGenerationConfig {
    fn default() -> Self {
        Self {
            max_in_flight: default_image_max_in_flight(),
            sse_framing: ImageSseFramingConfig::default(),
        }
    }
}

impl ImageGenerationConfig {
    pub const MIN_MAX_IN_FLIGHT: usize = 1;
    pub const MAX_MAX_IN_FLIGHT: usize = 64;

    fn validate(&self, upstream_body_limit_bytes: usize) -> Result<(), String> {
        if !(Self::MIN_MAX_IN_FLIGHT..=Self::MAX_MAX_IN_FLIGHT).contains(&self.max_in_flight) {
            return Err(format!(
                "proxy_request.image_generation.max_in_flight must be in {}..={}",
                Self::MIN_MAX_IN_FLIGHT,
                Self::MAX_MAX_IN_FLIGHT
            ));
        }
        for (field, value) in [
            ("line_limit_bytes", self.sse_framing.line_limit_bytes),
            ("event_limit_bytes", self.sse_framing.event_limit_bytes),
            ("buffer_limit_bytes", self.sse_framing.buffer_limit_bytes),
        ] {
            if !(SseResponseConfig::MIN_BYTE_LIMIT..=SseResponseConfig::MAX_BYTE_LIMIT)
                .contains(&value)
            {
                return Err(format!(
                    "proxy_request.image_generation.sse_framing.{field} must be in {}..={}",
                    SseResponseConfig::MIN_BYTE_LIMIT,
                    SseResponseConfig::MAX_BYTE_LIMIT
                ));
            }
        }
        if self.sse_framing.line_limit_bytes > self.sse_framing.event_limit_bytes
            || self.sse_framing.event_limit_bytes > self.sse_framing.buffer_limit_bytes
            || self.sse_framing.event_limit_bytes > upstream_body_limit_bytes
        {
            return Err("proxy_request.image_generation.sse_framing must satisfy line_limit_bytes <= event_limit_bytes <= buffer_limit_bytes and event_limit_bytes <= proxy_request.sse_response.upstream_body_limit_bytes".to_string());
        }
        Ok(())
    }

    pub fn apply_framing(&self, base: &SseResponseConfig) -> SseResponseConfig {
        SseResponseConfig {
            line_limit_bytes: self.sse_framing.line_limit_bytes,
            event_limit_bytes: self.sse_framing.event_limit_bytes,
            buffer_limit_bytes: self.sse_framing.buffer_limit_bytes,
            ..base.clone()
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct OutboundHttpConfig {
    #[serde(default = "default_outbound_connect_timeout_seconds")]
    pub connect_timeout_seconds: u64,
    #[serde(default = "default_auxiliary_total_timeout_seconds")]
    pub auxiliary_total_timeout_seconds: u64,
}

impl Default for OutboundHttpConfig {
    fn default() -> Self {
        Self {
            connect_timeout_seconds: default_outbound_connect_timeout_seconds(),
            auxiliary_total_timeout_seconds: default_auxiliary_total_timeout_seconds(),
        }
    }
}

impl OutboundHttpConfig {
    pub const MIN_CONNECT_TIMEOUT_SECONDS: u64 = 1;
    pub const MAX_CONNECT_TIMEOUT_SECONDS: u64 = 120;
    pub const MIN_AUXILIARY_TOTAL_TIMEOUT_SECONDS: u64 = 10;
    pub const MAX_AUXILIARY_TOTAL_TIMEOUT_SECONDS: u64 = 300;

    pub fn connect_timeout(&self) -> Duration {
        Duration::from_secs(self.connect_timeout_seconds)
    }

    pub fn auxiliary_total_timeout(&self) -> Duration {
        Duration::from_secs(self.auxiliary_total_timeout_seconds)
    }

    pub fn validate(&self) -> Result<(), String> {
        if !(Self::MIN_CONNECT_TIMEOUT_SECONDS..=Self::MAX_CONNECT_TIMEOUT_SECONDS)
            .contains(&self.connect_timeout_seconds)
        {
            return Err(format!(
                "outbound_http.connect_timeout_seconds must be in {}..={}",
                Self::MIN_CONNECT_TIMEOUT_SECONDS,
                Self::MAX_CONNECT_TIMEOUT_SECONDS
            ));
        }
        if !(Self::MIN_AUXILIARY_TOTAL_TIMEOUT_SECONDS..=Self::MAX_AUXILIARY_TOTAL_TIMEOUT_SECONDS)
            .contains(&self.auxiliary_total_timeout_seconds)
        {
            return Err(format!(
                "outbound_http.auxiliary_total_timeout_seconds must be in {}..={}",
                Self::MIN_AUXILIARY_TOTAL_TIMEOUT_SECONDS,
                Self::MAX_AUXILIARY_TOTAL_TIMEOUT_SECONDS
            ));
        }
        if self.connect_timeout_seconds > self.auxiliary_total_timeout_seconds {
            return Err(
                "outbound_http.connect_timeout_seconds must be <= outbound_http.auxiliary_total_timeout_seconds"
                    .to_string(),
            );
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ProxyTimeoutConfig {
    #[serde(default = "default_proxy_request_send_timeout_seconds")]
    pub request_send_seconds: u64,
    #[serde(default = "default_proxy_first_byte_timeout_seconds")]
    pub first_byte_seconds: u64,
    #[serde(default = "default_proxy_response_idle_timeout_seconds")]
    pub response_idle_seconds: u64,
    #[serde(default = "default_proxy_total_timeout_seconds")]
    pub total_seconds: u64,
}

impl Default for ProxyTimeoutConfig {
    fn default() -> Self {
        Self {
            request_send_seconds: default_proxy_request_send_timeout_seconds(),
            first_byte_seconds: default_proxy_first_byte_timeout_seconds(),
            response_idle_seconds: default_proxy_response_idle_timeout_seconds(),
            total_seconds: default_proxy_total_timeout_seconds(),
        }
    }
}

impl ProxyTimeoutConfig {
    pub const MIN_PHASE_SECONDS: u64 = 60;
    pub const MAX_PHASE_SECONDS: u64 = 86_400;
    pub const MIN_TOTAL_SECONDS: u64 = 300;

    pub fn request_send(&self) -> Duration {
        Duration::from_secs(self.request_send_seconds)
    }

    pub fn first_byte(&self) -> Duration {
        Duration::from_secs(self.first_byte_seconds)
    }

    pub fn response_idle(&self) -> Duration {
        Duration::from_secs(self.response_idle_seconds)
    }

    pub fn total(&self) -> Duration {
        Duration::from_secs(self.total_seconds)
    }

    pub fn validate(&self) -> Result<(), String> {
        for (field, value) in [
            ("request_send_seconds", self.request_send_seconds),
            ("first_byte_seconds", self.first_byte_seconds),
            ("response_idle_seconds", self.response_idle_seconds),
        ] {
            if !(Self::MIN_PHASE_SECONDS..=Self::MAX_PHASE_SECONDS).contains(&value) {
                return Err(format!(
                    "proxy_request.timeouts.{field} must be in {}..={}",
                    Self::MIN_PHASE_SECONDS,
                    Self::MAX_PHASE_SECONDS
                ));
            }
        }
        if !(Self::MIN_TOTAL_SECONDS..=Self::MAX_PHASE_SECONDS).contains(&self.total_seconds) {
            return Err(format!(
                "proxy_request.timeouts.total_seconds must be in {}..={}",
                Self::MIN_TOTAL_SECONDS,
                Self::MAX_PHASE_SECONDS
            ));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ProxyRequestConfig {
    #[serde(default)]
    pub timeouts: ProxyTimeoutConfig,
    #[serde(default = "default_upstream_error_body_limit_bytes")]
    pub upstream_error_body_limit_bytes: usize,
    #[serde(default)]
    pub non_stream_response: NonStreamResponseConfig,
    #[serde(default)]
    pub sse_response: SseResponseConfig,
    #[serde(default)]
    pub image_generation: ImageGenerationConfig,
}

impl Default for ProxyRequestConfig {
    fn default() -> Self {
        Self {
            timeouts: ProxyTimeoutConfig::default(),
            upstream_error_body_limit_bytes: default_upstream_error_body_limit_bytes(),
            non_stream_response: NonStreamResponseConfig::default(),
            sse_response: SseResponseConfig::default(),
            image_generation: ImageGenerationConfig::default(),
        }
    }
}

impl ProxyRequestConfig {
    pub const MIN_UPSTREAM_ERROR_BODY_LIMIT_BYTES: usize = 1_024;
    pub const MAX_UPSTREAM_ERROR_BODY_LIMIT_BYTES: usize = 1_048_576;

    pub fn validate(&self) -> Result<(), String> {
        self.timeouts.validate()?;
        self.non_stream_response.validate()?;
        self.sse_response.validate()?;
        self.image_generation
            .validate(self.sse_response.upstream_body_limit_bytes)?;
        if !(Self::MIN_UPSTREAM_ERROR_BODY_LIMIT_BYTES..=Self::MAX_UPSTREAM_ERROR_BODY_LIMIT_BYTES)
            .contains(&self.upstream_error_body_limit_bytes)
        {
            return Err(format!(
                "proxy_request.upstream_error_body_limit_bytes must be in {}..={}",
                Self::MIN_UPSTREAM_ERROR_BODY_LIMIT_BYTES,
                Self::MAX_UPSTREAM_ERROR_BODY_LIMIT_BYTES
            ));
        }
        if self.upstream_error_body_limit_bytes > self.non_stream_response.decoded_body_limit_bytes
        {
            return Err(format!(
                "proxy_request.upstream_error_body_limit_bytes must be <= proxy_request.non_stream_response.decoded_body_limit_bytes ({})",
                self.non_stream_response.decoded_body_limit_bytes
            ));
        }
        Ok(())
    }
}

fn default_outbound_connect_timeout_seconds() -> u64 {
    10
}

fn default_auxiliary_total_timeout_seconds() -> u64 {
    60
}

fn default_proxy_request_send_timeout_seconds() -> u64 {
    7_200
}

fn default_proxy_first_byte_timeout_seconds() -> u64 {
    7_200
}

fn default_proxy_response_idle_timeout_seconds() -> u64 {
    7_200
}

fn default_proxy_total_timeout_seconds() -> u64 {
    7_200
}

fn default_image_max_in_flight() -> usize {
    4
}

fn default_image_sse_line_limit_bytes() -> usize {
    32 * 1024 * 1024
}

fn default_image_sse_event_limit_bytes() -> usize {
    32 * 1024 * 1024
}

fn default_image_sse_buffer_limit_bytes() -> usize {
    40 * 1024 * 1024
}

fn default_upstream_error_body_limit_bytes() -> usize {
    65_536
}

fn default_non_stream_raw_body_limit_bytes() -> usize {
    33_554_432
}

fn default_non_stream_decoded_body_limit_bytes() -> usize {
    67_108_864
}

fn default_sse_line_limit_bytes() -> usize {
    4_194_304
}

fn default_sse_event_limit_bytes() -> usize {
    8_388_608
}

fn default_sse_buffer_limit_bytes() -> usize {
    16_777_216
}

fn default_sse_frame_count_limit() -> u64 {
    1_000_000
}

fn default_sse_upstream_body_limit_bytes() -> usize {
    67_108_864
}

fn default_sse_downstream_body_limit_bytes() -> usize {
    67_108_864
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn image_limits_default_to_four_slots_and_large_bounded_sse_frames() {
        let config = ProxyRequestConfig::default();
        assert_eq!(config.image_generation.max_in_flight, 4);
        assert_eq!(
            config.image_generation.apply_framing(&config.sse_response),
            SseResponseConfig {
                line_limit_bytes: 32 * 1024 * 1024,
                event_limit_bytes: 32 * 1024 * 1024,
                buffer_limit_bytes: 40 * 1024 * 1024,
                ..config.sse_response.clone()
            }
        );
        assert_eq!(config.validate(), Ok(()));
    }

    #[test]
    fn image_limits_reject_zero_bounds_and_invalid_framing_order() {
        let mut config = ProxyRequestConfig::default();
        config.image_generation.max_in_flight = 0;
        assert!(config.validate().unwrap_err().contains("max_in_flight"));

        config = ProxyRequestConfig::default();
        config.image_generation.sse_framing.line_limit_bytes =
            config.image_generation.sse_framing.event_limit_bytes + 1;
        assert!(config.validate().unwrap_err().contains("must satisfy"));

        config = ProxyRequestConfig::default();
        config.image_generation.sse_framing.event_limit_bytes =
            config.sse_response.upstream_body_limit_bytes + 1;
        config.image_generation.sse_framing.buffer_limit_bytes =
            config.image_generation.sse_framing.event_limit_bytes;
        assert!(config.validate().unwrap_err().contains("must satisfy"));
    }
}
// The fully resolved configuration used by the application.
// This is also the format for the default configuration file.
#[derive(Clone, Deserialize, PartialEq, Eq)]
#[serde(transparent)]
pub struct ProxyConfigUrl(String);

impl ProxyConfigUrl {
    pub(crate) fn expose(&self) -> &str {
        &self.0
    }

    pub(crate) fn redacted(&self) -> String {
        let Ok(mut url) = reqwest::Url::parse(&self.0) else {
            return "<invalid proxy URL>".to_string();
        };
        if url.username().is_empty() && url.password().is_none() {
            return self.0.clone();
        }

        if url.set_username("redacted").is_err() {
            return "<configured proxy URL>".to_string();
        }
        if url.password().is_some() && url.set_password(Some("redacted")).is_err() {
            return "<configured proxy URL>".to_string();
        }
        url.to_string()
    }

    pub(crate) fn validate(&self) -> Result<(), String> {
        validate_proxy_url(&self.0)
    }
}

pub(crate) fn validate_proxy_url(value: &str) -> Result<(), String> {
    let url = url::Url::parse(value)
        .map_err(|_| "proxy must be a valid HTTP or HTTPS URL".to_string())?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err("proxy scheme must be http or https".to_string());
    }
    if url.host_str().is_none() {
        return Err("proxy must include a host".to_string());
    }
    if !matches!(url.path(), "" | "/") {
        return Err("proxy URL must not include a path".to_string());
    }
    if url.query().is_some() {
        return Err("proxy URL must not include a query".to_string());
    }
    if url.fragment().is_some() {
        return Err("proxy URL must not include a fragment".to_string());
    }
    Ok(())
}

impl fmt::Debug for ProxyConfigUrl {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_tuple("ProxyConfigUrl")
            .field(&self.redacted())
            .finish()
    }
}

impl Serialize for ProxyConfigUrl {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_str(&self.redacted())
    }
}
