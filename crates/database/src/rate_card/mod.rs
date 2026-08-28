use diesel::prelude::*;

use {
    crate::db_object_no_default,
    crate::schema::db_enum::DbModelKind,
    cyder_domain::cost::rate_card::{
        CardState, ChargeTrigger, CurrencyCode, DraftVersionSnapshot, PriceBandCandidate,
        PriceItemCandidate, PublishedVersionSnapshot, RateCardBindingState,
        RateCardConfigCandidate, RateCardListFilter, RateCardVersionFeature, Revision,
        TouWindowCandidate, ValidatedCardMetadata, ValidatedDraftConfig, ValidatedPublishedConfig,
        VersionNumber, VersionState,
    },
    cyder_domain::enums::ModelKind,
    cyder_domain::usage::UsageMeter,
};

db_object_no_default! {
    #[derive(Queryable, Selectable, Insertable, Identifiable, Debug, Clone, PartialEq, Eq)]
    #[diesel(table_name = rate_card)]
    pub struct RateCardRow {
        pub(crate) id: i64,
        pub(crate) name: String,
        pub(crate) name_key: String,
        pub(crate) description: Option<String>,
        #[diesel(deserialize_as = crate::schema::db_enum::DbModelKind)]
        #[diesel(serialize_as = crate::schema::db_enum::DbModelKind)]
        pub(crate) model_kind: ModelKind,
        pub(crate) currency_code: String,
        pub(crate) state: String,
        pub(crate) revision: i64,
        pub(crate) created_at: i64,
        pub(crate) updated_at: i64,
    }

    #[derive(Queryable, Selectable, Insertable, Identifiable, Debug, Clone, PartialEq, Eq)]
    #[diesel(table_name = rate_card_version)]
    pub struct RateCardVersionRow {
        pub(crate) id: i64,
        pub(crate) rate_card_id: i64,
        pub(crate) version_number: i64,
        pub(crate) state: String,
        pub(crate) revision: i64,
        pub(crate) effective_from: Option<i64>,
        pub(crate) created_at: i64,
        pub(crate) updated_at: i64,
    }

    #[derive(Queryable, Selectable, Insertable, Identifiable, Debug, Clone, PartialEq, Eq)]
    #[diesel(table_name = rate_card_price_band)]
    pub struct RateCardPriceBandRow {
        pub(crate) id: i64,
        pub(crate) version_id: i64,
        pub(crate) min_total_input_tokens: i64,
        pub(crate) created_at: i64,
        pub(crate) updated_at: i64,
    }

    #[derive(Queryable, Selectable, Insertable, Identifiable, Debug, Clone, PartialEq, Eq)]
    #[diesel(table_name = rate_card_price_item)]
    pub struct RateCardPriceItemRow {
        pub(crate) id: i64,
        pub(crate) price_band_id: i64,
        pub(crate) meter: String,
        pub(crate) amount_picos: i64,
        pub(crate) pricing_quantity: i64,
        pub(crate) charge_trigger: Option<String>,
        pub(crate) created_at: i64,
        pub(crate) updated_at: i64,
    }

    #[derive(Queryable, Selectable, Insertable, Identifiable, Debug, Clone, PartialEq, Eq)]
    #[diesel(table_name = rate_card_tou_window)]
    pub struct RateCardTouWindowRow {
        pub(crate) id: i64,
        pub(crate) version_id: i64,
        pub(crate) weekday: i16,
        pub(crate) start_minute: i16,
        pub(crate) end_minute: i16,
        pub(crate) multiplier_ppm: i64,
        pub(crate) created_at: i64,
        pub(crate) updated_at: i64,
    }

    #[derive(Queryable, Selectable, Insertable, Identifiable, Debug, Clone, PartialEq, Eq)]
    #[diesel(table_name = model_rate_card_binding)]
    #[diesel(primary_key(model_id))]
    pub struct ModelRateCardBindingRow {
        pub(crate) model_id: i64,
        pub(crate) rate_card_id: i64,
        pub(crate) revision: i64,
        pub(crate) created_at: i64,
        pub(crate) updated_at: i64,
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PersistedRateCard {
    pub id: i64,
    pub name: String,
    pub name_key: String,
    pub description: Option<String>,
    pub model_kind: ModelKind,
    pub currency: CurrencyCode,
    pub state: CardState,
    pub revision: Revision,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PersistedPriceItem {
    pub id: i64,
    pub meter: UsageMeter,
    pub amount_picos: i64,
    pub pricing_quantity: i64,
    pub charge_trigger: Option<ChargeTrigger>,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PersistedPriceBand {
    pub id: i64,
    pub min_total_input_tokens: i64,
    pub items: Vec<PersistedPriceItem>,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PersistedTouWindow {
    pub id: i64,
    pub weekday: i16,
    pub start_minute: i16,
    pub end_minute: i16,
    pub multiplier_ppm: i64,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PersistedRateCardVersion {
    pub id: i64,
    pub rate_card_id: i64,
    pub version_number: VersionNumber,
    pub state: VersionState,
    pub revision: Revision,
    pub effective_from: Option<i64>,
    pub bands: Vec<PersistedPriceBand>,
    pub tou_windows: Vec<PersistedTouWindow>,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PersistedModelRateCardBinding {
    pub model_id: i64,
    pub rate_card_id: i64,
    pub revision: Revision,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RateCardAggregate {
    pub card: PersistedRateCard,
    pub versions: Vec<PersistedRateCardVersion>,
    pub bindings: Vec<PersistedModelRateCardBinding>,
}

impl RateCardAggregate {
    pub fn draft(&self) -> Option<&PersistedRateCardVersion> {
        self.versions
            .iter()
            .find(|version| version.state == VersionState::Draft)
    }

    pub fn timeline(&self) -> impl Iterator<Item = &PersistedRateCardVersion> {
        self.versions
            .iter()
            .filter(|version| version.state != VersionState::Draft)
    }

    pub fn published_snapshot(&self, version_id: i64) -> Result<PublishedVersionSnapshot, String> {
        let version = self
            .versions
            .iter()
            .find(|version| version.id == version_id)
            .ok_or_else(|| format!("Rate Card version {version_id} is absent from aggregate"))?;
        if version.state != VersionState::Published {
            return Err(format!("Rate Card version {version_id} is not PUBLISHED"));
        }
        let effective_from = version.effective_from.ok_or_else(|| {
            format!("published Rate Card version {version_id} has no effective_from")
        })?;
        let config =
            ValidatedPublishedConfig::try_new(self.card.model_kind, version.config_candidate())
                .map_err(|error| format!("Rate Card version {version_id} is invalid: {error}"))?;
        PublishedVersionSnapshot::try_new(
            self.card.id,
            version.id,
            version.version_number.get(),
            version.revision.get(),
            self.card.model_kind,
            self.card.currency.clone(),
            effective_from,
            config,
        )
        .map_err(|error| format!("Rate Card version {version_id} identity is invalid: {error}"))
    }

    pub fn draft_snapshot(&self) -> Result<Option<DraftVersionSnapshot>, String> {
        let Some(version) = self.draft() else {
            return Ok(None);
        };
        let config =
            ValidatedDraftConfig::try_new(self.card.model_kind, version.config_candidate())
                .map_err(|error| format!("Rate Card draft {} is invalid: {error}", version.id))?;
        DraftVersionSnapshot::try_new(
            self.card.id,
            version.id,
            version.version_number.get(),
            version.revision.get(),
            config,
        )
        .map(Some)
        .map_err(|error| {
            format!(
                "Rate Card draft {} identity is invalid: {error}",
                version.id
            )
        })
    }
}

impl PersistedRateCardVersion {
    pub fn config_candidate(&self) -> RateCardConfigCandidate {
        let mut base = None;
        let mut tiers = Vec::new();
        for band in &self.bands {
            let candidate = PriceBandCandidate {
                min_total_input_tokens: band.min_total_input_tokens,
                items: band
                    .items
                    .iter()
                    .map(|item| PriceItemCandidate {
                        meter: item.meter,
                        amount_picos: item.amount_picos,
                        pricing_quantity: item.pricing_quantity,
                        charge_trigger: item.charge_trigger,
                    })
                    .collect(),
            };
            if band.min_total_input_tokens == 0 {
                base = Some(candidate);
            } else {
                tiers.push(candidate);
            }
        }
        RateCardConfigCandidate {
            effective_from: self.effective_from,
            base,
            tiers,
            tou_windows: self
                .tou_windows
                .iter()
                .map(|window| TouWindowCandidate {
                    weekday: window.weekday,
                    start_minute: window.start_minute,
                    end_minute: window.end_minute,
                    multiplier_ppm: window.multiplier_ppm,
                })
                .collect(),
        }
    }
}

#[derive(Clone, Debug)]
pub struct CreateEmptyRateCardInput {
    pub rate_card_id: i64,
    pub draft_version_id: i64,
    pub metadata: ValidatedCardMetadata,
    pub model_kind: ModelKind,
    pub currency: CurrencyCode,
    pub created_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RateCardPage {
    pub total: i64,
    pub items: Vec<RateCardAggregate>,
}

/// One card aggregate is loaded with one query per persisted relation. The
/// count is independent of the number of cards or children in the aggregate.
pub const RATE_CARD_AGGREGATE_QUERY_COUNT: usize = 6;

/// A list adds its count and page-id queries before the fixed aggregate load.
pub const RATE_CARD_LIST_QUERY_COUNT: usize = 2 + RATE_CARD_AGGREGATE_QUERY_COUNT;

pub mod lifecycle;
mod query;

pub use query::RateCardRepository;

#[cfg(test)]
mod tests;
