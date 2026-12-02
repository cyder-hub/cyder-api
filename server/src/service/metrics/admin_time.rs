//! Closed time input shared by management reads and the pure resolve endpoint.
use cyder_domain::statistics::{
    StatisticsTimezone,
    admin_time::{AdminStatisticsTimeError, AdminStatisticsTimePlan, AdminStatisticsTimeSelection},
};
use serde::Deserialize;

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct AdminTimeInput {
    pub time: AdminStatisticsTimeSelection,
    pub as_of_ms: Option<i64>,
}
impl AdminTimeInput {
    pub fn resolve(
        &self,
        timezone: StatisticsTimezone,
        now_ms: i64,
    ) -> Result<AdminStatisticsTimePlan, AdminStatisticsTimeError> {
        match self.as_of_ms {
            Some(anchor) => {
                AdminStatisticsTimePlan::at_anchor(self.time.clone(), timezone, anchor, now_ms)
            }
            None => AdminStatisticsTimePlan::resolve(self.time.clone(), timezone, now_ms),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cyder_domain::statistics::admin_time::AdminStatisticsPreset;
    use serde_json::json;
    #[test]
    fn closed_management_time_wire_keeps_relative_presets_and_one_fixed_anchor() {
        let zone = StatisticsTimezone::parse("Asia/Shanghai").unwrap();
        let now = 1_793_361_600_999;
        let input: AdminTimeInput = serde_json::from_value(json!({})).unwrap();
        let result = input.resolve(zone, now).unwrap();
        assert_eq!(result.as_of_ms, now / 1000 * 1000);
        assert_eq!(result.timezone, "Asia/Shanghai");
        assert_eq!(
            result.selection,
            AdminStatisticsTimeSelection::Preset {
                preset: AdminStatisticsPreset::LastSevenDays
            }
        );
        let input: AdminTimeInput = serde_json::from_value(
            json!({"time":{"kind":"PRESET","preset":"LAST_YEAR"},"as_of_ms":result.as_of_ms}),
        )
        .unwrap();
        let first = input.resolve(zone, now).unwrap();
        assert_eq!(first, input.resolve(zone, now + 100_000).unwrap());
        for invalid in [
            json!({"client_timezone":"UTC"}),
            json!({"range":{"start_ms":0,"end_ms":1}}),
            json!({"preset":"TODAY"}),
            json!({"time":{"kind":"PRESET","preset":"THIS_WEEK"}}),
            json!({"time":{"kind":"PRESET","preset":"TODAY","unexpected":true}}),
        ] {
            assert!(serde_json::from_value::<AdminTimeInput>(invalid).is_err());
        }
        let invalid: AdminTimeInput = serde_json::from_value(json!({"as_of_ms":now})).unwrap();
        assert!(matches!(
            invalid.resolve(zone, now),
            Err(AdminStatisticsTimeError::InvalidAnchor)
        ));
    }
    #[test]
    fn custom_wire_is_precise_and_never_creates_a_previous_read() {
        let input:AdminTimeInput=serde_json::from_value(json!({"time":{"kind":"CUSTOM","start_local":"2026-01-01T00:00:00","end_local":"2026-10-30T12:00:00"}})).unwrap();
        let now = chrono::DateTime::parse_from_rfc3339("2026-10-30T12:00:00Z")
            .unwrap()
            .timestamp_millis();
        let result = input
            .resolve(StatisticsTimezone::parse("UTC").unwrap(), now)
            .unwrap();
        assert_eq!(result.previous, None);
        assert_eq!(result.previous_unavailable, None);
        assert!(result.current_buckets.len() <= 1000);
    }
}
