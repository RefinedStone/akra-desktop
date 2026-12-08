use std::path::Path;
use std::sync::Arc;

use anyhow::Result;

use crate::application::port::inbound::planning_recovery_port::{
    PlanningLegacyImportResponse, PlanningRecoveryPort, PlanningRecoveryResponse,
};
use crate::application::port::outbound::planning_legacy_namespace_port::PlanningLegacyNamespacePort;

/// 쓰기 가능한 planning 서비스 그래프를 초기화하지 않고 복구 진단과 구형 DB 가져오기를 제공한다.
pub(crate) struct PlanningRecoveryService {
    legacy_namespace: Arc<dyn PlanningLegacyNamespacePort>,
}

impl PlanningRecoveryService {
    pub(crate) fn new(legacy_namespace: Arc<dyn PlanningLegacyNamespacePort>) -> Self {
        Self { legacy_namespace }
    }
}

impl PlanningRecoveryPort for PlanningRecoveryService {
    fn diagnose(&self, workspace: &Path) -> Result<PlanningRecoveryResponse> {
        self.legacy_namespace.inspect(workspace)
    }

    fn import_legacy(
        &self,
        workspace: &Path,
        source: &Path,
    ) -> Result<PlanningLegacyImportResponse> {
        self.legacy_namespace.import(workspace, source)
    }
}
