//! Shared scene selectors and image specification matching.
use crate::{
    model::BillingScene,
    usage::observation::{
        ImageSpec, ImageSpecSource, UsageDirection, UsageMeasure, UsagePurpose, UsageQuantityKey,
    },
};
use serde::{Deserialize, Serialize};
use thiserror::Error;
pub const MAX_SPEC_LABEL_BYTES: usize = 64;
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "SCREAMING_SNAKE_CASE", deny_unknown_fields)]
pub enum PriceSelector {
    RequestCount,
    Usage { key: UsageQuantityKey },
}

impl PriceSelector {
    pub fn validate_for_scene(self, scene: BillingScene) -> Result<(), PriceDefinitionError> {
        match self {
            Self::RequestCount if scene == BillingScene::HostedImageTool => {
                Err(PriceDefinitionError::RequestCountOwnedByPrimary)
            }
            Self::RequestCount => Ok(()),
            Self::Usage { key } => {
                key.validate()
                    .map_err(|_| PriceDefinitionError::InvalidSelector)?;
                let allowed = match scene {
                    // A conversation may price its token usage, its input
                    // references and the platform's native final image output
                    // (per image). A non-final image output stays unpriced
                    // here because no conversation producer records one.
                    BillingScene::Conversation => {
                        key.measure == UsageMeasure::Token
                            || (key.measure == UsageMeasure::Image
                                && (key.direction == UsageDirection::Input
                                    || key.purpose == UsagePurpose::FinalImage))
                    }
                    BillingScene::ImageGeneration | BillingScene::ImageEdit => true,
                    BillingScene::HostedImageTool => true,
                    BillingScene::Embedding | BillingScene::Rerank | BillingScene::CountTokens => {
                        key.measure == UsageMeasure::Token
                            && key.direction == UsageDirection::Input
                            && key.purpose != UsagePurpose::Reasoning
                    }
                };
                if allowed {
                    Ok(())
                } else {
                    Err(PriceDefinitionError::InvalidSelector)
                }
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ImageSpecDimensions {
    pub pixel_size: bool,
    pub resolution_tier: bool,
    pub quality: bool,
}

impl ImageSpecDimensions {
    pub(super) fn validate(self) -> Result<(), PriceDefinitionError> {
        if self.pixel_size || self.resolution_tier || self.quality {
            Ok(())
        } else {
            Err(PriceDefinitionError::InvalidSpecDimensions)
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SpecLabel {
    pub namespace: String,
    pub value: String,
}

impl SpecLabel {
    pub fn new(
        namespace: impl Into<String>,
        value: impl Into<String>,
    ) -> Result<Self, PriceDefinitionError> {
        let value = Self {
            namespace: namespace.into(),
            value: value.into(),
        };
        value.validate()?;
        Ok(value)
    }

    pub(super) fn validate(&self) -> Result<(), PriceDefinitionError> {
        for value in [&self.namespace, &self.value] {
            if value.is_empty()
                || value.len() > MAX_SPEC_LABEL_BYTES
                || value.trim() != value
                || value.chars().any(char::is_control)
            {
                return Err(PriceDefinitionError::InvalidSpecLabel);
            }
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ImageSpecKey {
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub resolution_tier: Option<SpecLabel>,
    pub quality: Option<SpecLabel>,
}

impl ImageSpecKey {
    pub(super) fn validate(
        &self,
        dimensions: ImageSpecDimensions,
    ) -> Result<(), PriceDefinitionError> {
        dimensions.validate()?;
        if self.width.is_some() != dimensions.pixel_size
            || self.height.is_some() != dimensions.pixel_size
            || self.resolution_tier.is_some() != dimensions.resolution_tier
            || self.quality.is_some() != dimensions.quality
            || self.width == Some(0)
            || self.height == Some(0)
        {
            return Err(PriceDefinitionError::InvalidSpecKey);
        }
        if let Some(value) = &self.resolution_tier {
            value.validate()?;
        }
        if let Some(value) = &self.quality {
            value.validate()?;
        }
        Ok(())
    }

    pub(crate) fn from_observation(
        spec: &ImageSpec,
        dimensions: ImageSpecDimensions,
        accept_request_declared: bool,
    ) -> Result<Self, PriceSelectionError> {
        let (width, height) = if dimensions.pixel_size {
            let width = spec
                .width
                .as_ref()
                .filter(|value| {
                    accept_request_declared || value.source != ImageSpecSource::RequestDeclared
                })
                .ok_or(PriceSelectionError::UnknownSpec)?;
            let height = spec
                .height
                .as_ref()
                .filter(|value| {
                    accept_request_declared || value.source != ImageSpecSource::RequestDeclared
                })
                .ok_or(PriceSelectionError::UnknownSpec)?;
            (Some(width.value), Some(height.value))
        } else {
            (None, None)
        };
        let resolution_tier = if dimensions.resolution_tier {
            let value = spec
                .resolution_tier
                .as_ref()
                .filter(|value| {
                    accept_request_declared || value.source != ImageSpecSource::RequestDeclared
                })
                .ok_or(PriceSelectionError::UnknownSpec)?;
            Some(SpecLabel {
                namespace: value.namespace.as_str().to_owned(),
                value: value.value.as_str().to_owned(),
            })
        } else {
            None
        };
        let quality = if dimensions.quality {
            let value = spec
                .quality
                .as_ref()
                .filter(|value| {
                    accept_request_declared || value.source != ImageSpecSource::RequestDeclared
                })
                .ok_or(PriceSelectionError::UnknownSpec)?;
            Some(SpecLabel {
                namespace: value.namespace.as_str().to_owned(),
                value: value.value.as_str().to_owned(),
            })
        } else {
            None
        };
        Ok(Self {
            width,
            height,
            resolution_tier,
            quality,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ImageSpecPriceRow {
    pub spec: ImageSpecKey,
    pub amount_picos: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum SelectedUnitPriceSource {
    Flat,
    SpecRow,
    UnmatchedSpecDefault,
}

#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum PriceDefinitionError {
    #[error("pricing definition is invalid")]
    InvalidPricing,
    #[error("pricing definition exceeds its canonical byte budget")]
    PayloadTooLarge,
    #[error("price selector is invalid for the BillingScene")]
    InvalidSelector,
    #[error("HOSTED_IMAGE_TOOL cannot own REQUEST_COUNT")]
    RequestCountOwnedByPrimary,
    #[error("price selectors overlap and could charge the same quantity twice")]
    OverlappingSelector,
    #[error("price value or pricing quantity is invalid")]
    InvalidPrice,
    #[error("image specification dimensions are empty")]
    InvalidSpecDimensions,
    #[error("image specification label is invalid")]
    InvalidSpecLabel,
    #[error("image specification key is incomplete or contains an unselected dimension")]
    InvalidSpecKey,
    #[error("image specification row is invalid or duplicated")]
    InvalidSpecRow,
    #[error("SPEC_TABLE requires a final image output count selector")]
    SpecTableRequiresImageCount,
    #[error("price profile or tier shape is invalid")]
    InvalidProfile,
    #[error("scheduled pricing is invalid")]
    InvalidSchedule,
    #[error("Rate Card metadata is invalid")]
    InvalidMetadata,
    #[error("Rate Card timeline is invalid")]
    InvalidTimeline,
    #[error("Rate Card revision conflict")]
    RevisionConflict,
    #[error("Rate Card already has a live future Version")]
    FutureVersionExists,
    #[error("Rate Card is archived")]
    Archived,
    #[error("Rate Card Version cannot be cancelled")]
    CancellationNotAllowed,
    #[error("Rate Card cannot be physically deleted")]
    DeleteNotAllowed,
    #[error("Pricing Adjustment is invalid or overlaps")]
    InvalidAdjustment,
    #[error("Rate Card revision or version overflow")]
    Overflow,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Error, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum PriceSelectionError {
    #[error("pricing_at is invalid")]
    InvalidTimestamp,
    #[error("tier basis is unknown")]
    UnknownTierBasis,
    #[error("the selected quantity has no configured price")]
    MissingPrice,
    #[error("the actual image specification lacks a required dimension")]
    UnknownSpec,
    #[error("the complete image specification has no matching row or explicit default")]
    UnmatchedSpec,
}
