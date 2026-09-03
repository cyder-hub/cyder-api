use std::fmt;

use serde::Serialize;

use crate::service::lifecycle::{
    TaskFailureCategory, TaskPolicy, TaskState, TaskSupervisionSnapshot,
};

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub(super) struct TaskSupervisionResponse {
    pub(super) evaluated_at: i64,
    pub(super) summary: TaskSupervisionSummaryResponse,
    pub(super) tasks: Vec<TaskSupervisionItemResponse>,
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
pub(super) struct TaskSupervisionSummaryResponse {
    pub(super) total: usize,
    pub(super) disabled: usize,
    pub(super) running: usize,
    pub(super) degraded: usize,
    pub(super) failed: usize,
    pub(super) stopping: usize,
    pub(super) stopped: usize,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub(super) struct TaskSupervisionItemResponse {
    pub(super) task_id: &'static str,
    pub(super) policy: TaskPolicyResponse,
    pub(super) state: TaskStateResponse,
    pub(super) started_at: Option<i64>,
    pub(super) last_success_at: Option<i64>,
    pub(super) last_failure_at: Option<i64>,
    pub(super) failure_category: Option<TaskFailureCategoryResponse>,
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(super) enum TaskPolicyResponse {
    Critical,
    Degradable,
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(super) enum TaskStateResponse {
    Disabled,
    Starting,
    Running,
    Degraded,
    Failed,
    Stopping,
    Stopped,
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(super) enum TaskFailureCategoryResponse {
    TickFailed,
    UnexpectedReturn,
    Panic,
    JoinFailed,
}

pub(super) struct TaskSupervisionProjectionError {
    #[allow(dead_code)]
    private_detail: Option<String>,
}

impl TaskSupervisionProjectionError {
    fn lifecycle_invariant() -> Self {
        Self {
            private_detail: None,
        }
    }

    #[cfg(test)]
    pub(super) fn with_private_detail_for_test(private_detail: impl Into<String>) -> Self {
        Self {
            private_detail: Some(private_detail.into()),
        }
    }

    pub(super) fn into_manager_error(self) -> crate::controller::error::ManagerApiError {
        crate::error_event!("task_supervision.manager_projection_invariant");
        crate::controller::error::ManagerApiError::InternalServerError(None)
    }
}

impl fmt::Debug for TaskSupervisionProjectionError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("TaskSupervisionProjectionError")
    }
}

pub(super) fn project_task_supervision(
    snapshot: TaskSupervisionSnapshot,
) -> Result<TaskSupervisionResponse, TaskSupervisionProjectionError> {
    let summary = snapshot
        .summary
        .ok_or_else(TaskSupervisionProjectionError::lifecycle_invariant)?;
    Ok(TaskSupervisionResponse {
        evaluated_at: snapshot.evaluated_at,
        summary: TaskSupervisionSummaryResponse {
            total: summary.total,
            disabled: summary.disabled,
            running: summary.running,
            degraded: summary.degraded,
            failed: summary.failed,
            stopping: summary.stopping,
            stopped: summary.stopped,
        },
        tasks: snapshot
            .tasks
            .into_iter()
            .map(|task| TaskSupervisionItemResponse {
                task_id: task.task_id.as_str(),
                policy: task.policy.into(),
                state: task.state.into(),
                started_at: task.started_at,
                last_success_at: task.last_success_at,
                last_failure_at: task.last_failure_at,
                failure_category: task.failure_category.map(Into::into),
            })
            .collect(),
    })
}

impl From<TaskPolicy> for TaskPolicyResponse {
    fn from(value: TaskPolicy) -> Self {
        match value {
            TaskPolicy::Critical => Self::Critical,
            TaskPolicy::Degradable => Self::Degradable,
        }
    }
}

impl From<TaskState> for TaskStateResponse {
    fn from(value: TaskState) -> Self {
        match value {
            TaskState::Disabled => Self::Disabled,
            TaskState::Starting => Self::Starting,
            TaskState::Running => Self::Running,
            TaskState::Degraded => Self::Degraded,
            TaskState::Failed => Self::Failed,
            TaskState::Stopping => Self::Stopping,
            TaskState::Stopped => Self::Stopped,
        }
    }
}

impl From<TaskFailureCategory> for TaskFailureCategoryResponse {
    fn from(value: TaskFailureCategory) -> Self {
        match value {
            TaskFailureCategory::TickFailed => Self::TickFailed,
            TaskFailureCategory::UnexpectedReturn => Self::UnexpectedReturn,
            TaskFailureCategory::Panic => Self::Panic,
            TaskFailureCategory::JoinFailed => Self::JoinFailed,
        }
    }
}
