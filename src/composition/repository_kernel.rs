//! 저장소당 커널 하나이다 (plan 18 K3-4). 커널 단위는 planning 기준 데이터와 같은 저장소이다. 한 저장소의
//! worktree 들은 큐와 병렬 상태를 함께 쓰므로 한 커널을 쓴다. 병렬 슬롯 worktree(`akra-agent/slot-*`)는 이
//! 커널이 관리하는 작업 공간이고, 커널을 만들지 않는다. 그 안에서 붙으면 거절한다.
//!
//! 조립 순서: 저장소 잠금을 잡고, 런타임을 조립하고, 병렬 보기를 정하고, 커널 호스트를 시작한다.
//!
//! 저장소별 커널 목록(`RepositoryKernelRegistry`, K3-5)은 저장소마다 커널 하나를 처음 붙을 때 만든다. 커널의 작업
//! 공간은 어느 worktree 에서 붙어도 저장소의 대표 checkout 이다. 클라이언트가 모두 떠나도 커널은 남는다. 자동
//! 후속과 병렬 배분은 클라이언트 없이도 돌아야 하기 때문이다. Gateway 가 끝날 때 `shutdown` 이 커널마다 병렬
//! 작업 스레드를 멈추고, 호스트 스레드를 끝내고, 잠금을 푼다. 접속이 목록을 아직 쥐고 있어도 같다.
//!
//! 커널 내리기: 붙은 클라이언트가 없고 남은 일이 없는 채로 `KERNEL_IDLE_UNLOAD_AFTER` 가 지난 커널은
//! `unload_idle_kernels` 가 같은 순서로 멈추고 잠금을 푼다. 마지막 접속이 transient 였으면 대기 없이 내린다. 그래야 같은 저장소의 TUI 가 시작할 수 있다. 다음 붙기가
//! 커널을 다시 만든다. 남은 일은 `NativeClientRuntime::has_remaining_work` 가 정한다.

#[cfg(test)]
mod restart_tests;
mod storage;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, TryLockError};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};

use crate::adapter::outbound::app_server::SharedAppServer;

use crate::adapter::outbound::db::{SqlitePlanningAuthorityAdapter, StoredPlanning};
use crate::adapter::outbound::filesystem::{
    RepositoryKernelLock, RepositoryKernelLockAdapter, RepositoryKernelOwner,
};
use crate::application::port::inbound::work_context_port::WorkContextPort;
use crate::application::port::outbound::{
    IssueAutomationRestartEntry, IssueAutomationRestartRegistryPort,
};
use crate::application::service::issue_binding_admission::IssueBindingAdmission;
use crate::application::service::issue_collection::IssueCollectionService;
use crate::application::service::planning::PlanningValidationService;
#[cfg(test)]
use crate::composition::issue_collection::build_for_kernel_test_with_admission as build_issue_collection;
use crate::composition::production;
use crate::core::attention::RepositoryAttentionSources;
use crate::domain::issue_automation::IssueAutomationAutonomy;
use crate::domain::issue_automation::autonomy::IssueAutonomyProjection;
use crate::domain::planning::{PlanningWorkspaceFiles, RuntimeProjection};
use crate::kernel::kernel_host::{KernelCallError, KernelClientHandle, KernelHost};
use crate::kernel::native_client_runtime::NativeClientRuntime;
use crate::kernel::repository_observer::RepositoryObservation;

/// 클라이언트도 남은 일도 없는 커널을 내리기까지 기다리는 시간이다 (10분). 잠깐 떠났다 돌아오는 클라이언트가
/// 커널을 다시 만들지 않게 한다.
pub(crate) const KERNEL_IDLE_UNLOAD_AFTER: Duration = Duration::from_secs(10 * 60);

pub(crate) struct RepositoryKernel {
    // 필드는 선언 순서대로 버려진다. 호스트 스레드가 먼저 끝나고, 그 뒤에 잠금이 풀린다.
    host: KernelHost,
    extensions: Arc<crate::composition::repository_extensions::RepositoryExtensions>,
    lock: RepositoryKernelLock,
    workspace_root: String,
}

impl RepositoryKernel {
    /// 저장소 신원이다. 같은 저장소의 worktree 들은 같은 값을 갖는다.
    pub(crate) fn repository_key(&self) -> &str {
        self.lock.repository_key()
    }

    /// 커널의 작업 공간이다. 병렬 tick 은 이 폴더에서 돈다.
    pub(crate) fn workspace_root(&self) -> &str {
        &self.workspace_root
    }

    pub(crate) fn attach(&self) -> Result<KernelClientHandle, KernelCallError> {
        self.host.attach()
    }

    fn attach_with_lifetime(&self, transient: bool) -> Result<KernelClientHandle, KernelCallError> {
        if transient {
            self.host.attach_with_lifetime(true)
        } else {
            self.attach()
        }
    }

    fn idle_long_enough(&self, now: Instant) -> bool {
        !self.extensions.busy()
            && self.host.idle_for(now).is_some_and(|idle| {
                self.host.idle_is_transient() || idle >= KERNEL_IDLE_UNLOAD_AFTER
            })
    }
}

/// 저장소 하나의 커널 자리이다. 커널을 만들거나 멈추는 동안 이 자리만 잠근다. 다른 저장소의 붙기는 기다리지 않는다.
#[derive(Default)]
struct RepositoryKernelEntry {
    kernel: Mutex<Option<RepositoryKernel>>,
}

impl RepositoryKernelEntry {
    fn lock(&self) -> MutexGuard<'_, Option<RepositoryKernel>> {
        self.kernel
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// 커널이 있으면 멈추고 잠금을 푼다. 버리는 쪽이 호스트 스레드가 끝날 때까지 기다린다. 자리 잠금을 쥔 채
    /// 버리므로, 같은 저장소의 다음 붙기는 이전 커널이 잠금을 푼 뒤에 커널을 만든다.
    fn stop_kernel(&self) {
        let mut slot = self.lock();
        if let Some(kernel) = slot.as_ref() {
            kernel.extensions.shutdown();
        }
        *slot = None;
    }

    /// 오래 한가한 커널을 내린다. 커널을 만들거나 붙는 중인 자리는 건너뛴다.
    fn unload_if_idle(&self, now: Instant) -> bool {
        let mut kernel = match self.kernel.try_lock() {
            Ok(kernel) => kernel,
            Err(TryLockError::Poisoned(poisoned)) => poisoned.into_inner(),
            Err(TryLockError::WouldBlock) => return false,
        };
        if !kernel
            .as_ref()
            .is_some_and(|kernel| kernel.idle_long_enough(now))
        {
            return false;
        }
        *kernel = None;
        true
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RepositoryRestartOutcome {
    Started,
    AlreadyRunning,
    Ineligible,
    Unsupported,
}

fn verify_restart_identity(
    candidate: &IssueAutomationRestartEntry,
    expected: &IssueAutomationRestartEntry,
    lock: &RepositoryKernelLock,
) -> Result<()> {
    let current = production::issue_automation_restart_target(&candidate.workspace_root)?
        .context("registered checkout no longer has an existing Git identity")?;
    if current != *expected || lock.repository_key() != expected.repository_key {
        bail!("registered repository identity or primary checkout changed during restart");
    }
    Ok(())
}

#[cfg(test)]
type RestartRuntimeFactory = Arc<
    dyn Fn(
            &str,
            Arc<IssueCollectionService>,
            Arc<IssueBindingAdmission>,
        ) -> Result<NativeClientRuntime>
        + Send
        + Sync,
>;

/// 저장소별 커널 목록이다. Gateway 가 비동기 접속 사이에서 함께 쓴다.
#[derive(Default)]
pub(crate) struct RepositoryKernelRegistry {
    // 목록 잠금은 자리를 찾거나 넣을 때만 잡는다.
    repositories: Mutex<BTreeMap<String, Arc<RepositoryKernelEntry>>>,
    stopped: AtomicBool,
    local_extensions:
        Mutex<Option<Arc<crate::application::service::kernel_extensions::ExtensionService>>>,
    /// 커널이 붙을 app-server 이다. 없으면 커널마다 자기 app-server 를 띄운다 (시험).
    app_server: Option<SharedAppServer>,
    providers: Option<super::provider_credentials::ProviderServices>,
    work_context: Option<Arc<dyn WorkContextPort>>,
    idle_notification: Mutex<Option<std::task::Waker>>,
    #[cfg(test)]
    restart_runtime: Option<RestartRuntimeFactory>,
    /// 붙기가 새 커널을 만들 때 쓰는 시험 런타임이다. 없으면 실제 app-server 를 쓰는 런타임이다.
    #[cfg(test)]
    attach_runtime: Option<RestartRuntimeFactory>,
}

fn is_permanently_invalid_restart_candidate(error: &anyhow::Error) -> bool {
    let missing_workspace = error.chain().any(|cause| {
        cause
            .downcast_ref::<std::io::Error>()
            .is_some_and(|io| io.kind() == std::io::ErrorKind::NotFound)
    });
    let replaced_repository =
        format!("{error:#}").contains("restart workspace has no existing repository incarnation");
    missing_workspace || replaced_repository
}

/// A running kernel reports an invalid plan. The rules are the same as in its runtime projection.
fn stored_planning_is_valid(planning: &StoredPlanning, root: &Path) -> bool {
    let validation = PlanningValidationService::new();
    let Ok(tasks) = serde_json::to_string(&planning.tasks) else {
        return false;
    };
    let mut result = validation.validate_workspace_files(PlanningWorkspaceFiles {
        directions: &planning.directions,
        task_authority_json: &tasks,
        result_output_markdown: &planning.result_output,
    });
    validation.validate_direction_supporting_files(
        &planning.directions,
        // On Unix a supporting file can stay in the workspace. On Windows only the store counts.
        |path| {
            let in_workspace = || crate::secure_fs::read_optional_file(root, Path::new(path));
            planning.documents.contains_key(path)
                || (cfg!(not(windows)) && matches!(in_workspace(), Ok(Some(_))))
        },
        &mut result.report,
    );
    result.is_valid()
}

/// A stopped kernel changes nothing, so the stores are the complete answer unless they hold work that only a running
/// kernel can judge.
fn stopped_attention_sources(
    target: IssueAutomationRestartEntry,
) -> Result<RepositoryAttentionSources> {
    let location = SqlitePlanningAuthorityAdapter::resolve_authority_location_for_read(
        &target.workspace_root,
    )?
    .context("repository kernel location is missing")?;
    if RepositoryKernelLockAdapter::another_process_may_hold(&location)? {
        bail!("another process may run the repository kernel");
    }
    let planning = SqlitePlanningAuthorityAdapter::stored_planning(&location)?;
    let root = Path::new(&location.canonical_repo_root);
    if SqlitePlanningAuthorityAdapter::attention_needs_running_kernel(&location)?
        || planning.is_some_and(|planning| !stored_planning_is_valid(&planning, root))
    {
        bail!("repository kernel is not running");
    }
    // The list itself leaves unreadable offers out. Without a kernel that would look like nothing waits.
    super::pr_creation_offer::attention_items(PathBuf::from(&location.runtime_dir))?;
    Ok(RepositoryAttentionSources {
        repository_key: target.repository_key,
        workspace_root: target.workspace_root,
        planning: Box::new(RuntimeProjection::uninitialized()),
        thread_activity: Vec::new(),
        pr_validation: None,
        decisions: Vec::new(),
        recent_turns: Vec::new(),
    })
}

fn running_inbox(
    kernel: &Option<RepositoryKernel>,
) -> Result<crate::kernel::kernel_host::KernelInbox> {
    Ok(kernel
        .as_ref()
        .context("repository kernel is not running")?
        .host
        .reader())
}

impl RepositoryKernelRegistry {
    /// Resolve existing authority only. A fleet read must never create an entry or retain a client.
    /// `None` means that no kernel ever ran for this folder, so nothing can wait in it.
    pub(crate) fn fleet_attention_sources(
        &self,
        workspace: &str,
    ) -> Result<Option<RepositoryAttentionSources>> {
        self.ensure_running()?;
        let target = match production::issue_automation_restart_target(workspace) {
            Ok(Some(target)) => target,
            // Automatic restart covers Git repositories only, but a folder outside Git can have a kernel too.
            Ok(None) => match production::existing_folder_kernel_target(workspace)? {
                Some(target) => target,
                None => return Ok(None),
            },
            Err(error) if is_permanently_invalid_restart_candidate(&error) => return Ok(None),
            Err(error) => return Err(error),
        };
        let entry = self.entry_of(&target);
        // A person waits for this answer, so a busy entry is an error and not a wait.
        let reader = match &entry {
            Some(entry) => entry
                .kernel
                .try_lock()
                .map_err(|_| anyhow::anyhow!("repository kernel is transitioning"))?
                .as_ref()
                .map(|kernel| kernel.host.reader()),
            None => None,
        };
        let Some(reader) = reader else {
            return stopped_attention_sources(target).map(Some);
        };
        let (view, live) = reader.attention_view(Duration::from_secs(2))?;
        Ok(Some(RepositoryAttentionSources {
            repository_key: target.repository_key,
            workspace_root: target.workspace_root,
            planning: view.snapshot.planning_parallel.planning_runtime,
            thread_activity: view.thread_activity,
            pr_validation: view.parallel.supervisor.and_then(|s| s.pr_validation),
            decisions: live.decisions,
            recent_turns: live.recent_turns,
        }))
    }
    /// Record a client turn end in an already running kernel (#2818). Never starts a kernel. Call it on a worker:
    /// it waits while another call holds the repository entry, because nothing repeats a dropped observation.
    pub(crate) fn record_observed_turn_end(
        &self,
        workspace: &str,
        thread_id: String,
        turn_id: String,
        outcome: crate::domain::kernel_event::TurnEndOutcome,
    ) -> Result<()> {
        let (_, entry) = self.running_entry(workspace)?;
        let inbox = running_inbox(&entry.lock())?;
        inbox.record_observed_turn_end(thread_id, turn_id, outcome)?;
        Ok(())
    }

    /// Record correlated PR creation evidence in an already running kernel (#2819). Never starts a kernel.
    /// It waits for a busy entry in the same way as `record_observed_turn_end`.
    pub(crate) fn record_pr_creation_observed(
        &self,
        workspace: &str,
        observation: crate::domain::pr_creation_offer::PrCreationObservation,
        poll: crate::domain::pr_creation_offer::PrPollEvidence,
    ) -> Result<()> {
        let (_, entry) = self.running_entry(workspace)?;
        let inbox = running_inbox(&entry.lock())?;
        inbox.record_pr_creation_observed(observation, poll)?;
        Ok(())
    }

    fn running_entry(
        &self,
        workspace: &str,
    ) -> Result<(IssueAutomationRestartEntry, Arc<RepositoryKernelEntry>)> {
        self.ensure_running()?;
        let target = production::issue_automation_restart_target(workspace)?
            .context("repository kernel identity unavailable")?;
        let entry = self
            .entry_of(&target)
            .context("repository kernel is not running")?;
        Ok((target, entry))
    }

    fn entry_of(&self, target: &IssueAutomationRestartEntry) -> Option<Arc<RepositoryKernelEntry>> {
        self.repositories
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get(&target.repository_key)
            .cloned()
    }

    /// Restore one discovered repository without creating a client. The registry is only a locator.
    pub(crate) fn restore_registered(
        &self,
        candidate: &IssueAutomationRestartEntry,
        registry: &dyn IssueAutomationRestartRegistryPort,
    ) -> Result<RepositoryRestartOutcome> {
        self.restore_registered_with(candidate, registry, |workspace, admission| {
            production::recover_pending_issue_interventions_for_restart(
                workspace,
                &candidate.repository_key,
            )?;
            Ok(super::issue_collection::build_with_provider_services(
                workspace,
                admission,
                (self.providers.clone(), self.app_server.clone()),
            ))
        })
    }

    /// The injected service performs the same durable recovery before returning. Tests supply
    /// isolated stores and fake provider/execution ports instead of the user's profile.
    fn restore_registered_with(
        &self,
        candidate: &IssueAutomationRestartEntry,
        registry: &dyn IssueAutomationRestartRegistryPort,
        recover: impl FnOnce(&str, Arc<IssueBindingAdmission>) -> Result<Arc<IssueCollectionService>>,
    ) -> Result<RepositoryRestartOutcome> {
        self.ensure_running()?;
        let target = match production::issue_automation_restart_target(&candidate.workspace_root) {
            Ok(Some(target)) => target,
            Ok(None) => {
                registry.unregister(&candidate.repository_key)?;
                return Ok(RepositoryRestartOutcome::Unsupported);
            }
            Err(error) if is_permanently_invalid_restart_candidate(&error) => {
                registry.unregister(&candidate.repository_key)?;
                return Ok(RepositoryRestartOutcome::Unsupported);
            }
            Err(error) => return Err(error),
        };
        if target.repository_key != candidate.repository_key {
            // The path now points at another clone. Retire only this stale locator; never
            // transfer the old repository's authority or intent to the replacement clone.
            registry.unregister(&candidate.repository_key)?;
            return Ok(RepositoryRestartOutcome::Unsupported);
        }
        let location =
            match SqlitePlanningAuthorityAdapter::resolve_existing_repository_kernel_location(
                &target.workspace_root,
            ) {
                Ok(Some(location)) => location,
                Ok(None) => {
                    registry.unregister(&candidate.repository_key)?;
                    return Ok(RepositoryRestartOutcome::Unsupported);
                }
                Err(error) if is_permanently_invalid_restart_candidate(&error) => {
                    registry.unregister(&candidate.repository_key)?;
                    return Ok(RepositoryRestartOutcome::Unsupported);
                }
                Err(error) => return Err(error),
            };
        self.restore_registered_location(candidate, target, location, registry, recover)
    }

    fn restore_registered_location(
        &self,
        candidate: &IssueAutomationRestartEntry,
        target: IssueAutomationRestartEntry,
        location: crate::domain::planning::PlanningAuthorityLocation,
        registry: &dyn IssueAutomationRestartRegistryPort,
        recover: impl FnOnce(&str, Arc<IssueBindingAdmission>) -> Result<Arc<IssueCollectionService>>,
    ) -> Result<RepositoryRestartOutcome> {
        if location.repository_identity != target.repository_key
            || location.canonical_repo_root != target.workspace_root
        {
            registry.unregister(&candidate.repository_key)?;
            return Ok(RepositoryRestartOutcome::Unsupported);
        }
        let entry = self.entry(&target.repository_key)?;
        let mut kernel = entry.lock();
        self.ensure_running()?;
        if let Some(running) = kernel.as_ref() {
            if running.workspace_root() != target.workspace_root {
                bail!("the running kernel uses a different primary checkout");
            }
            match running.host.observe(Duration::from_secs(5)) {
                Ok(_) => return Ok(RepositoryRestartOutcome::AlreadyRunning),
                Err(KernelCallError::TimedOut) => {
                    bail!("the existing kernel did not answer the restart observation")
                }
                Err(KernelCallError::Stopped) => {}
            }
        }
        *kernel = None;
        // This prepares only the already read namespace. It cannot initialize a replacement clone.
        let location =
            SqlitePlanningAuthorityAdapter::prepare_resolved_private_runtime_directory(location)?;
        let lock = RepositoryKernelLockAdapter::acquire_for_owner(
            location,
            &target.workspace_root,
            RepositoryKernelOwner::Gateway,
        )?;
        verify_restart_identity(candidate, &target, &lock)?;
        self.ensure_running()?;
        let admission = Arc::new(IssueBindingAdmission::new());
        let issues = recover(&target.workspace_root, admission.clone())?;
        verify_restart_identity(candidate, &target, &lock)?;
        match issues.autonomy_state() {
            IssueAutonomyProjection::Ready(state)
                if !state.pending && state.requested_level.is_none() =>
            {
                // A crash after preregistration but before the selection intent left an orphan.
                // Remove it while the repository lock still excludes a new native selection.
                registry.unregister(&target.repository_key)?;
                return Ok(RepositoryRestartOutcome::Ineligible);
            }
            IssueAutonomyProjection::Ready(state)
                if !state.pending
                    && state.requested_level.is_some_and(|level| {
                        IssueAutomationAutonomy::from(level) >= IssueAutomationAutonomy::Gated
                    })
                    && state.effective_level >= IssueAutomationAutonomy::Gated => {}
            IssueAutonomyProjection::Unavailable => {
                bail!("registered issue autonomy could not be verified")
            }
            IssueAutonomyProjection::Ready(_) | IssueAutonomyProjection::PolicyBlocked => {
                return Ok(RepositoryRestartOutcome::Ineligible);
            }
        }
        self.ensure_running()?;
        let built =
            self.assemble_restart_kernel(lock, &target.workspace_root, issues, admission)?;
        self.ensure_running()?;
        self.install_idle_notification(&built);
        *kernel = Some(built);
        Ok(RepositoryRestartOutcome::Started)
    }

    fn assemble_restart_kernel(
        &self,
        lock: RepositoryKernelLock,
        workspace: &str,
        issues: Arc<IssueCollectionService>,
        admission: Arc<IssueBindingAdmission>,
    ) -> Result<RepositoryKernel> {
        #[cfg(test)]
        if let Some(factory) = &self.restart_runtime {
            return assemble_recovered_kernel_with_runtime(lock, workspace, issues.clone(), || {
                factory(workspace, issues, admission)
            });
        }
        assemble_recovered_kernel(
            lock,
            workspace,
            self.app_server.clone(),
            issues,
            admission,
            self.work_context.clone(),
        )
    }

    pub(crate) fn is_stopping(&self) -> bool {
        self.stopped.load(Ordering::SeqCst)
    }

    fn install_idle_notification(&self, kernel: &RepositoryKernel) {
        if let Some(notification) = self
            .idle_notification
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
        {
            kernel.host.notify_when_idle(notification);
        }
    }

    pub(crate) fn notify_when_idle(&self, notification: std::task::Waker) {
        *self
            .idle_notification
            .lock()
            .unwrap_or_else(|p| p.into_inner()) = Some(notification);
    }

    fn build_attached_kernel(&self, workspace_root: &str) -> Result<RepositoryKernel> {
        #[cfg(test)]
        if let Some(factory) = &self.attach_runtime {
            return build_kernel_for_workspace_with(
                workspace_root,
                (None, None),
                |lock, issues, admission| {
                    assemble_recovered_kernel_with_runtime(
                        lock,
                        workspace_root,
                        issues.clone(),
                        || factory(workspace_root, issues, admission),
                    )
                },
            );
        }
        build_kernel_for_workspace_with_providers(
            workspace_root,
            self.app_server.clone(),
            self.providers.clone(),
            self.work_context.clone(),
        )
    }

    /// 새 커널마다 `runtime` 이 만든 런타임을 쓰는 목록이다. 시험이 가짜 app-server 를 넣는다.
    #[cfg(test)]
    pub(crate) fn with_attach_runtime_for_test(
        runtime: impl Fn(
            &str,
            Arc<IssueCollectionService>,
            Arc<IssueBindingAdmission>,
        ) -> Result<NativeClientRuntime>
        + Send
        + Sync
        + 'static,
    ) -> Self {
        Self {
            attach_runtime: Some(Arc::new(runtime)),
            ..Self::default()
        }
    }

    /// 커널들이 Gateway upstream app-server 를 Desktop 과 함께 쓴다 (K3-5, Q-K3-6).
    pub(crate) fn sharing_app_server(app_server: SharedAppServer) -> Self {
        Self {
            app_server: Some(app_server),
            ..Self::default()
        }
    }

    pub(crate) fn with_provider_services(
        mut self,
        providers: super::provider_credentials::ProviderServices,
    ) -> Self {
        self.providers = Some(providers);
        self
    }

    pub(crate) fn with_work_context(mut self, work_context: Arc<dyn WorkContextPort>) -> Self {
        self.work_context = Some(work_context);
        self
    }

    /// `workspace_dir` 가 속한 저장소의 커널에 클라이언트 하나를 붙이고, 커널의 저장소 신원과 함께 돌려준다. 그
    /// 저장소의 커널이 없으면 만든다. 같은 저장소의 다른 worktree 는 같은 커널에 붙는다. 다른 프로세스가 그
    /// 저장소의 커널을 돌리면 `RepositoryKernelLockHeld` 오류이다.
    #[cfg(test)]
    pub(crate) fn attach(&self, workspace_dir: &str) -> Result<(KernelClientHandle, String)> {
        self.attach_with_lifetime(workspace_dir, false)
    }

    #[cfg(test)]
    pub(crate) fn attach_with_lifetime(
        &self,
        workspace_dir: &str,
        transient: bool,
    ) -> Result<(KernelClientHandle, String)> {
        self.attach_with_workspace_root(workspace_dir, transient)
            .map(|(client, key, _)| (client, key))
    }

    /// 커널이 실제 사용하는 대표 checkout도 반환한다. 입구의 worktree 경로를 바꾸지는 않는다.
    pub(crate) fn attach_with_workspace_root(
        &self,
        workspace_dir: &str,
        transient: bool,
    ) -> Result<(KernelClientHandle, String, String)> {
        let target = production::repository_kernel_target(workspace_dir)?;
        let entry = self.entry(&target.repository_key)?;
        let mut kernel = entry.lock();
        // 멈춤은 자리마다 잠근 뒤 커널을 버린다. 그래서 자리 잠금 안에서 확인하면 멈춘 뒤 새 커널을 만들지 않는다.
        self.ensure_running()?;
        if let Some(running) = kernel.as_ref() {
            match running.attach_with_lifetime(transient) {
                Ok(client) => {
                    return Ok((
                        client,
                        target.repository_key,
                        running.workspace_root().to_string(),
                    ));
                }
                Err(KernelCallError::TimedOut) => {
                    bail!("the repository kernel did not answer the attach request in time")
                }
                Err(KernelCallError::Stopped) => {}
            }
        }
        // 호스트 스레드가 끝난 커널은 먼저 버려 잠금을 푼 뒤 다시 만든다.
        *kernel = None;
        let built = self.build_attached_kernel(&target.workspace_root)?;
        let client = built
            .attach_with_lifetime(transient)
            .context("the new kernel stopped before a client attached")?;
        if let Some(notification) = self
            .idle_notification
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
        {
            built.host.notify_when_idle(notification);
        }
        let repository_key = built.repository_key().to_string();
        let workspace_root = built.workspace_root().to_string();
        tracing::info!(
            workspace = built.workspace_root(),
            "repository kernel started"
        );
        *kernel = Some(built);
        Ok((client, repository_key, workspace_root))
    }

    /// 모든 커널을 멈춘다 (Gateway 종료). 커널마다 병렬 작업 스레드를 멈추고, 호스트 스레드가 끝날 때까지 기다리고,
    /// 잠금을 푼다. 그 뒤의 붙기는 거절한다. 접속이 목록이나 클라이언트 핸들을 아직 쥐고 있어도 커널은 멈춘다.
    pub(crate) fn shutdown(&self) {
        self.stopped.store(true, Ordering::SeqCst);
        if let Some(host) = self
            .local_extensions
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .as_ref()
        {
            host.shutdown();
        }
        for entry in self.entries() {
            entry.stop_kernel();
        }
    }

    /// The accept loop is quiescent and startup recovery is complete. Never block on a kernel
    /// that is being attached or unloaded, or interpret an unknown idle mark as safe.
    pub(crate) fn can_stop_gateway(&self, now: Instant) -> bool {
        self.local_extensions
            .try_lock()
            .is_ok_and(|service| service.as_ref().is_none_or(|service| !service.busy()))
            && self.entries().iter().all(|entry| {
                entry.kernel.try_lock().is_ok_and(|slot| {
                    slot.as_ref().is_none_or(|kernel| {
                        !kernel.extensions.busy() && kernel.host.idle_for(now).is_some()
                    })
                })
            })
    }

    /// Unload idle kernels. Durable last clients keep their grace; transient last clients do not.
    /// 내린 커널의 저장소 신원을 돌려준다.
    pub(crate) fn unload_idle_kernels(&self, now: Instant) -> Vec<String> {
        self.keyed_entries()
            .into_iter()
            .filter(|(_, entry)| entry.unload_if_idle(now))
            .map(|(repository_key, _)| repository_key)
            .collect()
    }

    pub(crate) fn local_extensions(
        self: &Arc<Self>,
    ) -> Result<Arc<dyn crate::application::port::inbound::extension_host_port::ExtensionHostPort>>
    {
        self.ensure_running()?;
        let mut local = self
            .local_extensions
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        if let Some(host) = &*local {
            return Ok(host.clone());
        }
        let registry = Arc::downgrade(self);
        let roots_registry = registry.clone();
        let probe = crate::adapter::outbound::storage_analysis::StorageRuntimeProbe {
            observe: Arc::new(move |path: &std::path::Path| {
                registry
                    .upgrade()
                    .map_or_else(Vec::new, |registry| registry.storage_runtime_evidence(path))
            }),
            known_roots: Arc::new(move |limit| {
                roots_registry
                    .upgrade()
                    .map_or_else(Default::default, |registry| {
                        registry.storage_known_roots(limit)
                    })
            }),
        };
        let host = crate::composition::kernel_extensions::build_local(Some(probe))?;
        *local = Some(host.clone());
        Ok(host)
    }

    pub(crate) fn extensions(
        &self,
        key: &str,
    ) -> Result<Arc<crate::composition::repository_extensions::RepositoryExtensions>> {
        let entry = self.entry(key)?;
        entry
            .lock()
            .as_ref()
            .map(|k| k.extensions.clone())
            .context("repository kernel is unavailable")
    }

    fn entry(&self, repository_key: &str) -> Result<Arc<RepositoryKernelEntry>> {
        self.ensure_running()?;
        let mut repositories = self
            .repositories
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        Ok(repositories
            .entry(repository_key.to_string())
            .or_default()
            .clone())
    }

    fn entries(&self) -> Vec<Arc<RepositoryKernelEntry>> {
        self.keyed_entries()
            .into_iter()
            .map(|(_, entry)| entry)
            .collect()
    }

    fn keyed_entries(&self) -> Vec<(String, Arc<RepositoryKernelEntry>)> {
        self.repositories
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .iter()
            .map(|(repository_key, entry)| (repository_key.clone(), entry.clone()))
            .collect()
    }

    fn ensure_running(&self) -> Result<()> {
        if self.is_stopping() {
            bail!("the gateway is stopping; repository kernels no longer start")
        }
        Ok(())
    }
}

/// `workspace_dir` 가 속한 저장소의 커널을 조립하고 시작한다. 다른 프로세스가 그 저장소의 커널을 돌리면
/// 아무것도 시작하지 않고 `RepositoryKernelLockHeld` 오류를 돌려준다.
#[cfg(test)]
pub(crate) fn build_kernel_for_workspace(
    workspace_dir: &str,
    app_server: Option<SharedAppServer>,
) -> Result<RepositoryKernel> {
    build_kernel_for_workspace_with_providers(workspace_dir, app_server, None, None)
}

fn build_kernel_for_workspace_with_providers(
    workspace_dir: &str,
    app_server: Option<SharedAppServer>,
    providers: Option<super::provider_credentials::ProviderServices>,
    work_context: Option<Arc<dyn WorkContextPort>>,
) -> Result<RepositoryKernel> {
    build_kernel_for_workspace_with(
        workspace_dir,
        (providers, app_server.clone()),
        |lock, issues, admission| {
            assemble_recovered_kernel(
                lock,
                workspace_dir,
                app_server,
                issues,
                admission,
                work_context,
            )
        },
    )
}

fn build_kernel_for_workspace_with(
    workspace_dir: &str,
    services: super::issue_collection::IssueRuntimeServices,
    assemble: impl FnOnce(
        RepositoryKernelLock,
        Arc<IssueCollectionService>,
        Arc<IssueBindingAdmission>,
    ) -> Result<RepositoryKernel>,
) -> Result<RepositoryKernel> {
    // 잠금을 먼저 잡는다. 런타임 조립이 PR 검증 스케줄러 스레드를 시작하기 때문이다.
    let location = crate::adapter::outbound::db::SqlitePlanningAuthorityAdapter::prepare_private_runtime_directory(workspace_dir)?;
    let lock =
        crate::adapter::outbound::filesystem::RepositoryKernelLockAdapter::acquire_for_owner(
            location,
            workspace_dir,
            RepositoryKernelOwner::Gateway,
        )?;
    // 진행 중이던 Hold/TakeOver의 planning fence가 모든 worker/delivery 생성보다 앞선다.
    production::recover_pending_issue_interventions(workspace_dir)?;
    // 자동 시험은 같은 서비스에 외부 접근이 없는 Origin/Source를 주입한다.
    // 저장 명령과 관찰자가 같은 서비스의 모드/읽기 epoch 경계를 공유한다.
    let admission = Arc::new(IssueBindingAdmission::new());
    #[cfg(not(test))]
    let issues = super::issue_collection::build_with_provider_services(
        workspace_dir,
        admission.clone(),
        services,
    );
    #[cfg(test)]
    let issues = match services {
        (None, None) => build_issue_collection(workspace_dir, admission.clone()),
        services => super::issue_collection::build_with_provider_services(
            workspace_dir,
            admission.clone(),
            services,
        ),
    };
    assemble(lock, issues, admission)
}

fn assemble_recovered_kernel(
    lock: RepositoryKernelLock,
    workspace_dir: &str,
    app_server: Option<SharedAppServer>,
    issues: Arc<IssueCollectionService>,
    admission: Arc<IssueBindingAdmission>,
    work_context: Option<Arc<dyn WorkContextPort>>,
) -> Result<RepositoryKernel> {
    let runtime_issues = issues.clone();
    assemble_recovered_kernel_with_runtime(lock, workspace_dir, issues, || {
        Ok(production::build_headless_kernel_runtime(
            workspace_dir,
            app_server,
            runtime_issues,
            admission,
            work_context,
        ))
    })
}

fn assemble_recovered_kernel_with_runtime(
    lock: RepositoryKernelLock,
    workspace_dir: &str,
    issues: Arc<IssueCollectionService>,
    build_runtime: impl FnOnce() -> Result<NativeClientRuntime>,
) -> Result<RepositoryKernel> {
    // Every production and test runtime uses this same recovery and attachment boundary.
    recover_issue_binding_pause(&issues)?;
    if let Some(comments) = issues.comment_command_service() {
        comments.recover_requests()?;
    }
    let mut runtime = build_runtime()?;
    runtime.attach_kernel_event_log(production::kernel_event_log_port(), workspace_dir);
    runtime.attach_feature(Box::new(RepositoryObservation::new(
        production::repository_state_port(),
    )));
    runtime.attach_issue_collection(issues)?;
    start_repository_kernel(lock, runtime, workspace_dir)
}

fn recover_issue_binding_pause(issues: &IssueCollectionService) -> Result<()> {
    // The collection/coordinator graph and the native worker/Host graph share the
    // same admission. Paused and pending bindings are closed before either runs.
    issues
        .binding_pause_service()
        .ok_or_else(|| anyhow::anyhow!("binding pause service is unavailable"))?
        .recover_before_runtime()
}

fn start_repository_kernel(
    lock: RepositoryKernelLock,
    mut runtime: NativeClientRuntime,
    workspace_dir: &str,
) -> Result<RepositoryKernel> {
    runtime.bind_repository_workspace(workspace_dir)?;
    let host = KernelHost::start(runtime).context("failed to start the kernel host thread")?;
    Ok(RepositoryKernel {
        host,
        extensions: crate::composition::repository_extensions::RepositoryExtensions::new(
            workspace_dir,
        ),
        lock,
        workspace_root: workspace_dir.to_string(),
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    use std::path::PathBuf;
    use std::sync::atomic::AtomicU64;

    use crate::adapter::outbound::filesystem::RepositoryKernelLockHeld;
    use crate::kernel::native_client_runtime::tests::recording_runtime_for_test;

    /// 그 저장소의 커널 자리를 잠근다. 돌려준 송신자를 버리면 풀린다. 커널 만들기가 오래 걸리는 경우를 흉내 낸다.
    pub(crate) fn hold_repository_for_test(
        registry: &std::sync::Arc<RepositoryKernelRegistry>,
        workspace_dir: &str,
    ) -> std::sync::mpsc::Sender<()> {
        let key = production::repository_kernel_target(workspace_dir)
            .expect("repository target")
            .repository_key;
        let entry = registry.entry(&key).expect("registry is running");
        let (release, released) = std::sync::mpsc::channel::<()>();
        let (held, holding) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _kernel = entry.lock();
            held.send(()).unwrap();
            let _ = released.recv();
        });
        holding.recv().unwrap();
        release
    }

    /// 시험이 끝나면 지우는 임시 폴더이다.
    struct TempFolder {
        path: String,
    }

    impl Drop for TempFolder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.path);
        }
    }

    fn temp_folder(label: &str) -> TempFolder {
        static NEXT_FOLDER: AtomicU64 = AtomicU64::new(0);
        let folder: PathBuf = crate::test_utils::platform_safe_temp_dir().join(format!(
            "akra-repository-kernel-{label}-{}-{}",
            std::process::id(),
            NEXT_FOLDER.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).expect("temp folder should be created");
        TempFolder {
            path: folder.display().to_string(),
        }
    }

    #[test]
    fn a_supporting_file_counts_only_when_a_kernel_could_read_it() {
        use crate::application::service::planning::{
            PlanningBootstrapMode, PlanningBootstrapService,
        };
        let folder = temp_folder("supporting-file");
        let root = Path::new(&folder.path);
        let plan =
            PlanningBootstrapService::new().build_artifacts_for_mode(PlanningBootstrapMode::Simple);
        let [prompt] = plan.supplemental_files.as_slice() else {
            panic!("the default plan has one supporting file");
        };
        let mut planning = StoredPlanning {
            directions: plan.directions,
            tasks: plan.task_authority,
            result_output: plan.result_output_markdown,
            documents: BTreeMap::new(),
        };
        planning.directions.queue_idle.prompt_path = prompt.active_path.clone();
        assert!(!stored_planning_is_valid(&planning, root));
        let file = root.join(&prompt.active_path);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, &prompt.body).unwrap();
        assert_eq!(stored_planning_is_valid(&planning, root), cfg!(unix));
        std::fs::write(&file, [0xff, 0xfe]).unwrap();
        assert!(!stored_planning_is_valid(&planning, root));
        let body = prompt.body.clone();
        planning.documents.insert(prompt.active_path.clone(), body);
        assert!(stored_planning_is_valid(&planning, root));
    }

    #[test]
    fn assembly_binds_execution_workspace_without_a_view() {
        let (mut runtime, _turns) = recording_runtime_for_test();
        assert_eq!(runtime.execution_workspace_for_test(), None);
        assert_eq!(runtime.parallel_view_for_test(), None);
        assert!(runtime.bind_repository_workspace("").is_err());
        runtime.bind_repository_workspace("/repo/worktree").unwrap();
        assert_eq!(
            runtime.execution_workspace_for_test(),
            Some("/repo/worktree")
        );
        assert_eq!(runtime.parallel_view_for_test(), None);
        assert!(!runtime.supervisor_subscription_for_test());
        assert!(runtime.bind_repository_workspace("/another/repo").is_err());
        assert_eq!(
            runtime.execution_workspace_for_test(),
            Some("/repo/worktree")
        );
    }

    #[test]
    fn the_kernel_keeps_its_repository_lock_until_it_stops() {
        let folder = temp_folder("lifetime");
        let lock = production::acquire_repository_kernel_lock(&folder.path).expect("first lock");
        let (runtime, _turns) = recording_runtime_for_test();
        let kernel =
            start_repository_kernel(lock, runtime, &folder.path).expect("kernel should start");
        let client = kernel
            .attach()
            .expect("a client attaches to the headless kernel");
        assert!(
            client.query().is_some(),
            "the kernel thread answers queries"
        );

        let refused = production::acquire_repository_kernel_lock(&folder.path)
            .expect_err("a second kernel for the repository is refused");
        assert!(
            refused.downcast_ref::<RepositoryKernelLockHeld>().is_some(),
            "{refused:#}"
        );

        let repository_key = kernel.repository_key().to_string();
        drop(client);
        drop(kernel);
        let next = production::acquire_repository_kernel_lock(&folder.path)
            .expect("the lock is free after the kernel stops");
        assert_eq!(next.repository_key(), repository_key);
    }

    #[test]
    fn a_second_kernel_for_the_repository_is_refused_before_it_builds_anything() {
        let folder = temp_folder("refused");
        let _held = production::acquire_repository_kernel_lock(&folder.path).expect("first lock");

        let Err(error) = build_kernel_for_workspace(&folder.path, None) else {
            panic!("a second kernel for the repository must not start");
        };

        assert!(
            error.downcast_ref::<RepositoryKernelLockHeld>().is_some(),
            "{error:#}"
        );
    }

    #[test]
    fn failed_headless_assembly_releases_ownership_before_a_retry() {
        let folder = temp_folder("failed-assembly");
        let error = match build_kernel_for_workspace_with(
            &folder.path,
            (None, None),
            |_lock, issues, admission| {
                // Inject failure after constructing the real scheduler graph.
                // Its runtime owner must drop before another kernel can attach.
                let runtime = production::build_headless_kernel_runtime(
                    &folder.path,
                    None,
                    issues,
                    admission,
                    None,
                );
                drop(runtime);
                anyhow::bail!("injected headless assembly failure")
            },
        ) {
            Ok(_) => panic!("injected runtime failure must not create a kernel"),
            Err(error) => error,
        };
        assert!(
            error
                .to_string()
                .contains("injected headless assembly failure")
        );
        // Lock release is the invariant that prevents a second running worker.
        let lock = production::acquire_repository_kernel_lock(&folder.path)
            .expect("assembly failure must release the repository lock");
        drop(lock);
        let kernel = build_kernel_for_workspace(&folder.path, None)
            .expect("a new headless kernel should start after failure");
        let client = kernel.attach().expect("new headless client");
        assert!(client.query().is_some());
        drop(client);
        drop(kernel);
        assert!(production::acquire_repository_kernel_lock(&folder.path).is_ok());
    }

    #[test]
    fn the_registry_keeps_one_kernel_per_repository_after_clients_leave() {
        let folder = temp_folder("registry");
        let registry = RepositoryKernelRegistry::default();

        let (first, kernel) = registry
            .attach(&folder.path)
            .expect("first client attaches");
        let (second, same_kernel) = registry
            .attach(&folder.path)
            .expect("a second client shares the kernel instead of taking the lock again");
        assert_ne!(first.client_id(), second.client_id());
        assert_eq!(kernel, same_kernel);
        assert_eq!(
            kernel,
            production::repository_kernel_target(&folder.path)
                .expect("repository target")
                .repository_key
        );
        drop((first, second));

        let (again, _) = registry
            .attach(&folder.path)
            .expect("the kernel outlives its clients");
        assert!(again.query().is_some());
        assert!(
            production::acquire_repository_kernel_lock(&folder.path).is_err(),
            "the kept kernel still holds the repository lock"
        );

        drop(again);
        drop(registry);
        assert!(
            production::acquire_repository_kernel_lock(&folder.path).is_ok(),
            "dropping the registry stops the kernel and releases the lock"
        );
    }

    /// 시험용 git 저장소이다. 대표 checkout 은 `<folder>/repo` 이고, pool 은 그 옆에 생긴다.
    fn git_repository(folder: &TempFolder) -> PathBuf {
        let repo = PathBuf::from(&folder.path).join("repo");
        std::fs::create_dir_all(&repo).expect("repo folder should be created");
        for args in [
            &["init", "-q"][..],
            &[
                "-c",
                "user.name=akra",
                "-c",
                "user.email=akra@example.com",
                "commit",
                "-q",
                "--allow-empty",
                "-m",
                "init",
            ],
        ] {
            run_git(&repo, args);
        }
        std::fs::canonicalize(&repo).expect("repo path should canonicalize")
    }

    fn run_git(directory: &std::path::Path, args: &[&str]) {
        let output = crate::test_utils::git_command()
            .current_dir(directory)
            .args(args)
            .output()
            .expect("git should run");
        assert!(output.status.success(), "git {args:?}: {output:?}");
    }

    /// 테스트 fixture의 절대 경로를 Git 인자로 표현한다. 검증에 쓰는 원래 Path는 유지한다.
    fn fixture_git_path(path: &std::path::Path) -> String {
        assert!(path.is_absolute(), "fixture Git arguments must be absolute");
        let path = path.to_str().expect("fixture path is Unicode");
        #[cfg(not(windows))]
        return path.to_string();
        #[cfg(windows)]
        {
            // parallel_mode의 git_command_directory와 같은 drive/UNC 표현 규칙이다.
            if let Some(rest) = path.strip_prefix(r"\\?\UNC\") {
                return format!(r"\\{rest}");
            }
            path.strip_prefix(r"\\?\").unwrap_or(path).to_string()
        }
    }

    fn add_worktree(repo: &std::path::Path, path: &std::path::Path, branch: &str) -> String {
        let path_text = path.display().to_string();
        let argument = fixture_git_path(path);
        run_git(repo, &["worktree", "add", "-q", "-b", branch, &argument]);
        path_text
    }

    #[test]
    fn shutdown_stops_kernels_that_sessions_still_share() {
        // K3-5 review: a session task kept an `Arc` of the registry, so dropping the gateway's copy did not
        // stop the kernels before the upstream app-server stopped.
        let folder = temp_folder("shutdown");
        let registry = std::sync::Arc::new(RepositoryKernelRegistry::default());
        let session_copy = registry.clone();
        let (client, _) = session_copy
            .attach(&folder.path)
            .expect("a client attaches");

        registry.shutdown();

        assert!(
            production::acquire_repository_kernel_lock(&folder.path).is_ok(),
            "shutdown releases the lock while a session still holds the registry and a client"
        );
        assert!(client.query().is_none(), "the kernel thread stopped");
        assert!(
            session_copy.attach(&folder.path).is_err(),
            "no kernel starts after shutdown"
        );
    }

    #[test]
    fn a_kernel_attached_from_a_linked_worktree_works_in_the_primary_checkout() {
        let folder = temp_folder("linked-worktree");
        let repo = git_repository(&folder);
        let linked = add_worktree(
            &repo,
            &PathBuf::from(&folder.path).join("feature"),
            "feature",
        );
        let registry = RepositoryKernelRegistry::default();

        let (_from_linked, kernel, issue_workspace) = registry
            .attach_with_workspace_root(&linked, false)
            .expect("linked worktree attaches");
        assert_eq!(issue_workspace, repo.display().to_string());
        let nested = PathBuf::from(&linked).join("nested");
        std::fs::create_dir_all(&nested).expect("nested worktree folder");
        let (_from_nested, nested_kernel, nested_scope) = registry
            .attach_with_workspace_root(&nested.display().to_string(), false)
            .expect("nested folder attaches");
        assert_eq!(nested_kernel, kernel);
        assert_eq!(nested_scope, issue_workspace);
        let (_from_primary, same_kernel) = registry
            .attach(&repo.display().to_string())
            .expect("the primary checkout shares the kernel");

        assert_eq!(kernel, same_kernel);
        let entry = registry.entry(&kernel).expect("registry is running");
        assert_eq!(
            entry
                .lock()
                .as_ref()
                .map(|kernel| kernel.workspace_root().to_string()),
            Some(repo.display().to_string()),
            "the first worktree does not become the kernel workspace"
        );
    }

    #[test]
    fn a_parallel_slot_worktree_does_not_create_a_kernel() {
        let folder = temp_folder("slot-worktree");
        let repo = git_repository(&folder);
        let slot_path =
            crate::application::service::parallel_mode::parallel_pool_root(&repo).join("slot-1");
        std::fs::create_dir_all(slot_path.parent().expect("pool root")).expect("pool root");
        let slot = add_worktree(&repo, &slot_path, "akra-agent/slot-1/task");
        let registry = RepositoryKernelRegistry::default();

        let Err(error) = registry.attach(&slot) else {
            panic!("a slot worktree must not create a kernel");
        };

        assert!(
            format!("{error:#}").contains("parallel slot worktree"),
            "{error:#}"
        );
        assert!(
            production::acquire_repository_kernel_lock(&repo.display().to_string()).is_ok(),
            "the refused attach took no lock"
        );
    }

    #[test]
    fn a_repository_without_a_primary_checkout_does_not_create_a_kernel() {
        // K3-5 second review: without a primary checkout each worktree is its own root, so the parallel
        // pool would move with the worktree that attached first.
        let folder = temp_folder("bare-repository");
        let source = git_repository(&folder);
        let bare = PathBuf::from(&folder.path).join("bare.git");
        let bare_text = fixture_git_path(&bare);
        let source_text = fixture_git_path(&source);
        run_git(
            &source,
            &["clone", "-q", "--bare", &source_text, &bare_text],
        );
        let worktree = add_worktree(&bare, &PathBuf::from(&folder.path).join("work"), "work");
        let registry = RepositoryKernelRegistry::default();

        let Err(error) = registry.attach(&worktree) else {
            panic!("a repository without a primary checkout must not create a kernel");
        };

        assert!(
            format!("{error:#}").contains("without a primary checkout"),
            "{error:#}"
        );
        assert!(
            production::acquire_repository_kernel_lock(&worktree).is_ok(),
            "the refused attach took no lock"
        );
    }

    #[test]
    fn a_slow_kernel_start_does_not_block_another_repository() {
        let slow = temp_folder("slow-repository");
        let other = temp_folder("other-repository");
        let registry = std::sync::Arc::new(RepositoryKernelRegistry::default());
        let release = hold_repository_for_test(&registry, &slow.path);

        let (attached, finished) = std::sync::mpsc::channel();
        let attaching = registry.clone();
        let other_path = other.path.clone();
        std::thread::spawn(move || {
            let _ = attached.send(
                attaching
                    .attach(&other_path)
                    .map(|(client, _)| client.client_id()),
            );
        });

        let result = finished
            .recv_timeout(std::time::Duration::from_secs(10))
            .expect("another repository attaches while the first one is still starting");
        assert!(result.is_ok(), "{result:?}");
        drop(release);
    }

    #[test]
    fn an_observed_turn_end_waits_for_a_busy_repository_entry() {
        let folder = temp_folder("observed-turn-busy");
        let repo = git_repository(&folder).display().to_string();
        let registry = std::sync::Arc::new(RepositoryKernelRegistry::default());
        let (client, _) = registry.attach(&repo).expect("a client attaches");
        let release = hold_repository_for_test(&registry, &repo);

        let (recorded, finished) = std::sync::mpsc::channel();
        let recording = registry.clone();
        let workspace = repo.clone();
        std::thread::spawn(move || {
            let _ = recorded.send(recording.record_observed_turn_end(
                &workspace,
                "thread-1".to_string(),
                "turn-1".to_string(),
                crate::domain::kernel_event::TurnEndOutcome::Failed,
            ));
        });
        assert!(
            finished
                .recv_timeout(std::time::Duration::from_millis(500))
                .is_err(),
            "the observation must not be dropped while the entry is busy"
        );
        drop(release);
        finished
            .recv_timeout(std::time::Duration::from_secs(10))
            .expect("the wait ends with the entry lock")
            .expect("the running kernel takes the observation");

        // The host answers in input order, so the event is recorded before this answer.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        let sources = loop {
            match registry.fleet_attention_sources(&repo) {
                Ok(sources) => break sources.expect("the kernel runs"),
                Err(error) => assert!(std::time::Instant::now() < deadline, "{error:#}"),
            }
        };
        assert!(
            sources
                .recent_turns
                .iter()
                .any(|record| record.event.thread_id() == "thread-1")
        );
        drop(client);
    }

    #[test]
    fn an_idle_kernel_unloads_and_the_next_attach_starts_it_again() {
        let folder = temp_folder("idle-unload");
        let registry = RepositoryKernelRegistry::default();
        let (client, repository_key) = registry.attach(&folder.path).expect("a client attaches");
        let later = || std::time::Instant::now() + KERNEL_IDLE_UNLOAD_AFTER;
        assert!(!registry.can_stop_gateway(later()), "attached client");
        assert!(
            registry.unload_idle_kernels(later()).is_empty(),
            "a kernel with a client stays"
        );

        drop(client);
        let entry = registry
            .entry(&repository_key)
            .expect("registry is running");
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        let is_idle = || {
            entry
                .lock()
                .as_ref()
                .and_then(|kernel| kernel.host.idle_for(std::time::Instant::now()))
                .is_some()
        };
        while !is_idle() {
            assert!(
                std::time::Instant::now() < deadline,
                "the kernel becomes idle"
            );
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert!(
            registry
                .unload_idle_kernels(std::time::Instant::now())
                .is_empty(),
            "a kernel stays until the idle time passes"
        );

        assert!(registry.can_stop_gateway(later()), "no pending work");
        {
            let _transition = entry.lock();
            assert!(!registry.can_stop_gateway(later()), "transitioning kernel");
        }
        assert_eq!(registry.unload_idle_kernels(later()), vec![repository_key]);
        assert!(
            production::acquire_repository_kernel_lock(&folder.path).is_ok(),
            "unloading releases the lock, so a TUI can start"
        );
        let (again, _) = registry
            .attach(&folder.path)
            .expect("the next attach starts the kernel again");
        assert!(again.query().is_some());
    }

    #[test]
    fn the_last_disconnect_controls_transient_unload_and_durable_grace() {
        struct IdleSignal(std::sync::mpsc::Sender<()>);
        impl std::task::Wake for IdleSignal {
            fn wake(self: Arc<Self>) {
                self.0.send(()).expect("idle receiver");
            }
        }
        for transient_last in [true, false] {
            let folder = temp_folder("attachment-lifetime");
            let registry = RepositoryKernelRegistry::default();
            let lock = production::acquire_repository_kernel_lock(&folder.path).expect("lock");
            let key = lock.repository_key().to_string();
            let (runtime, _turns) = recording_runtime_for_test();
            let kernel = start_repository_kernel(lock, runtime, &folder.path).expect("kernel");
            *registry.entry(&key).expect("entry").lock() = Some(kernel);
            let (durable, _) = registry.attach(&folder.path).expect("durable client");
            let (transient, _) = registry
                .attach_with_lifetime(&folder.path, true)
                .expect("transient client");
            let (idle_sender, idle_receiver) = std::sync::mpsc::channel();
            registry
                .entry(&key)
                .expect("entry")
                .lock()
                .as_ref()
                .expect("kernel")
                .host
                .notify_when_idle(std::task::Waker::from(Arc::new(IdleSignal(idle_sender))));
            let (first, last) = if transient_last {
                (durable, transient)
            } else {
                (transient, durable)
            };
            drop(first);
            assert!(last.query().is_some(), "the remaining client still works");
            assert!(
                registry
                    .unload_idle_kernels(Instant::now() + KERNEL_IDLE_UNLOAD_AFTER)
                    .is_empty()
            );

            drop(last);
            idle_receiver
                .recv_timeout(Duration::from_secs(10))
                .expect("last detach becomes idle");
            let now = Instant::now();
            if !transient_last {
                assert!(
                    registry.unload_idle_kernels(now).is_empty(),
                    "durable clients keep their grace"
                );
            }
            let unload_at = if transient_last {
                now
            } else {
                now + KERNEL_IDLE_UNLOAD_AFTER
            };
            assert_eq!(registry.unload_idle_kernels(unload_at), vec![key]);
            assert!(production::acquire_repository_kernel_lock(&folder.path).is_ok());
        }
    }

    #[test]
    fn auto_follow_configuration_survives_transient_unload_and_reattach() {
        use crate::core::app::AppCommand;

        struct IdleSignal(std::sync::mpsc::Sender<()>);
        impl std::task::Wake for IdleSignal {
            fn wake(self: Arc<Self>) {
                self.0.send(()).expect("idle receiver");
            }
        }

        let folder = temp_folder("auto-follow-configuration");
        for (command, max_auto_turns, continuation_paused) in [
            (AppCommand::SetAutoFollowMaxTurns { value: 3 }, 3, false),
            (AppCommand::PausePostTurnContinuation, 3, true),
            (AppCommand::SetAutoFollowMaxTurns { value: 0 }, 0, true),
            (AppCommand::SetAutoFollowMaxTurns { value: 5 }, 5, false),
        ] {
            // A new registry also proves that the configuration is durable, not cached.
            let registry = RepositoryKernelRegistry::default();
            let (idle_sender, idle_receiver) = std::sync::mpsc::channel();
            registry.notify_when_idle(std::task::Waker::from(Arc::new(IdleSignal(idle_sender))));
            let (client, key) = registry
                .attach_with_lifetime(&folder.path, true)
                .expect("transient client");
            assert!(client.send_command(command).is_some());
            drop(client);
            idle_receiver
                .recv_timeout(Duration::from_secs(10))
                .expect("last detach becomes idle");
            assert_eq!(registry.unload_idle_kernels(Instant::now()), vec![key]);
            assert!(
                production::acquire_repository_kernel_lock(&folder.path).is_ok(),
                "transient unload still releases the repository lock immediately"
            );
            let (again, _) = registry
                .attach_with_lifetime(&folder.path, true)
                .expect("reattach starts a fresh kernel");
            let auto_follow = again
                .query()
                .expect("fresh kernel answers")
                .snapshot
                .conversation_runtime
                .auto_follow;
            assert_eq!(auto_follow.max_auto_turns, max_auto_turns);
            assert_eq!(auto_follow.continuation_paused, continuation_paused);
            drop(again);
            drop(registry);
        }
    }

    #[test]
    fn the_production_kernel_runs_without_a_screen() {
        // The host only ticks, so no app-server starts.
        let folder = temp_folder("production");
        let kernel = build_kernel_for_workspace(&folder.path, None).expect("kernel should start");
        let client = kernel.attach().expect("a client attaches");

        assert!(
            client.query().is_some(),
            "the kernel thread answers queries"
        );
        assert!(
            production::acquire_repository_kernel_lock(&folder.path).is_err(),
            "the running kernel holds the repository lock"
        );
    }
}
