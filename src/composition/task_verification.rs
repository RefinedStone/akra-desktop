//! Execution is wired only into a live repository kernel after its OS lock is acquired.
use std::sync::Arc;
use std::time::Instant;

use anyhow::Result;

use crate::adapter::outbound::db::SqlitePlanningAuthorityAdapter;
use crate::adapter::outbound::git::parallel_mode_runtime::GitParallelModeRuntimeAdapter;
use crate::adapter::outbound::git::task_verification::GitTaskVerificationRunnerAdapter;
use crate::application::service::task_verification::{
    TaskVerificationDependencies, TaskVerificationHandle, TaskVerificationService, VerificationWake,
};
use crate::composition::native_client_runtime::NativeClientRuntime;
use crate::composition::native_client_runtime::feature::KernelFeature;
use crate::composition::native_client_runtime::journal::KernelJournal;

const FEATURE_NAME: &str = "task_verification";

/// 끝난 검증을 저장한다. 저장한 사실은 증거 기능이 기록으로 전달한다.
struct TaskVerificationFeature(Arc<TaskVerificationService>);

impl KernelFeature for TaskVerificationFeature {
    fn name(&self) -> &'static str {
        FEATURE_NAME
    }

    fn catch_up(&mut self, _now: Instant, _journal: &mut KernelJournal) {}

    fn run(&mut self, now: Instant, _journal: &mut KernelJournal) -> bool {
        self.0.poll(now)
    }

    fn next_deadline(&self) -> Option<Instant> {
        self.0.next_deadline()
    }

    fn has_pending(&self) -> bool {
        self.0.has_pending()
    }

    // A post-turn worker may still hold a strong service reference, so dropping this one is not enough.
    fn shutdown(&mut self) {
        self.0.shutdown();
    }
}

/// 검증을 런타임의 것으로 만든다. 실패하면 붙이지 않고 그 서비스를 닫는다.
pub(in crate::composition) fn attach(
    runtime: &mut NativeClientRuntime,
    service: Arc<TaskVerificationService>,
    handle: &TaskVerificationHandle,
) -> Result<()> {
    // Refuse before the recovery write: a second owner would close the first owner's running checks.
    anyhow::ensure!(
        !runtime.has_feature(FEATURE_NAME),
        "host verification is already attached to this runtime"
    );
    let attached = service
        .initialize_live_owner(
            &chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
        )
        .and_then(|()| handle.attach(&service));
    if let Err(error) = attached {
        service.shutdown();
        return Err(error);
    }
    runtime.attach_feature(Box::new(TaskVerificationFeature(service)));
    Ok(())
}

/// 저장소 커널 owner 만 부른다. 실패하면 검증은 쓸 수 없고(fail-closed) recipe 가 있는 완료는 보류된다.
pub(in crate::composition) fn attach_owned(
    runtime: &mut NativeClientRuntime,
    handle: &TaskVerificationHandle,
    build: impl FnOnce(VerificationWake) -> Result<Arc<TaskVerificationService>>,
) -> Option<Arc<TaskVerificationService>> {
    let waker = runtime.host_waker();
    let attached = build(Arc::new(move || waker.wake()))
        .and_then(|service| attach(runtime, service.clone(), handle).map(|()| service));
    match attached {
        Ok(service) => Some(service),
        Err(error) => {
            tracing::warn!(
                error = %format!("{error:#}"),
                "host verification is unavailable; completions with a verification recipe stay held"
            );
            None
        }
    }
}

pub(crate) fn build(
    workspace: &str,
    wake: VerificationWake,
    admission: Arc<crate::application::service::issue_binding_admission::IssueBindingAdmission>,
    issues: Arc<dyn crate::application::port::outbound::issue_automation_store_port::IssueAutomationStorePort>,
) -> Result<Arc<TaskVerificationService>> {
    let store = Arc::new(SqlitePlanningAuthorityAdapter::new());
    Ok(Arc::new(
        TaskVerificationService::new(TaskVerificationDependencies {
            workspace: workspace.to_owned(),
            repository: store.clone(),
            artifacts: super::task_evidence::artifacts(),
            runtime: Arc::new(GitParallelModeRuntimeAdapter::new()),
            authority: store,
            runner: Arc::new(GitTaskVerificationRunnerAdapter::new()),
            spawn: Arc::new(|work, recover| {
                super::core_effect_worker::try_spawn_worker_with_panic_fallback(work, recover)
                    .map(|_| ())
            }),
            wake,
        })?
        .with_issue_binding_admission(admission, issues),
    ))
}
