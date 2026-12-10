use crate::domain::work_context::turn_delivery::TurnContextDelivery;
use anyhow::Result;

use crate::domain::work_context::path_observation::{
    PathAssociation, PathObservationReport, PathObservationSkip,
};

use crate::domain::work_context::{
    ContextManifest, ContextMetadataEdit, ContextPreference, ExternalResourceRef,
};

/*
 * 작업 컨텍스트 장부이다 (plan 22). 외부 문서와, 그 문서가 어느 범위(스레드 등)에서 나왔는지를 저장한다.
 * 범위는 `(scope_kind, scope_id)` 로 적는다. 스레드는 수집기가 잇고, 저장소·작업·경로는 사람이나 AI 가 직접 잇는다
 * (A03). 저장소 범위의 id 는 저장소 식별자, 작업과 경로 범위의 id 는 `[저장소 식별자, 값]` JSON 배열이다.
 */
pub const WORK_CONTEXT_SCOPE_THREAD: &str = "thread";
pub const WORK_CONTEXT_SCOPE_REPOSITORY: &str = "repository";
pub const WORK_CONTEXT_SCOPE_TASK: &str = "task";
pub const WORK_CONTEXT_SCOPE_PATH: &str = "path";
pub const WORK_CONTEXT_SCOPE_PIN: &str = "context_pin";
pub const WORK_CONTEXT_SCOPE_EXCLUDE: &str = "context_exclude";

pub fn preference_scope_kind(preference: ContextPreference) -> Option<&'static str> {
    match preference {
        ContextPreference::Automatic => None,
        ContextPreference::Pin => Some(WORK_CONTEXT_SCOPE_PIN),
        ContextPreference::Exclude => Some(WORK_CONTEXT_SCOPE_EXCLUDE),
    }
}

/// 범위 하나에서 본 문서이다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkContextLink {
    pub resource: ExternalResourceRef,
    /// 어디서 나왔는지이다: `user`, `agent`, `tool`.
    pub source: String,
    /// 처음 본 시각 (RFC 3339) 이다.
    pub first_seen_at: String,
    /// 마지막으로 확인한 문서의 버전과 그 시각이다 (plan 22 2단계). 확인한 적이 없으면 없다.
    pub checked_version: Option<ResourceVersionCheck>,
    /// 이 범위가 읽은 버전이다. 확인한 버전과 다르면 문서가 바뀐 것이다.
    pub read_version: Option<String>,
}

/// 문서의 버전을 확인한 결과이다. 문서마다 하나이고 모든 범위가 같이 쓴다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResourceVersionCheck {
    pub version: String,
    /// 확인한 시각 (RFC 3339) 이다.
    pub checked_at: String,
}

pub trait WorkContextStorePort: Send + Sync {
    fn reserve_turn_context(
        &self,
        _repository: &str,
        _delivery: &TurnContextDelivery,
    ) -> Result<()> {
        anyhow::bail!("context turn receipt storage is unavailable")
    }

    fn accept_turn_context(
        &self,
        _repository: &str,
        _delivery: &TurnContextDelivery,
        _turn_id: &str,
    ) -> Result<()> {
        anyhow::bail!("context turn receipt storage is unavailable")
    }

    fn save_path_observation(
        &self,
        _repository: &str,
        _thread_id: &str,
        _turn_id: &str,
        _links: &[PathAssociation],
        _skipped: &[PathObservationSkip],
    ) -> Result<()> {
        anyhow::bail!("context path observation storage is unavailable")
    }

    fn path_observation(
        &self,
        _repository: &str,
        _thread_id: &str,
        _turn_id: &str,
    ) -> Result<Option<PathObservationReport>> {
        anyhow::bail!("context path observation storage is unavailable")
    }

    fn save_manifest(&self, _repository: &str, _manifest: &ContextManifest) -> Result<()> {
        anyhow::bail!("context manifest storage unavailable")
    }

    fn load_manifest(&self, _repository: &str, _id: &str) -> Result<Option<ContextManifest>> {
        anyhow::bail!("context manifest storage unavailable")
    }

    /// Replace the explicit choice atomically; automatic removes both choices.
    fn set_repository_preference(
        &self,
        repository: &str,
        resource: &ExternalResourceRef,
        preference: ContextPreference,
    ) -> Result<()>;

    /// 문서들을 범위에 잇는다. 이미 이어진 문서는 그대로 둔다.
    fn link_resources(
        &self,
        scope_kind: &str,
        scope_id: &str,
        source: &str,
        resources: &[ExternalResourceRef],
    ) -> Result<()>;

    /// 범위에 이어진 문서들이다. 처음 본 순서이다.
    fn links(&self, scope_kind: &str, scope_id: &str) -> Result<Vec<WorkContextLink>>;

    /// Scope links whose metadata matches, including repository pins for the caller's overrides.
    fn search_links(
        &self,
        _scope_kind: &str,
        _scope_id: &str,
        _repository: &str,
        _query: &str,
    ) -> Result<Vec<WorkContextLink>> {
        anyhow::bail!("context metadata search is unavailable")
    }

    fn edit_metadata(
        &self,
        _scope_kind: &str,
        _scope_id: &str,
        _resource: &ExternalResourceRef,
        _edit: ContextMetadataEdit,
    ) -> Result<()> {
        anyhow::bail!("context metadata editing is unavailable")
    }

    /// 범위에서 마지막으로 읽은 위치이다. 수집기가 같은 기록을 다시 읽지 않게 한다.
    fn scan_marker(&self, scope_kind: &str, scope_id: &str) -> Result<Option<String>>;

    fn set_scan_marker(&self, scope_kind: &str, scope_id: &str, marker: &str) -> Result<()>;

    /// 문서의 지금 버전과 확인한 시각을 적는다. 이전 확인을 덮어쓴다.
    fn record_resource_version(
        &self,
        resource: &ExternalResourceRef,
        check: &ResourceVersionCheck,
    ) -> Result<()>;

    /// 범위가 읽은 버전을 적는다. `replace` 가 아니면 이미 적힌 값을 그대로 둔다 (처음 확인이 기준이 된다).
    fn set_read_version(
        &self,
        scope_kind: &str,
        scope_id: &str,
        resource: &ExternalResourceRef,
        version: &str,
        replace: bool,
    ) -> Result<()>;
}
