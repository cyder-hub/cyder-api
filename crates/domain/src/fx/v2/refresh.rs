use super::FxErrorV2;

/// Closed safe diagnostic codes; never persist provider bodies or error strings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FxRefreshErrorCodeV2 {
    ProviderRegistryInvalid,
    ProviderUnavailable,
    FetchTimeout,
    FetchTransport,
    FetchRedirect,
    FetchHttpStatus,
    FetchContentType,
    FetchContentEncoding,
    FetchBodyTooLarge,
    FetchBody,
    ParseCsv,
    ParseLimit,
    ParseRate,
    ParseTargetMissing,
    NormalizeFact,
    Persistence,
}
impl FxRefreshErrorCodeV2 {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ProviderRegistryInvalid => "PROVIDER_REGISTRY_INVALID",
            Self::ProviderUnavailable => "PROVIDER_UNAVAILABLE",
            Self::FetchTimeout => "FETCH_TIMEOUT",
            Self::FetchTransport => "FETCH_TRANSPORT",
            Self::FetchRedirect => "FETCH_REDIRECT",
            Self::FetchHttpStatus => "FETCH_HTTP_STATUS",
            Self::FetchContentType => "FETCH_CONTENT_TYPE",
            Self::FetchContentEncoding => "FETCH_CONTENT_ENCODING",
            Self::FetchBodyTooLarge => "FETCH_BODY_TOO_LARGE",
            Self::FetchBody => "FETCH_BODY",
            Self::ParseCsv => "PARSE_CSV",
            Self::ParseLimit => "PARSE_LIMIT",
            Self::ParseRate => "PARSE_RATE",
            Self::ParseTargetMissing => "PARSE_TARGET_MISSING",
            Self::NormalizeFact => "NORMALIZE_FACT",
            Self::Persistence => "PERSISTENCE",
        }
    }
}

/// Process-owned status. Default on restart; never seeded from fact timestamps.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FxRefreshStatusV2 {
    last_attempt_at: Option<i64>,
    last_success_at: Option<i64>,
    last_error_code: Option<FxRefreshErrorCodeV2>,
    in_flight: bool,
}
impl FxRefreshStatusV2 {
    pub const fn last_attempt_at(&self) -> Option<i64> {
        self.last_attempt_at
    }
    pub const fn last_success_at(&self) -> Option<i64> {
        self.last_success_at
    }
    pub const fn last_error_code(&self) -> Option<FxRefreshErrorCodeV2> {
        self.last_error_code
    }
    pub fn begin(&mut self, now: i64) -> Result<(), FxErrorV2> {
        if self.in_flight
            || now < 0
            || self.last_attempt_at.is_some_and(|t| now < t)
            || self.last_success_at.is_some_and(|t| now < t)
        {
            return Err(FxErrorV2::InvalidRefreshTransition);
        }
        self.last_attempt_at = Some(now);
        self.in_flight = true;
        Ok(())
    }
    pub fn succeeded(&mut self, now: i64) -> Result<(), FxErrorV2> {
        self.finish(now)?;
        self.last_success_at = Some(now);
        self.last_error_code = None;
        Ok(())
    }
    pub fn failed(&mut self, now: i64, code: FxRefreshErrorCodeV2) -> Result<(), FxErrorV2> {
        self.finish(now)?;
        self.last_error_code = Some(code);
        Ok(())
    }
    pub fn discarded(&mut self, now: i64) -> Result<(), FxErrorV2> {
        self.finish(now)
    }
    fn finish(&mut self, now: i64) -> Result<(), FxErrorV2> {
        if !self.in_flight || self.last_attempt_at.is_none_or(|t| now < t) {
            return Err(FxErrorV2::InvalidRefreshTransition);
        }
        self.in_flight = false;
        Ok(())
    }
}
