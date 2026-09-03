use std::time::Duration;

use tokio::time::Instant;

use crate::config::ShutdownConfig;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct ShutdownDeadlines {
    started_at: Instant,
    global: Instant,
    request_grace: Option<Instant>,
    force_cancel: Option<Instant>,
}

impl ShutdownDeadlines {
    pub(super) fn start(config: &ShutdownConfig, now: Instant) -> Self {
        Self {
            started_at: now,
            global: checked_deadline(now, config.total_timeout()),
            request_grace: None,
            force_cancel: None,
        }
    }

    pub(super) fn start_request_grace(&mut self, config: &ShutdownConfig, now: Instant) {
        if self.request_grace.is_none() {
            self.request_grace = Some(checked_deadline(now, config.request_grace()));
        }
    }

    pub(super) fn start_force_cancel(&mut self, config: &ShutdownConfig, now: Instant) {
        if self.force_cancel.is_none() {
            self.force_cancel = Some(checked_deadline(now, config.force_cancel_grace()));
        }
    }

    pub(super) const fn started_at(self) -> Instant {
        self.started_at
    }

    pub(super) const fn global(self) -> Instant {
        self.global
    }

    pub(super) const fn request_grace(self) -> Option<Instant> {
        self.request_grace
    }

    pub(super) const fn force_cancel(self) -> Option<Instant> {
        self.force_cancel
    }

    pub(super) fn elapsed(self, now: Instant) -> Duration {
        now.saturating_duration_since(self.started_at)
    }

    pub(super) fn remaining(self, now: Instant) -> Duration {
        self.global.checked_duration_since(now).unwrap_or_default()
    }

    pub(super) fn clamp(self, component_deadline: Instant) -> Instant {
        component_deadline.min(self.global)
    }

    pub(super) fn global_expired(self, now: Instant) -> bool {
        now >= self.global
    }

    pub(super) fn request_grace_expired(self, now: Instant) -> bool {
        self.request_grace.is_some_and(|deadline| now >= deadline)
    }

    pub(super) fn force_cancel_expired(self, now: Instant) -> bool {
        self.force_cancel.is_some_and(|deadline| now >= deadline)
    }
}

fn checked_deadline(now: Instant, duration: Duration) -> Instant {
    now.checked_add(duration)
        .expect("validated shutdown duration must fit a monotonic Instant")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config() -> ShutdownConfig {
        ShutdownConfig {
            request_grace_seconds: 5,
            force_cancel_grace_seconds: 3,
            total_timeout_seconds: 30,
        }
    }

    #[test]
    fn component_deadlines_have_distinct_origins_and_clamp_to_global() {
        let origin = Instant::now();
        let mut deadlines = ShutdownDeadlines::start(&config(), origin);
        deadlines.start_request_grace(&config(), origin + Duration::from_secs(2));
        deadlines.start_force_cancel(&config(), origin + Duration::from_secs(10));

        assert_eq!(deadlines.global(), origin + Duration::from_secs(30));
        assert_eq!(
            deadlines.request_grace(),
            Some(origin + Duration::from_secs(7))
        );
        assert_eq!(
            deadlines.force_cancel(),
            Some(origin + Duration::from_secs(13))
        );
        assert_eq!(
            deadlines.clamp(origin + Duration::from_secs(40)),
            origin + Duration::from_secs(30)
        );
        assert_eq!(
            deadlines.clamp(origin + Duration::from_secs(12)),
            origin + Duration::from_secs(12)
        );
    }

    #[test]
    fn remaining_budget_is_monotonic_and_zero_after_global_deadline() {
        let origin = Instant::now();
        let deadlines = ShutdownDeadlines::start(&config(), origin);

        assert_eq!(deadlines.remaining(origin), Duration::from_secs(30));
        assert_eq!(
            deadlines.remaining(origin + Duration::from_secs(11)),
            Duration::from_secs(19)
        );
        assert_eq!(
            deadlines.remaining(origin + Duration::from_secs(30)),
            Duration::ZERO
        );
        assert_eq!(
            deadlines.remaining(origin + Duration::from_secs(31)),
            Duration::ZERO
        );
    }
}
