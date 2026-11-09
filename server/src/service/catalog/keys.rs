use compact_str::{CompactString, format_compact};

pub(super) enum CacheKey<'a> {
    ApiKeyHash(&'a str),
    PricingAdjustmentTimeline(i64),
    RateCardTimeline(i64),
    PublishedRateCardVersion(i64),
}

impl<'a> CacheKey<'a> {
    pub(super) fn to_compact_string(&self) -> CompactString {
        match self {
            CacheKey::ApiKeyHash(key) => format_compact!("api_key:hash:{}", key),
            CacheKey::PricingAdjustmentTimeline(model_id) => {
                format_compact!("pricing_adjustment:timeline:{}", model_id)
            }
            CacheKey::RateCardTimeline(rate_card_id) => {
                format_compact!("rate_card:timeline:{}", rate_card_id)
            }
            CacheKey::PublishedRateCardVersion(version_id) => {
                format_compact!("rate_card:version:{}", version_id)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::CacheKey;
    #[test]
    fn current_cache_keys_keep_business_identity_without_a_format_segment() {
        for (key, expected) in [
            (CacheKey::ApiKeyHash("synthetic"), "api_key:hash:synthetic"),
            (
                CacheKey::PricingAdjustmentTimeline(7),
                "pricing_adjustment:timeline:7",
            ),
            (CacheKey::RateCardTimeline(8), "rate_card:timeline:8"),
            (CacheKey::PublishedRateCardVersion(9), "rate_card:version:9"),
        ] {
            assert_eq!(key.to_compact_string(), expected);
        }
    }
}
