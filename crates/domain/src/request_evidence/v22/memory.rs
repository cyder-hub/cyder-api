//! Allocation capacities, not JSON lengths, bound queued native payloads.
use super::*;
use std::mem::size_of;

pub(crate) struct OwnedBytesV22(usize);
impl OwnedBytesV22 {
    pub(crate) fn new<T>() -> Self {
        Self(size_of::<T>())
    }
    pub(crate) fn add(&mut self, value: usize) -> Result<(), EvidenceV22Error> {
        self.0 = self
            .0
            .checked_add(value)
            .ok_or_else(|| invalid("buffered bytes", "size overflow"))?;
        Ok(())
    }
    pub(crate) fn text(&mut self, value: &str) -> Result<(), EvidenceV22Error> {
        self.add(value.len())
    }
    pub(crate) fn string(&mut self, value: &String) -> Result<(), EvidenceV22Error> {
        self.add(value.capacity())
    }
    pub(crate) fn vec<T>(&mut self, value: &Vec<T>) -> Result<(), EvidenceV22Error> {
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
    pub(crate) fn spec(&mut self, value: &ImageSpecV22) -> Result<(), EvidenceV22Error> {
        for label in [&value.resolution, &value.quality].into_iter().flatten() {
            self.string(&label.value)?;
        }
        Ok(())
    }
    pub(crate) fn issues(&mut self, issues: &Vec<PricingIssueV22>) -> Result<(), EvidenceV22Error> {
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
    pub(crate) fn usages(&mut self, usage: &Vec<UsageV22>) -> Result<(), EvidenceV22Error> {
        self.vec(usage)?;
        for q in usage {
            self.issues(&q.issues)?;
        }
        Ok(())
    }
    pub(crate) fn images(&mut self, images: &Vec<ImageV22>) -> Result<(), EvidenceV22Error> {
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

impl TerminalRecordV22 {
    pub fn owned_size_bytes(&self) -> Result<usize, EvidenceV22Error> {
        let input = &self.0;
        let mut size = OwnedBytesV22::new::<Self>();
        let r = &input.record;
        let d = &input.data.detail_json;
        let b = &input.data.billing_json;
        size.text(r.request_id.as_str())?;
        for value in [
            &r.client_request_id,
            &r.requested_model_name,
            &r.resolved_patch_suffix,
            &r.upstream_reported_model,
            &d.client_ip,
            &d.error_summary,
            &d.actual_upstream_method,
        ]
        .into_iter()
        .flatten()
        {
            size.string(value)?;
        }
        for url in [&d.downstream_url, &d.actual_upstream_url]
            .into_iter()
            .flatten()
        {
            size.add(url.owned_capacity())?;
        }
        if let Some(p) = &d.patch {
            size.vec(&p.version_ids)?;
            if let Some(plan) = &p.planned_rules {
                size.vec(plan)?;
            }
            size.vec(&p.overrides)?;
            size.vec(&p.conflicts)?;
        }
        size.usages(&b.usage)?;
        size.images(&b.images)?;
        size.issues(&b.issues)?;
        if let Some(charge) = &b.request_charge {
            size.issues(&charge.issues)?;
        }
        if let Some(tool) = &b.tool {
            size.usages(&tool.usage)?;
            size.images(&tool.images)?;
            size.issues(&tool.issues)?;
        }
        size.vec(&b.fx)?;
        for fx in &b.fx {
            size.vec(&fx.uses)?;
            size.vec(&fx.issues)?;
        }
        size.vec(&input.artifacts)?;
        for artifact in &input.artifacts {
            for hash in [&artifact.content_sha256, &artifact.object_sha256]
                .into_iter()
                .flatten()
            {
                size.string(hash)?;
            }
        }
        Ok(size.finish())
    }
}
