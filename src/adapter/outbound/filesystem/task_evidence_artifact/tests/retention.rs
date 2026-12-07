use super::*;
use crate::application::port::outbound::task_evidence_artifact_removal_port::TaskEvidenceArtifactRemovalPort;
use crate::application::port::task_evidence_maintenance_contract::{
    ArtifactRecoveryObservation, ArtifactRemovalObservation, TaskEvidenceArtifactObservation,
    TaskEvidenceMaintenanceBinding,
};
use akra_verification::ports::task_evidence_artifact_port::SealedEvidence;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

#[derive(Clone, Copy)]
enum ReadMode {
    Allow,
    Deny,
    FailAfterRead,
    RepeatCallback,
}

struct RecordingAvailability {
    active: Arc<AtomicBool>,
    calls: AtomicUsize,
    mode: ReadMode,
}

impl TaskEvidenceArtifactAvailabilityPort for RecordingAvailability {
    fn with_available_artifact(
        &self,
        _: &str,
        key: &TaskEvidenceArtifactKey,
        read: &mut dyn FnMut() -> Result<()>,
    ) -> Result<()> {
        key.validate()?;
        self.calls.fetch_add(1, Ordering::SeqCst);
        if matches!(self.mode, ReadMode::Deny) {
            bail!("artifact is pending or retired");
        }
        self.active.store(true, Ordering::SeqCst);
        let result = read();
        if matches!(self.mode, ReadMode::RepeatCallback) {
            let _ = read();
        }
        self.active.store(false, Ordering::SeqCst);
        result?;
        if matches!(self.mode, ReadMode::FailAfterRead) {
            bail!("authority read verification failed");
        }
        Ok(())
    }
}

#[test]
fn all_sealed_read_paths_hold_the_reader_and_never_call_the_writer_resolver() {
    let mut fixture = Fixture::new();
    fs::write(fixture.prepare(), b"worker bytes").unwrap();
    let worker = fixture.capture().unwrap();
    let host = fixture
        .adapter
        .seal_host_capture("workspace", &fixture.attempt.attempt_id, b"host bytes")
        .unwrap();
    let active = Arc::new(AtomicBool::new(false));
    let calls = Arc::new(AtomicUsize::new(0));
    let availability = Arc::new(RecordingAvailability {
        active: active.clone(),
        calls: AtomicUsize::new(0),
        mode: ReadMode::Allow,
    });
    let root = fixture.root.clone();
    fixture.adapter = FilesystemTaskEvidenceArtifactAdapter::new(Arc::new(|_| {
        panic!("a sealed reader must not initialize or repair a runtime")
    }))
    .with_read_runtime_directory(Arc::new({
        let active = active.clone();
        let calls = calls.clone();
        move |_| {
            assert!(active.load(Ordering::SeqCst));
            calls.fetch_add(1, Ordering::SeqCst);
            Ok(root.clone())
        }
    }))
    .with_availability(availability.clone());

    fixture
        .adapter
        .verify_sealed("workspace", &fixture.attempt, &worker)
        .unwrap();
    fixture
        .adapter
        .verify_host_capture("workspace", &fixture.attempt.attempt_id, &host)
        .unwrap();
    assert_eq!(
        fixture
            .adapter
            .preview_bytes(
                "workspace",
                SealedEvidence::Worker(&fixture.attempt, &worker)
            )
            .unwrap(),
        b"worker bytes"
    );
    assert_eq!(
        fixture
            .adapter
            .preview_bytes(
                "workspace",
                SealedEvidence::Host(&fixture.attempt.attempt_id, &host)
            )
            .unwrap(),
        b"host bytes"
    );
    assert_eq!(availability.calls.load(Ordering::SeqCst), 4);
    assert_eq!(calls.load(Ordering::SeqCst), 4);
    assert!(!active.load(Ordering::SeqCst));
}

#[test]
fn unavailable_or_retired_evidence_performs_no_read_and_read_failure_exposes_no_bytes() {
    let mut fixture = Fixture::new();
    fs::write(fixture.prepare(), b"private worker bytes").unwrap();
    let worker = fixture.capture().unwrap();
    let host = fixture
        .adapter
        .seal_host_capture(
            "workspace",
            &fixture.attempt.attempt_id,
            b"private host bytes",
        )
        .unwrap();
    let read_calls = Arc::new(AtomicUsize::new(0));
    let root = fixture.root.clone();
    let resolver: Arc<RuntimeDirectory> = Arc::new({
        let read_calls = read_calls.clone();
        move |_| {
            read_calls.fetch_add(1, Ordering::SeqCst);
            Ok(root.clone())
        }
    });
    // No availability injection is closed, even with a valid existing runtime.
    fixture.adapter = FilesystemTaskEvidenceArtifactAdapter::new(Arc::new(|_| panic!("writer")))
        .with_read_runtime_directory(resolver.clone());
    assert!(
        fixture
            .adapter
            .verify_sealed("workspace", &fixture.attempt, &worker)
            .is_err()
    );
    assert!(
        fixture
            .adapter
            .verify_host_capture("workspace", &fixture.attempt.attempt_id, &host)
            .is_err()
    );
    assert!(
        fixture
            .adapter
            .preview_bytes(
                "workspace",
                SealedEvidence::Worker(&fixture.attempt, &worker)
            )
            .is_err()
    );
    assert_eq!(read_calls.load(Ordering::SeqCst), 0);

    for mode in [
        ReadMode::Deny,
        ReadMode::FailAfterRead,
        ReadMode::RepeatCallback,
    ] {
        read_calls.store(0, Ordering::SeqCst);
        fixture.adapter =
            FilesystemTaskEvidenceArtifactAdapter::new(Arc::new(|_| panic!("writer")))
                .with_read_runtime_directory(resolver.clone())
                .with_availability(Arc::new(RecordingAvailability {
                    active: Arc::new(AtomicBool::new(false)),
                    calls: AtomicUsize::new(0),
                    mode,
                }));
        assert!(
            fixture
                .adapter
                .preview_bytes(
                    "workspace",
                    SealedEvidence::Worker(&fixture.attempt, &worker)
                )
                .is_err()
        );
        assert_eq!(
            read_calls.load(Ordering::SeqCst),
            if matches!(mode, ReadMode::Deny) { 0 } else { 1 }
        );
    }
    assert_eq!(fs::read(fixture.sealed()).unwrap(), b"private worker bytes");
}

#[test]
fn granting_availability_without_a_readonly_resolver_does_not_fall_back_to_initialization() {
    let fixture = Fixture::new();
    let adapter = FilesystemTaskEvidenceArtifactAdapter::new(Arc::new(|_| panic!("writer")))
        .with_availability(Arc::new(FilesystemOnlyAvailability));
    let artifact = artifact_for_bytes(b"host bytes").unwrap();
    assert!(
        adapter
            .verify_host_capture("workspace", &fixture.attempt.attempt_id, &artifact)
            .is_err()
    );
    assert!(!fixture.root.join("evidence").exists());
}

fn binding(fixture: &Fixture) -> TaskEvidenceMaintenanceBinding {
    TaskEvidenceMaintenanceBinding {
        canonical_workspace: fixture.root.to_string_lossy().into_owned(),
        canonical_repo_root: fixture.root.to_string_lossy().into_owned(),
        repository_identity: format!("akra-repository-incarnation-v1:{}", "c".repeat(64)),
        authority_store_path: fixture
            .root
            .join("authority.sqlite3")
            .to_string_lossy()
            .into_owned(),
        runtime_dir: fixture.root.to_string_lossy().into_owned(),
    }
}

fn removal_adapter(
    binding: &TaskEvidenceMaintenanceBinding,
) -> FilesystemTaskEvidenceArtifactRemovalAdapter {
    let binding = binding.clone();
    FilesystemTaskEvidenceArtifactRemovalAdapter::new(Arc::new(move |_| Ok(binding.clone())))
}

fn observe(
    adapter: &FilesystemTaskEvidenceArtifactRemovalAdapter,
    binding: &TaskEvidenceMaintenanceBinding,
    key: &TaskEvidenceArtifactKey,
) -> TaskEvidenceArtifactObservation {
    let mut result = None;
    FilesystemOnlyAvailability
        .with_available_artifact(&binding.canonical_workspace, key, &mut || {
            result = Some(adapter.observe(binding, key)?);
            Ok(())
        })
        .unwrap();
    result.unwrap()
}

#[test]
fn removal_adapter_preserves_receipt_data_and_separates_worker_and_host_namespaces() {
    let fixture = Fixture::new();
    fs::write(fixture.prepare(), b"worker bytes").unwrap();
    let worker = fixture.capture().unwrap();
    let host = fixture
        .adapter
        .seal_host_capture("workspace", &fixture.attempt.attempt_id, b"host bytes")
        .unwrap();
    let binding = binding(&fixture);
    let adapter = removal_adapter(&binding);
    let worker_key = TaskEvidenceArtifactKey {
        kind: TaskEvidenceArtifactKind::Worker,
        attempt_id: fixture.attempt.attempt_id.clone(),
        artifact: worker.clone(),
    };
    let host_key = TaskEvidenceArtifactKey {
        kind: TaskEvidenceArtifactKind::Host,
        attempt_id: fixture.attempt.attempt_id.clone(),
        artifact: host.clone(),
    };
    let host_observed = observe(&adapter, &binding, &host_key);
    let worker_observed = observe(&adapter, &binding, &worker_key);
    assert_ne!(
        host_observed.native.parent_key,
        worker_observed.native.parent_key
    );
    let receipt_before = serde_json::to_vec(&worker_key).unwrap();
    let prepared = adapter.prepare(&binding, &worker_observed).unwrap();
    assert_eq!(prepared.observation(), &worker_observed);
    prepared.revalidate().unwrap();
    assert_eq!(
        prepared.remove().unwrap(),
        ArtifactRemovalObservation::ObservedRemoval
    );
    assert_eq!(serde_json::to_vec(&worker_key).unwrap(), receipt_before);
    assert!(!fixture.sealed().exists());
    assert_eq!(observe(&adapter, &binding, &host_key), host_observed);
    let recovery = adapter
        .prepare_recovery(&binding, &worker_observed)
        .unwrap();
    assert_eq!(recovery.original(), &worker_observed);
    let result = recovery.observe_absence().unwrap();
    if worker_observed.native.parent_recovery_key.is_some() {
        assert_eq!(result, ArtifactRecoveryObservation::ObservedAbsence);
    } else {
        assert!(matches!(result, ArtifactRecoveryObservation::Unknown(_)));
    }
}

#[test]
fn maintenance_rechecks_binding_and_missing_paths_are_never_created_or_repaired() {
    let fixture = Fixture::new();
    let binding = binding(&fixture);
    let adapter = removal_adapter(&binding);
    let key = TaskEvidenceArtifactKey {
        kind: TaskEvidenceArtifactKind::Worker,
        attempt_id: fixture.attempt.attempt_id.clone(),
        artifact: artifact_for_bytes(b"not published").unwrap(),
    };
    assert!(adapter.observe(&binding, &key).is_err());
    assert!(!fixture.root.join("evidence").exists());
    fs::write(fixture.prepare(), b"worker bytes").unwrap();
    let artifact = fixture.capture().unwrap();
    let key = TaskEvidenceArtifactKey { artifact, ..key };
    let observed = observe(&adapter, &binding, &key);
    let mut changed = binding.clone();
    changed.repository_identity = format!("akra-repository-incarnation-v1:{}", "d".repeat(64));
    assert!(adapter.observe(&changed, &key).is_err());
    assert!(adapter.prepare(&changed, &observed).is_err());
    assert!(adapter.prepare_recovery(&changed, &observed).is_err());
    assert_eq!(fs::read(fixture.sealed()).unwrap(), b"worker bytes");
}
