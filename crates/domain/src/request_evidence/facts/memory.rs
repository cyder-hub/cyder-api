//! Allocation capacities, not JSON lengths, bound queued native payloads.
use super::*;
use std::mem::size_of;

pub(crate) struct OwnedBytes(usize);
impl OwnedBytes {
    pub(crate) fn new<T>() -> Self {
        Self(size_of::<T>())
    }
    pub(crate) fn add(&mut self, value: usize) -> Result<(), EvidenceError> {
        self.0 = self
            .0
            .checked_add(value)
            .ok_or_else(|| invalid("buffered bytes", "size overflow"))?;
        Ok(())
    }
    pub(crate) fn text(&mut self, value: &str) -> Result<(), EvidenceError> {
        self.add(value.len())
    }
    pub(crate) fn string(&mut self, value: &String) -> Result<(), EvidenceError> {
        self.add(value.capacity())
    }
    pub(crate) fn vec<T>(&mut self, value: &Vec<T>) -> Result<(), EvidenceError> {
        self.add(
            value
                .capacity()
                .checked_mul(size_of::<T>())
                .ok_or_else(|| invalid("buffered bytes", "capacity overflow"))?,
        )
    }
    pub(crate) fn finish(self) -> usize {
        self.0
    }
    pub(crate) fn spec(&mut self, value: &BillingImageSpec) -> Result<(), EvidenceError> {
        for label in [&value.resolution, &value.quality].into_iter().flatten() {
            self.string(&label.value)?;
        }
        Ok(())
    }
    pub(crate) fn issues(&mut self, issues: &Vec<PricingIssue>) -> Result<(), EvidenceError> {
        self.vec(issues)?;
        for issue in issues {
            if let Some(spec) = issue
                .at_dispatch
                .as_ref()
                .and_then(|b| b.image_spec.as_ref())
            {
                self.spec(spec)?;
            }
        }
        Ok(())
    }
    pub(crate) fn usages(&mut self, usage: &Vec<BillingUsage>) -> Result<(), EvidenceError> {
        self.vec(usage)?;
        for q in usage {
            self.issues(&q.issues)?;
        }
        Ok(())
    }
    pub(crate) fn images(&mut self, images: &Vec<BillingImage>) -> Result<(), EvidenceError> {
        self.vec(images)?;
        for image in images {
            self.string(&image.result_id)?;
            if let Some(spec) = &image.spec {
                self.spec(spec)?;
            }
            self.issues(&image.issues)?;
        }
        Ok(())
    }
}
