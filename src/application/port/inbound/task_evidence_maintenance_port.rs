//! Operator maintenance is an application command; the CLI owns argument and terminal I/O.
use anyhow::Result;

use crate::application::port::task_evidence_maintenance_contract::{
    TaskEvidenceMaintenanceBatchReport, TaskEvidenceMaintenancePlan, TaskEvidenceMaintenanceQuery,
    TaskEvidenceRetirementHistoryPage, TaskEvidenceRetirementHistoryQuery,
};

pub(crate) trait TaskEvidenceMaintenancePort: Send + Sync {
    fn preview(&self, query: &TaskEvidenceMaintenanceQuery) -> Result<TaskEvidenceMaintenancePlan>;

    fn apply(
        &self,
        plan: TaskEvidenceMaintenancePlan,
        confirm: &mut dyn FnMut(&TaskEvidenceMaintenancePlan) -> Result<bool>,
    ) -> Result<Option<TaskEvidenceMaintenanceBatchReport>>;

    fn history(
        &self,
        query: &TaskEvidenceRetirementHistoryQuery,
    ) -> Result<TaskEvidenceRetirementHistoryPage>;
}
