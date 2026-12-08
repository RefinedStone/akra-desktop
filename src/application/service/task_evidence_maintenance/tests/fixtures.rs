use super::super::*;
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use crate::application::port::outbound::task_evidence_artifact_removal_port::{
    PreparedArtifactRecovery, PreparedArtifactRemoval,
};
use crate::application::port::task_evidence_maintenance_contract::*;
use crate::domain::planning::evidence::{TaskEvidenceArtifact, TaskEvidenceScope};

pub(crate) const AT: &str = "2026-12-07T00:00:00Z";

pub(crate) struct State {
    pub binding: Mutex<TaskEvidenceMaintenanceBinding>,
    pub facts: Vec<TaskEvidenceRetirementFacts>,
    pub now: Mutex<String>,
    pub intent: Mutex<Option<TaskEvidenceRetirementIntent>>,
    pub replay: Mutex<Option<TaskEvidenceRetirementResult>>,
    pub queries: Mutex<Vec<(String, Option<u64>)>>,
    pub guard_allowed: AtomicBool,
    pub fail_guard_after_read: AtomicBool,
    pub inside_read: AtomicBool,
    pub inside_repository: AtomicBool,
    pub fail_prepare: AtomicBool,
    pub fail_after_event: Mutex<Option<String>>,
    pub lose_permit_after_remove: AtomicBool,
    pub permit_valid: AtomicBool,
    pub guard_calls: AtomicUsize,
    pub observations: AtomicUsize,
    pub preparations: AtomicUsize,
    pub recoveries: AtomicUsize,
    pub native_removals: AtomicUsize,
    pub native_absences: AtomicUsize,
    pub permits: AtomicUsize,
    pub mutations: AtomicUsize,
    pub histories: AtomicUsize,
}

pub(crate) struct Fixture {
    pub state: Arc<State>,
    pub service: Arc<TaskEvidenceMaintenanceService>,
}

impl Fixture {
    pub fn new(count: usize) -> Self {
        let workspace = std::env::temp_dir().join("akra-maintenance-application-fixture");
        let text = workspace.to_str().unwrap().to_owned();
        let binding = TaskEvidenceMaintenanceBinding {
            canonical_workspace: text.clone(),
            canonical_repo_root: text.clone(),
            repository_identity: format!("akra-repository-incarnation-v1:{}", "a".repeat(64)),
            authority_store_path: workspace
                .join("runtime/authority.db")
                .to_str()
                .unwrap()
                .to_owned(),
            runtime_dir: workspace.join("runtime").to_str().unwrap().to_owned(),
        };
        let facts = (1..=count)
            .map(|index| TaskEvidenceRetirementFacts {
                receipt_event_id: format!("event-{index}"),
                scope: TaskEvidenceScope {
                    task_id: "task".to_owned(),
                    scope_id: "b".repeat(64),
                    acceptance_revision: 1,
                    criteria_sha256: "c".repeat(64),
                },
                criterion_id: "criterion".to_owned(),
                evidence_revision: index as u64,
                original_receipt_sha256: "d".repeat(64),
                original_event_payload_sha256: "e".repeat(64),
                key: TaskEvidenceArtifactKey {
                    kind: TaskEvidenceArtifactKind::Worker,
                    attempt_id: format!("{index:064x}"),
                    artifact: TaskEvidenceArtifact {
                        sha256: "f".repeat(64),
                        size_bytes: 3,
                    },
                },
            })
            .collect();
        let state = Arc::new(State {
            binding: Mutex::new(binding),
            facts,
            now: Mutex::new(AT.to_owned()),
            intent: Mutex::new(None),
            replay: Mutex::new(None),
            queries: Mutex::new(Vec::new()),
            guard_allowed: AtomicBool::new(true),
            fail_guard_after_read: AtomicBool::new(false),
            inside_read: AtomicBool::new(false),
            inside_repository: AtomicBool::new(false),
            fail_prepare: AtomicBool::new(false),
            fail_after_event: Mutex::new(None),
            lose_permit_after_remove: AtomicBool::new(false),
            permit_valid: AtomicBool::new(true),
            guard_calls: AtomicUsize::new(0),
            observations: AtomicUsize::new(0),
            preparations: AtomicUsize::new(0),
            recoveries: AtomicUsize::new(0),
            native_removals: AtomicUsize::new(0),
            native_absences: AtomicUsize::new(0),
            permits: AtomicUsize::new(0),
            mutations: AtomicUsize::new(0),
            histories: AtomicUsize::new(0),
        });
        let service = Arc::new(TaskEvidenceMaintenanceService::new(
            text,
            Arc::new(Repository(state.clone())),
            Arc::new(Availability(state.clone())),
            Arc::new(Removal(state.clone())),
            Arc::new(Runtime(state.clone())),
        ));
        Self { state, service }
    }

    pub fn preview(&self) -> TaskEvidenceMaintenancePlan {
        self.service
            .preview(&TaskEvidenceMaintenanceQuery::default())
            .unwrap()
    }

    pub fn install_pending_intent(&self) {
        let facts = self.state.facts[0].clone();
        let intent = TaskEvidenceRetirementIntent {
            schema: TASK_EVIDENCE_MAINTENANCE_SCHEMA,
            retirement_id: "1".repeat(64),
            binding: self.state.binding.lock().unwrap().clone(),
            policy_sha256: TaskEvidenceRetentionPolicy::current().policy_sha256,
            approved_plan_sha256: "2".repeat(64),
            observation: observation(&facts.key),
            facts,
            intent_at: AT.to_owned(),
            intent_sha256: String::new(),
        }
        .seal()
        .unwrap();
        *self.state.intent.lock().unwrap() = Some(intent);
    }
}

pub(crate) fn count(value: &AtomicUsize) -> usize {
    value.load(Ordering::SeqCst)
}

fn observation(key: &TaskEvidenceArtifactKey) -> TaskEvidenceArtifactObservation {
    TaskEvidenceArtifactObservation {
        key: key.clone(),
        native: TaskEvidenceNativeStamp {
            platform: if cfg!(windows) {
                TaskEvidenceNativePlatform::Windows
            } else {
                TaskEvidenceNativePlatform::Unix
            },
            parent_key: "fixture:parent".to_owned(),
            parent_recovery_key: Some("fixture:parent:generation".to_owned()),
            file_key: format!("fixture:{}", key.attempt_id),
            file_change_key: "fixture:change".to_owned(),
        },
    }
}

pub(crate) fn terminal_result(
    candidate: &TaskEvidenceRetirementCandidate,
    replay: bool,
    observed: TaskEvidenceRetirementObservation,
) -> TaskEvidenceRetirementResult {
    TaskEvidenceRetirementResult {
        retirement_id: Some(format!("{:064x}", candidate.facts.evidence_revision + 100)),
        receipt_event_id: candidate.facts.receipt_event_id.clone(),
        key: candidate.facts.key.clone(),
        state: if replay {
            TaskEvidenceRetirementState::AlreadyRetired
        } else {
            TaskEvidenceRetirementState::Retired
        },
        reason: None,
        refunded_bytes: if replay {
            0
        } else {
            candidate.facts.key.artifact.size_bytes
        },
        observation: observed,
        history_sequence: Some(candidate.facts.evidence_revision + 100),
    }
}

struct Repository(Arc<State>);
impl TaskEvidenceMaintenanceRepositoryPort for Repository {
    fn binding(&self, _: &str) -> Result<TaskEvidenceMaintenanceBinding> {
        Ok(self.0.binding.lock().unwrap().clone())
    }
    fn preview_candidates(
        &self,
        _: &str,
        query: &TaskEvidenceMaintenanceQuery,
        planned_at: &str,
    ) -> Result<TaskEvidenceMaintenancePreview> {
        query.validate()?;
        self.0.queries.lock().unwrap().push((
            planned_at.to_owned(),
            query
                .cursor
                .as_ref()
                .map(|value| value.after_evidence_revision),
        ));
        let binding = self.0.binding.lock().unwrap().clone();
        let policy = TaskEvidenceRetentionPolicy::current();
        if let Some(cursor) = &query.cursor {
            assert_eq!(cursor.planned_at, planned_at);
            assert_eq!(cursor.binding_sha256, binding.sha256()?);
        }
        let after = query
            .cursor
            .as_ref()
            .map_or(0, |value| value.after_evidence_revision);
        let remaining: Vec<_> = self
            .0
            .facts
            .iter()
            .filter(|facts| facts.evidence_revision > after)
            .collect();
        let truncated = remaining.len() > query.limit;
        let facts: Vec<_> = remaining.into_iter().take(query.limit).collect();
        let next_cursor = if truncated {
            Some(TaskEvidenceMaintenanceCursor {
                binding_sha256: binding.sha256()?,
                planning_revision: 7,
                evidence_revision: 100,
                planned_at: planned_at.to_owned(),
                after_evidence_revision: facts.last().unwrap().evidence_revision,
            })
        } else {
            None
        };
        let pending = self.0.intent.lock().unwrap().clone();
        let candidates = facts
            .iter()
            .map(|facts| {
                if let Some(intent) = pending.as_ref().filter(|intent| intent.facts == **facts) {
                    TaskEvidenceRetirementPreviewCandidate::ResumeIntent {
                        intent: Box::new(intent.clone()),
                    }
                } else {
                    TaskEvidenceRetirementPreviewCandidate::NewIntent {
                        facts: Box::new((*facts).clone()),
                    }
                }
            })
            .collect();
        Ok(TaskEvidenceMaintenancePreview {
            binding,
            policy: policy.clone(),
            planned_at: planned_at.to_owned(),
            cutoff_at: policy.cutoff_at(planned_at)?,
            planning_revision: 7,
            evidence_revision: 100,
            candidates,
            scanned_events: facts.len(),
            protected_counts: Vec::new(),
            truncated,
            next_cursor,
        })
    }
    fn load_intent(&self, _: &str, id: &str) -> Result<Option<TaskEvidenceRetirementIntent>> {
        Ok(self
            .0
            .intent
            .lock()
            .unwrap()
            .clone()
            .filter(|intent| intent.retirement_id == id))
    }
    fn replay_result(
        &self,
        _: &ApprovedTaskEvidenceMaintenancePlan,
        _: usize,
    ) -> Result<Option<TaskEvidenceRetirementResult>> {
        Ok(self.0.replay.lock().unwrap().clone())
    }
    fn retire_prepared(
        &self,
        approved: &ApprovedTaskEvidenceMaintenancePlan,
        index: usize,
        intent: Option<&TaskEvidenceRetirementIntent>,
        prepared: Box<dyn PreparedArtifactRemoval>,
        _: &str,
    ) -> Result<TaskEvidenceRetirementResult> {
        let candidate = approved.candidate(index)?;
        assert_eq!(prepared.observation(), &candidate.observation);
        if let Some(intent) = intent {
            assert!(intent.matches_candidate(candidate));
        }
        prepared.revalidate()?;
        self.0.mutations.fetch_add(1, Ordering::SeqCst);
        self.0.inside_repository.store(true, Ordering::SeqCst);
        let observed = prepared.remove();
        self.0.inside_repository.store(false, Ordering::SeqCst);
        assert_eq!(observed?, ArtifactRemovalObservation::ObservedRemoval);
        if self.0.fail_after_event.lock().unwrap().as_deref()
            == Some(candidate.facts.receipt_event_id.as_str())
        {
            bail!("fixture private error after deletion must not enter public result");
        }
        Ok(terminal_result(
            candidate,
            false,
            TaskEvidenceRetirementObservation::ObservedRemoval,
        ))
    }
    fn recover_prepared(
        &self,
        approved: &ApprovedTaskEvidenceMaintenancePlan,
        index: usize,
        intent: &TaskEvidenceRetirementIntent,
        prepared: Box<dyn PreparedArtifactRecovery>,
        _: &str,
    ) -> Result<TaskEvidenceRetirementResult> {
        let candidate = approved.candidate(index)?;
        assert!(intent.matches_candidate(candidate));
        assert_eq!(prepared.original(), &intent.observation);
        self.0.mutations.fetch_add(1, Ordering::SeqCst);
        self.0.inside_repository.store(true, Ordering::SeqCst);
        let observed = prepared.observe_absence();
        self.0.inside_repository.store(false, Ordering::SeqCst);
        assert_eq!(observed?, ArtifactRecoveryObservation::ObservedAbsence);
        Ok(terminal_result(
            candidate,
            false,
            TaskEvidenceRetirementObservation::ObservedAbsence,
        ))
    }
    fn history(
        &self,
        _: &str,
        query: &TaskEvidenceRetirementHistoryQuery,
    ) -> Result<TaskEvidenceRetirementHistoryPage> {
        query.validate()?;
        self.0.histories.fetch_add(1, Ordering::SeqCst);
        Ok(TaskEvidenceRetirementHistoryPage {
            binding: self.0.binding.lock().unwrap().clone(),
            entries: Vec::new(),
            truncated: false,
            next_sequence: None,
        })
    }
}

struct Availability(Arc<State>);
impl TaskEvidenceArtifactAvailabilityPort for Availability {
    fn with_available_artifact(
        &self,
        _: &str,
        _: &TaskEvidenceArtifactKey,
        read: &mut dyn FnMut() -> Result<()>,
    ) -> Result<()> {
        self.0.guard_calls.fetch_add(1, Ordering::SeqCst);
        if !self.0.guard_allowed.load(Ordering::SeqCst) {
            bail!("fixture availability denied");
        }
        self.0.inside_read.store(true, Ordering::SeqCst);
        let result = read();
        self.0.inside_read.store(false, Ordering::SeqCst);
        result?;
        if self.0.fail_guard_after_read.load(Ordering::SeqCst) {
            bail!("fixture read transaction unavailable after observation");
        }
        Ok(())
    }
}

struct Removal(Arc<State>);
impl TaskEvidenceArtifactRemovalPort for Removal {
    fn observe(
        &self,
        _: &TaskEvidenceMaintenanceBinding,
        key: &TaskEvidenceArtifactKey,
    ) -> Result<TaskEvidenceArtifactObservation> {
        assert!(self.0.inside_read.load(Ordering::SeqCst));
        self.0.observations.fetch_add(1, Ordering::SeqCst);
        Ok(observation(key))
    }
    fn prepare(
        &self,
        _: &TaskEvidenceMaintenanceBinding,
        expected: &TaskEvidenceArtifactObservation,
    ) -> Result<Box<dyn PreparedArtifactRemoval>> {
        assert!(!self.0.inside_read.load(Ordering::SeqCst));
        self.0.preparations.fetch_add(1, Ordering::SeqCst);
        if self.0.fail_prepare.load(Ordering::SeqCst) {
            bail!("fixture exact file unavailable");
        }
        Ok(Box::new(Prepared {
            state: self.0.clone(),
            observed: expected.clone(),
        }))
    }
    fn prepare_recovery(
        &self,
        _: &TaskEvidenceMaintenanceBinding,
        original: &TaskEvidenceArtifactObservation,
    ) -> Result<Box<dyn PreparedArtifactRecovery>> {
        assert!(!self.0.inside_read.load(Ordering::SeqCst));
        self.0.recoveries.fetch_add(1, Ordering::SeqCst);
        Ok(Box::new(Prepared {
            state: self.0.clone(),
            observed: original.clone(),
        }))
    }
}

struct Prepared {
    state: Arc<State>,
    observed: TaskEvidenceArtifactObservation,
}
impl PreparedArtifactRemoval for Prepared {
    fn observation(&self) -> &TaskEvidenceArtifactObservation {
        &self.observed
    }
    fn revalidate(&self) -> Result<()> {
        self.observed.validate()
    }
    fn remove(self: Box<Self>) -> Result<ArtifactRemovalObservation> {
        assert!(self.state.inside_repository.load(Ordering::SeqCst));
        self.state.native_removals.fetch_add(1, Ordering::SeqCst);
        if self.state.lose_permit_after_remove.load(Ordering::SeqCst) {
            self.state.permit_valid.store(false, Ordering::SeqCst);
        }
        Ok(ArtifactRemovalObservation::ObservedRemoval)
    }
}
impl PreparedArtifactRecovery for Prepared {
    fn original(&self) -> &TaskEvidenceArtifactObservation {
        &self.observed
    }
    fn observe_absence(self: Box<Self>) -> Result<ArtifactRecoveryObservation> {
        assert!(self.state.inside_repository.load(Ordering::SeqCst));
        self.state.native_absences.fetch_add(1, Ordering::SeqCst);
        Ok(ArtifactRecoveryObservation::ObservedAbsence)
    }
}

struct Runtime(Arc<State>);
struct Permit(Arc<State>);
impl ParallelPoolMutationPermit for Permit {
    fn verify_pool_root(&self, _: &Path) -> std::result::Result<(), String> {
        if self.0.permit_valid.load(Ordering::SeqCst) {
            Ok(())
        } else {
            Err("fixture replaced permit".to_owned())
        }
    }
}
impl ParallelModeRuntimePort for Runtime {
    fn acquire_pool_mutation_permit(
        &self,
        _: &Path,
        _: &Path,
        _: Duration,
        _: Duration,
    ) -> std::result::Result<Box<dyn ParallelPoolMutationPermit>, String> {
        self.0.permits.fetch_add(1, Ordering::SeqCst);
        Ok(Box::new(Permit(self.0.clone())))
    }
    fn paths_match_securely(&self, left: &Path, right: &Path) -> bool {
        left == right
    }
    fn current_timestamp(&self) -> String {
        self.0.now.lock().unwrap().clone()
    }
    fn detect_git_repo_root(&self, _: &str) -> Option<String> {
        None
    }
    fn command_succeeds(&self, _: &str, _: &[&str]) -> bool {
        panic!("no external command")
    }
    fn run_command(&self, _: &str, _: &[&str], _: Option<&str>) -> Option<String> {
        panic!("no external command")
    }
    fn run_command_with_stdin(&self, _: &str, _: &[&str], _: &str) -> Option<String> {
        panic!("no external command")
    }
    fn find_executable(&self, _: &str) -> Option<PathBuf> {
        None
    }
    fn gh_auth_status(&self, _: Option<&str>) -> bool {
        panic!("no GitHub access")
    }
    fn canonicalize_best_effort(&self, value: &Path) -> PathBuf {
        value.to_path_buf()
    }
    fn path_exists(&self, _: &Path) -> bool {
        false
    }
    fn ensure_directory_exists(&self, _: &Path) -> std::io::Result<()> {
        panic!("no directory creation")
    }
    fn write_runtime_mirror_atomic(&self, _: &Path, _: &Path, _: &str) -> std::io::Result<()> {
        panic!("no mirror write")
    }
    fn read_runtime_mirror_optional(&self, _: &Path, _: &Path) -> std::io::Result<Option<String>> {
        panic!("no mirror read")
    }
    fn read_runtime_mirror_directory(
        &self,
        _: &Path,
        _: &Path,
    ) -> std::io::Result<Vec<(PathBuf, String)>> {
        panic!("no mirror read")
    }
    fn remove_runtime_mirror_file(&self, _: &Path, _: &Path) -> std::io::Result<()> {
        panic!("no mirror removal")
    }
}
