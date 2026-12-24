use crate::application::port::inbound::planning_projection_port::{
    PlanningApplicationProjection, PlanningProjectionPort,
};
use crate::application::service::planning::runtime::facade::PlanningRuntimeFacadeService;

impl PlanningProjectionPort for PlanningRuntimeFacadeService {
    fn load_application_projection(
        &self,
        workspace_directory: &str,
    ) -> anyhow::Result<PlanningApplicationProjection> {
        self.inspect_runtime_projection(workspace_directory)
            .map(|projection| PlanningApplicationProjection::from_runtime_projection(&projection))
    }
}
