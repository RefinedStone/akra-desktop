use crate::application::port::inbound::task_delivery_evidence_port::TaskDeliveryEvidenceGatePort;
use crate::application::port::outbound::parallel_mode_runtime_port::ParallelModeRuntimePort;
use crate::application::port::outbound::planning_authority_port::PlanningAuthorityPort;
use crate::application::service::parallel_mode::distributor::work_permits::select_permitted_queue_head;
use crate::application::service::parallel_mode::pool::PoolRuntimeContext;

pub(crate) fn test_select_permitted_queue_head(
    authority: &dyn PlanningAuthorityPort,
    runtime: &dyn ParallelModeRuntimePort,
    evidence_gate: &dyn TaskDeliveryEvidenceGatePort,
    context: &mut PoolRuntimeContext,
    allow_cleanup_probe: bool,
) -> Result<Option<usize>, String> {
    select_permitted_queue_head(
        authority,
        runtime,
        evidence_gate,
        None,
        context,
        allow_cleanup_probe,
    )
}
