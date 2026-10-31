use std::sync::Arc;

use cyder_database::query_v2::v24::{RequestDetailV24, RequestQueryRepositoryV24};
use serde::Serialize;

use super::{mutation::AdminMutationRunner, request_record::RequestRecordReadError};

#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub struct CostFactView {
    #[serde(flatten)]
    pub request: RequestDetailV24,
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
            RequestQueryRepositoryV24::get_detail(&database, request_id.to_owned()).await?;
        Ok(CostFactView { request })
    }
}
