//! Pure source-agnostic FX observation, fact, ratio, and conversion contracts.
//!
//! Provider HTTP access and persistence are deliberately owned by later layers.

mod ratio;
mod types;
pub mod v2;

pub use crate::enums::{FxObservationKind, FxRateDerivation, FxRateProvider};
pub use ratio::{FxRatio, FxRatioError, triangulate_common_base};
pub use types::{
    FxCandidateError, FxFactCandidate, FxObservationCandidate, FxRatePair,
    MAX_FX_FACTS_PER_OBSERVATION, SUPPORTED_FX_CURRENCIES,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fx_enum_registries_round_trip_exhaustively() {
        macro_rules! assert_registry {
            ($type:ty, $expected:expr) => {{
                let encoded = <$type>::ALL
                    .iter()
                    .map(|value| serde_json::to_value(value).unwrap())
                    .collect::<Vec<_>>();
                assert_eq!(encoded, $expected);
                for value in <$type>::ALL {
                    let json = serde_json::to_string(&value).unwrap();
                    assert_eq!(serde_json::from_str::<$type>(&json).unwrap(), value);
                }
            }};
        }

        assert_registry!(FxObservationKind, ["AUTOMATIC", "MANUAL"]);
        assert_registry!(FxRateProvider, ["ECB"]);
        assert_registry!(FxRateDerivation, ["DIRECT", "INVERSE", "CROSS"]);
    }
}
