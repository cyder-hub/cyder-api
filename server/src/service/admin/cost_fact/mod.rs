use std::sync::Arc;

use cyder_database::query_v2::v22::{RequestDetailV22, RequestQueryRepositoryV22};
use cyder_domain::request_evidence::v22::SavedPriceAmountsV22;
use serde::Serialize;

use super::{mutation::AdminMutationRunner, request_record::RequestRecordReadError};

#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub struct CostFactView {
    #[serde(flatten)]
    pub request: RequestDetailV22,
    pub pricing: SavedPriceAmountsV22,
    pub tool_pricing: Option<SavedPriceAmountsV22>,
}

pub struct CostFactAdminService {
    mutation_runner: Arc<AdminMutationRunner>,
}

impl CostFactAdminService {
    pub(crate) fn new(mutation_runner: Arc<AdminMutationRunner>) -> Self {
        Self { mutation_runner }
    }

    #[cfg(test)]
    pub(crate) fn mutation_runner(&self) -> &Arc<AdminMutationRunner> {
        &self.mutation_runner
    }

    pub async fn get(&self, request_id: &str) -> Result<CostFactView, RequestRecordReadError> {
        let database = self.mutation_runner.database();
        let request =
            RequestQueryRepositoryV22::get_detail(&database, request_id.to_owned()).await?;
        let (pricing, tool_pricing) = request.pricing_amounts()?;
        Ok(CostFactView {
            request,
            pricing,
            tool_pricing,
        })
    }
}
