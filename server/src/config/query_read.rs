use serde::{Deserialize, Serialize};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct QueryReadConfig {
    pub timeout_seconds: u64,
}
impl Default for QueryReadConfig {
    fn default() -> Self {
        Self {
            timeout_seconds: 300,
        }
    }
}
impl QueryReadConfig {
    pub fn validate(&self) -> Result<(), String> {
        if self.timeout_seconds == 0
            || self.timeout_seconds.checked_mul(1000).is_none()
            || Instant::now().checked_add(self.timeout()).is_none()
        {
            return Err("query_read.timeout_seconds must be positive and fit a monotonic deadline and milliseconds".into());
        }
        Ok(())
    }
    pub(crate) fn timeout(&self) -> Duration {
        Duration::from_secs(self.timeout_seconds)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn independent_default_explicit_and_overflow_boundaries() {
        assert_eq!(QueryReadConfig::default().timeout_seconds, 300);
        assert_eq!(
            serde_yaml::from_str::<QueryReadConfig>("{}").unwrap(),
            QueryReadConfig::default()
        );
        let explicit: QueryReadConfig = serde_yaml::from_str("timeout_seconds: 3600").unwrap();
        assert!(explicit.validate().is_ok());
        for timeout_seconds in [0, u64::MAX, u64::MAX / 1000 + 1] {
            assert!(QueryReadConfig { timeout_seconds }.validate().is_err());
        }
    }
}
