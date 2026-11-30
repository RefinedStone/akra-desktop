//! Owned attention sources sampled from an existing repository kernel.
//! Inbound adapters turn these Core/domain facts into their wire response.

use crate::core::app::ThreadActivitySummary;
use crate::domain::issue_automation::decision::StoredIssueDecision;
use crate::domain::kernel_event::RecordedKernelEvent;
use crate::domain::parallel_mode::PrValidationOperatorSummary;
use crate::domain::planning::RuntimeProjection;

pub(crate) struct RepositoryAttentionSources {
    pub repository_key: String,
    pub workspace_root: String,
    pub planning: Box<RuntimeProjection>,
    pub thread_activity: Vec<ThreadActivitySummary>,
    pub pr_validation: Option<PrValidationOperatorSummary>,
    pub decisions: Vec<StoredIssueDecision>,
    pub recent_turns: Vec<RecordedKernelEvent>,
}
