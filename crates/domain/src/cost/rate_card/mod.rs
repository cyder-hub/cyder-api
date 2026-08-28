//! Closed Rate Card domain shared by persistence, management, cache, and R7.4 rating.
//!
//! This module deliberately has no database, HTTP, cache, or proxy dependencies.

mod currency;
mod lifecycle;
mod listing;
mod pricing;
mod types;
mod validation;

pub use currency::{
    ACTIVE_CURRENCY_CODES, CURRENCY_REGISTRY_PUBLISHED_AT, CURRENCY_REGISTRY_SNAPSHOT_AT,
    CurrencyCode, CurrencyCodeError,
};
pub use lifecycle::{
    PublishedTimelineEntry, PublishedVersionResolutionError, RateCardMissingTarget,
    RateCardRevisionTarget, derive_version_phase, resolve_published_version,
};
pub use listing::{RateCardBindingState, RateCardListFilter, RateCardVersionFeature};
pub use pricing::{
    MAX_PROMOTION_MULTIPLIER_PPM, OverflowStage, PricingCoverageMode, PricingFormulaTerms,
    PricingInput, PricingInputError, PricingIssue, PricingIssueKind, PricingLine,
    PricingPreviewResult, PricingResult, PricingUsage, PricingUsageValue, SelectedPriceBand,
    TouMatch, price, price_for_rating,
};
pub use types::{
    BindingExpectation, CardState, ChargeTrigger, DraftVersionSnapshot, PriceBandCandidate,
    PriceItemCandidate, PublishedVersionSnapshot, RateCardConfigCandidate, RequestOutcome,
    Revision, TouWindowCandidate, ValidatedCardMetadata, ValidatedDraftConfig,
    ValidatedPublishedConfig, VersionNumber, VersionPhase, VersionState,
};
pub use validation::{
    MAX_DESCRIPTION_CHARS, MAX_NAME_CHARS, MAX_TIERS, MAX_TOU_MULTIPLIER_PPM, MAX_TOU_WINDOWS,
    MULTIPLIER_SCALE, RateCardValidationIssue, RateCardValidationIssueKind,
    RateCardValidationIssues, applicable_input_token_meters, applicable_meters,
    is_meter_applicable, validate_card_metadata, validate_draft_config, validate_published_config,
};
