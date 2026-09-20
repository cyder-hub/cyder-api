use std::sync::Arc;

use cyder_database::{
    error::PersistenceError,
    query_v2::{QueryV2Repository, RequestCostComponentV2, RequestCostSummaryV2},
};
use serde::Serialize;

use super::mutation::AdminMutationRunner;

#[derive(Debug, thiserror::Error)]
pub enum CostFactAdminError {
    #[error("RequestRecord {request_id} was not found")]
    RequestNotFound { request_id: String },
    #[error("CostFact database operation failed")]
    Database,
}

impl CostFactAdminError {
    pub fn is_request_not_found(&self) -> bool {
        matches!(self, Self::RequestNotFound { .. })
    }
}

#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub struct CostFactView {
    pub request_id: String,
    pub request_record_id: i64,
    pub summary: RequestCostSummaryV2,
    pub components: Vec<RequestCostComponentV2>,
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

    pub async fn get(&self, request_id: &str) -> Result<CostFactView, CostFactAdminError> {
        let database = self.mutation_runner.database();
        let request = QueryV2Repository::get_request(&database, request_id.to_owned())
            .await
            .map_err(|error| map_request_read_error(error, request_id))?;
        let components = QueryV2Repository::load_cost_components(&database, request.record_id)
            .await
            .map_err(|_| CostFactAdminError::Database)?;
        Ok(CostFactView {
            request_id: request.request_id,
            request_record_id: request.record_id,
            summary: request.cost,
            components,
        })
    }
}

fn map_request_read_error(error: PersistenceError, request_id: &str) -> CostFactAdminError {
    match error {
        PersistenceError::NotFound(_) => CostFactAdminError::RequestNotFound {
            request_id: request_id.to_owned(),
        },
        _ => CostFactAdminError::Database,
    }
}
