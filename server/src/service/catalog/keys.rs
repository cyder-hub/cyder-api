use compact_str::{CompactString, format_compact};

pub(super) enum CacheKey<'a> {
    ApiKeyHash(&'a str),
    ModelsCatalog,
    ProviderById(i64),
    ProviderByKey(&'a str),
    ModelById(i64),
    ModelByName(&'a str, &'a str),
    ProviderApiKeys(i64),
    PricingAdjustmentTimeline(i64),
    RateCardTimeline(i64),
    PublishedRateCardVersion(i64),
}

impl<'a> CacheKey<'a> {
    pub(super) fn to_compact_string(&self) -> CompactString {
        match self {
            CacheKey::ApiKeyHash(key) => format_compact!("api_key:hash:{}", key),
            CacheKey::ModelsCatalog => format_compact!("models:catalog"),
            CacheKey::ProviderById(id) => format_compact!("provider:id:{}", id),
            CacheKey::ProviderByKey(key) => format_compact!("provider:key:{}", key),
            CacheKey::ModelById(id) => format_compact!("model:id:{}", id),
            CacheKey::ModelByName(provider_key, model_name) => {
                format_compact!("model:name:{}/{}", provider_key, model_name)
            }
            CacheKey::ProviderApiKeys(provider_id) => {
                format_compact!("provider_keys:{}", provider_id)
            }
            CacheKey::PricingAdjustmentTimeline(model_id) => {
                format_compact!("pricing_adjustment:timeline:{}", model_id)
            }
            CacheKey::RateCardTimeline(rate_card_id) => {
                format_compact!("rate_card:v5:timeline:{}", rate_card_id)
            }
            CacheKey::PublishedRateCardVersion(version_id) => {
                format_compact!("rate_card:v5:version:{}", version_id)
            }
        }
    }
}
