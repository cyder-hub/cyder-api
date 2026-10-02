//! A per-call test barrier. Production reads have no hook or mutable global state.

#[derive(Default)]
pub(super) struct ReadHook {
    #[cfg(any(test, feature = "test-support"))]
    barrier: Option<StatisticsSelfReadBarrier>,
}

impl ReadHook {
    pub async fn after_first_read(&self) {
        #[cfg(any(test, feature = "test-support"))]
        if let Some(barrier) = &self.barrier {
            barrier.entered.notify_one();
            barrier.release.notified().await;
        }
    }
}

#[cfg(any(test, feature = "test-support"))]
#[derive(Clone, Default)]
pub struct StatisticsSelfReadBarrier {
    entered: std::sync::Arc<tokio::sync::Notify>,
    release: std::sync::Arc<tokio::sync::Notify>,
}

#[cfg(any(test, feature = "test-support"))]
impl StatisticsSelfReadBarrier {
    pub async fn entered(&self) {
        self.entered.notified().await;
    }

    pub fn release(&self) {
        self.release.notify_one();
    }
}

#[cfg(any(test, feature = "test-support"))]
impl From<StatisticsSelfReadBarrier> for ReadHook {
    fn from(barrier: StatisticsSelfReadBarrier) -> Self {
        Self {
            barrier: Some(barrier),
        }
    }
}
