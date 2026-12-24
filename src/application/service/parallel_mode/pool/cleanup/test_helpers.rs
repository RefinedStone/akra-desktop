use super::*;
use crate::application::port::outbound::parallel_mode_runtime_port::ParallelModeRuntimePort;
use crate::application::port::outbound::planning_authority_port::PlanningAuthorityPort;
use crate::application::service::parallel_mode::pool::allocation_lock::acquire_pool_mutation_lock;
use crate::domain::parallel_mode::ParallelModeSlotLeaseState;

pub(crate) fn cleanup_slot_to_ref_with_hooks<BeforeDetach, AfterDetach>(
    planning_authority: &dyn PlanningAuthorityPort,
    runtime: &dyn ParallelModeRuntimePort,
    identity: &PoolSlotCleanupIdentity<'_>,
    baseline_ref: &str,
    before_detach: BeforeDetach,
    after_detach: AfterDetach,
) -> bool
where
    BeforeDetach: FnOnce(),
    AfterDetach: FnOnce(),
{
    let Ok(mutation_lock) =
        acquire_pool_mutation_lock(planning_authority, runtime, identity.repo_root)
    else {
        return false;
    };
    let Ok(projection) = planning_authority.load_runtime_projections(identity.repo_root) else {
        return false;
    };
    let authority = match projection.slot_leases.get(identity.slot_id) {
        Some(lease) if lease.state == ParallelModeSlotLeaseState::CleanupPending => {
            PoolSlotCleanupLeaseAuthority::CleanupPending(lease)
        }
        None => PoolSlotCleanupLeaseAuthority::NoLease,
        Some(_) => return false,
    };
    cleanup_slot_to_ref_with_hooks_locked(
        planning_authority,
        runtime,
        identity,
        baseline_ref,
        authority,
        &mutation_lock,
        (before_detach, after_detach),
    )
    .is_ok()
}
