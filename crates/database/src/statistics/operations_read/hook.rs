//! Per-call read barrier, following the personal snapshot fixture pattern.
#[derive(Default)]
pub(super) struct ReadHook {
    #[cfg(any(test, feature = "test-support"))]
    barrier: Option<StatisticsOperationsReadBarrier>,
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
pub struct StatisticsOperationsReadBarrier {
    entered: std::sync::Arc<tokio::sync::Notify>,
    release: std::sync::Arc<tokio::sync::Notify>,
}
#[cfg(any(test, feature = "test-support"))]
impl StatisticsOperationsReadBarrier {
    pub async fn entered(&self) {
        self.entered.notified().await;
    }
    pub fn release(&self) {
        self.release.notify_one();
    }
}
#[cfg(any(test, feature = "test-support"))]
impl From<StatisticsOperationsReadBarrier> for ReadHook {
    fn from(barrier: StatisticsOperationsReadBarrier) -> Self {
        Self {
            barrier: Some(barrier),
        }
    }
}
