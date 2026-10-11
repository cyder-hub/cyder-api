//! Legal, distinct quantity keys for the maximum source-graph regression.
use cyder_domain::usage::v2::*;

pub fn quantity_keys() -> Vec<UsageQuantityKey> {
    let mut keys = Vec::new();
    for direction in [
        UsageDirection::Input,
        UsageDirection::Output,
        UsageDirection::Total,
    ] {
        for modality in [
            UsageModality::Image,
            UsageModality::All,
            UsageModality::Text,
        ] {
            for cache in [
                UsageCache::NotApplicable,
                UsageCache::Uncached,
                UsageCache::Read,
                UsageCache::Write,
                UsageCache::Aggregate,
            ] {
                for purpose in [
                    UsagePurpose::Standard,
                    UsagePurpose::Reasoning,
                    UsagePurpose::ProviderTotal,
                ] {
                    for scope in [
                        UsageObservationScope::Component,
                        UsageObservationScope::Invocation,
                    ] {
                        let key = UsageQuantityKey {
                            measure: UsageMeasure::Token,
                            direction,
                            modality,
                            cache,
                            purpose,
                            scope,
                        };
                        if key.validate().is_ok() {
                            keys.push(key);
                        }
                    }
                }
            }
        }
    }
    keys
}
