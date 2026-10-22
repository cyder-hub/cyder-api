//! Exact V5 API amounts and quantities. Domain canonical JSON remains numeric;
//! HTTP never sends an i64 price through a JavaScript Number.
use cyder_domain::cost::rate_card::v5::PricingPayloadV5;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::Value;

fn convert(value: &mut Value, from_wire: bool, depth: usize) -> Result<(), &'static str> {
    if depth > 32 {
        return Err("pricing payload exceeds the nesting limit");
    }
    match value {
        Value::Object(map) => {
            for (key, value) in map {
                if matches!(
                    key.as_str(),
                    "amount_picos" | "unmatched_spec_default_price" | "min_basis_quantity"
                ) && !value.is_null()
                {
                    *value = if from_wire {
                        let text = value.as_str().ok_or(
                            "pricing amounts and quantities must be decimal integer strings",
                        )?;
                        let integer = text
                            .parse::<i64>()
                            .map_err(|_| "pricing integer is outside the supported range")?;
                        if integer.to_string() != text {
                            return Err("pricing integer string is not canonical");
                        }
                        Value::from(integer)
                    } else {
                        Value::String(
                            value
                                .as_i64()
                                .ok_or("invalid domain pricing integer")?
                                .to_string(),
                        )
                    };
                } else {
                    convert(value, from_wire, depth + 1)?;
                }
            }
        }
        Value::Array(items) => {
            for value in items {
                convert(value, from_wire, depth + 1)?;
            }
        }
        _ => {}
    }
    Ok(())
}
pub(crate) fn deserialize<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<PricingPayloadV5, D::Error> {
    let mut value = Value::deserialize(deserializer)?;
    convert(&mut value, true, 0).map_err(serde::de::Error::custom)?;
    serde_json::from_value(value).map_err(serde::de::Error::custom)
}
pub(crate) fn serialize<S: Serializer>(
    pricing: &PricingPayloadV5,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    let mut value = serde_json::to_value(pricing).map_err(serde::ser::Error::custom)?;
    convert(&mut value, false, 0).map_err(serde::ser::Error::custom)?;
    value.serialize(serializer)
}
#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[derive(Serialize, Deserialize)]
    struct Wire {
        #[serde(
            serialize_with = "super::serialize",
            deserialize_with = "super::deserialize"
        )]
        pricing: PricingPayloadV5,
    }
    fn value() -> Value {
        json!({"pricing":{"standard":{"tier_mode":"NONE","base":{"min_basis_quantity":"0","items":[{"selector":{"kind":"REQUEST_COUNT"},"unit_price":{"mode":"FLAT","amount_picos":i64::MAX.to_string()},"charge_trigger":"UPSTREAM_DISPATCHED"}]},"tiers":[]},"scheduled":null}})
    }
    #[test]
    fn exact_prices_roundtrip_without_floating_point_or_number_copies() {
        let input = value();
        let parsed: Wire = serde_json::from_value(input.clone()).unwrap();
        assert_eq!(serde_json::to_value(parsed).unwrap(), input);
        for invalid in [
            json!(i64::MAX),
            json!(1),
            json!("01"),
            json!("-0"),
            json!("9223372036854775808"),
        ] {
            let mut input = value();
            input["pricing"]["standard"]["base"]["items"][0]["unit_price"]["amount_picos"] =
                invalid;
            assert!(serde_json::from_value::<Wire>(input).is_err());
        }
        let mut old = value();
        old["pricing"]["standard"]["base"]["items"][0]["unit_price"]["pricing_quantity"] = json!(1);
        assert!(serde_json::from_value::<Wire>(old).is_err());
    }
}
