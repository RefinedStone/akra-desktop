use super::*;
use crate::application::port::outbound::evidence_vault_port::{
    EvidenceVaultStorePort, VaultBindingCommitPolicy, VaultBindingCommitRequest,
    VaultBindingCommitResult, VaultBindingFields, VaultBindingState, VaultKey, VaultPlaintext,
    VaultRecordLoadRequest,
};
use crate::domain::issue_work::{IssueProjectScope, IssueProvider, IssueReference};

fn fixture_request() -> VaultRecordLoadRequest {
    VaultRecordLoadRequest {
        scope: VaultRecordScope::current_version(IssueReference {
            provider: IssueProvider::GitHub,
            server_id: "github.com".into(),
            repository_id: "R_fixture".into(),
            issue_id: "I_fixture".into(),
            project_scope: IssueProjectScope {
                workspace_dir: "/fixture".into(),
            },
        }),
        key: VaultRecordKey {
            key_id: "fixture".into(),
            key: VaultKey::new(vec![7; 32]),
        },
    }
}

fn install_generation(
    store: &FilesystemEvidenceVaultStoreAdapter,
    request: &VaultRecordLoadRequest,
    operation: &str,
) -> String {
    let binding = store.begin_binding(request.clone()).unwrap();
    let expected = binding.snapshot().token.clone();
    match binding
        .commit(VaultBindingCommitRequest {
            expected,
            operation_id: operation.into(),
            base_version: "synthetic-revision".into(),
            approval_digest: [0; 32],
            fields: VaultBindingFields {
                title: None,
                body: Some(VaultPlaintext::new(operation.into())),
            },
            policy: VaultBindingCommitPolicy::ReplaceExpected,
        })
        .unwrap()
    {
        VaultBindingCommitResult::Committed(receipt) => receipt.version,
        other => panic!("expected fixture generation: {other:?}"),
    }
}

#[test]
fn retention_removes_expired_records_but_keeps_young_current_and_reconnect_sources() {
    let root = vault_fs::DisposableVault::new();
    let store = FilesystemEvidenceVaultStoreAdapter::new(root.0.clone());
    let request = fixture_request();
    let install = |operation| install_generation(&store, &request, operation);
    let expired = install("expired");
    let pinned = install("reviewed source");
    store
        .begin_binding(request.clone())
        .unwrap()
        .retain_reconnect_source(&pinned)
        .unwrap();
    let fresh = install("recent");
    let current = install("current");
    let mut inventory = Inventory::read(&store, &request.scope).unwrap();
    for entry in &mut inventory.records {
        if matches!(&entry.kind, Kind::Generation(version) if version == &expired || version == &pinned || version == &current)
        {
            entry.retired_at = Some(0);
        }
    }
    inventory.persist(&store, &request.scope).unwrap();
    let expired_scope = VaultRecordScope {
        issue: request.scope.issue.clone(),
        field: VaultRecordField::Body,
        binding: VaultRecordBinding::ConfirmedVersion(expired.clone()),
    };
    let expired_ciphertext = std::fs::read(
        root.0
            .join(record_relative_path(&scope_bytes(&expired_scope))),
    )
    .unwrap();

    let binding = store.begin_binding(request.clone()).unwrap();
    let expected = binding.maintenance_revision().unwrap();
    let report = binding
        .maintain(
            &expected,
            &VaultCleanupPolicy {
                action: VaultLifecycleAction::RetainRecent,
                disposable_intents: Vec::new(),
            },
        )
        .unwrap();

    assert_eq!(report.removed, 1);
    assert!(
        !contains_file_bytes(&root.0, &expired_ciphertext),
        "retention must not leave a recoverable copy in the fixture Vault"
    );
    let mut binding = store.begin_binding(request).unwrap();
    assert_eq!(
        binding.snapshot().state,
        VaultBindingState::Readable {
            version: current.clone()
        }
    );
    assert!(
        binding
            .load_version_fields(&expired)
            .unwrap()
            .body
            .is_none()
    );
    for (version, expected) in [
        (pinned, "reviewed source"),
        (fresh, "recent"),
        (current, "current"),
    ] {
        assert_eq!(
            binding
                .load_version_fields(&version)
                .unwrap()
                .body
                .unwrap()
                .expose(),
            expected
        );
    }
}

fn contains_file_bytes(root: &std::path::Path, expected: &[u8]) -> bool {
    std::fs::read_dir(root).unwrap().any(|entry| {
        let entry = entry.unwrap();
        let kind = entry.file_type().unwrap();
        if kind.is_dir() {
            contains_file_bytes(&entry.path(), expected)
        } else {
            kind.is_file() && std::fs::read(entry.path()).unwrap() == expected
        }
    })
}

thread_local! {
    static STOP_AFTER_REMOVAL: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

const CLEANUP_STOP_CODE: i32 = 73;

pub(super) fn stop_after_removal_if_armed() {
    if STOP_AFTER_REMOVAL.get() {
        // Exit the disposable worker with its production leases still held.
        std::process::exit(CLEANUP_STOP_CODE);
    }
}

#[test]
fn interrupted_issue_delete_removes_reconnect_sources_and_resumes_after_restart() {
    use crate::application::port::outbound::evidence_vault_port::VaultRecordSaveRequest;

    const ROOT_ENV: &str = "AKRA_TEST_INTERRUPTED_ISSUE_DELETE_ROOT";
    let request = fixture_request();
    let delete = |store: &FilesystemEvidenceVaultStoreAdapter| {
        let binding = store.begin_binding(request.clone()).unwrap();
        let expected = binding.maintenance_revision().unwrap();
        binding
            .maintain(
                &expected,
                &VaultCleanupPolicy {
                    action: VaultLifecycleAction::DeleteIssue,
                    disposable_intents: Vec::new(),
                },
            )
            .unwrap()
    };
    if let Some(root) = std::env::var_os(ROOT_ENV) {
        STOP_AFTER_REMOVAL.set(true);
        delete(&FilesystemEvidenceVaultStoreAdapter::new(root.into()));
        panic!("expected the cleanup worker to stop after its first verified unlink");
    }

    let root = vault_fs::DisposableVault::new();
    let store = FilesystemEvidenceVaultStoreAdapter::new(root.0.clone());
    let pinned = install_generation(&store, &request, "reconnect source");
    store
        .begin_binding(request.clone())
        .unwrap()
        .retain_reconnect_source(&pinned)
        .unwrap();
    let current = install_generation(&store, &request, "current copy");
    let pending = VaultRecordScope {
        issue: request.scope.issue.clone(),
        binding: VaultRecordBinding::PublishIntent("unknown staging".into()),
        field: VaultRecordField::Body,
    };
    store
        .save(VaultRecordSaveRequest {
            scope: pending.clone(),
            key: request.key.clone(),
            plaintext: VaultPlaintext::new("pending copy".into()),
        })
        .unwrap();

    let path = |scope: &VaultRecordScope| root.0.join(record_relative_path(&scope_bytes(scope)));
    let generation = |version| {
        path(&VaultRecordScope {
            issue: request.scope.issue.clone(),
            binding: VaultRecordBinding::ConfirmedVersion(version),
            field: VaultRecordField::Body,
        })
    };
    let owned = [
        generation(pinned),
        generation(current),
        path(&request.scope),
    ];
    let originals = owned.each_ref().map(|path| std::fs::read(path).unwrap());
    let staged = std::fs::read(path(&pending)).unwrap();
    let worker = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            concat!(
                module_path!(),
                "::interrupted_issue_delete_removes_reconnect_sources_and_resumes_after_restart"
            )
            .split_once("::")
            .unwrap()
            .1,
            "--nocapture",
        ])
        .env(ROOT_ENV, &root.0)
        .output()
        .unwrap();
    assert_eq!(
        worker.status.code(),
        Some(CLEANUP_STOP_CODE),
        "{}",
        String::from_utf8_lossy(&worker.stderr)
    );
    assert_eq!(owned.iter().filter(|path| path.exists()).count(), 2);
    let reopened = FilesystemEvidenceVaultStoreAdapter::new(root.0.clone());
    assert_eq!(
        reopened
            .begin_binding(request.clone())
            .unwrap()
            .snapshot()
            .state,
        VaultBindingState::Deleted
    );
    let resumed = delete(&reopened);
    assert!(resumed.tombstoned);
    assert_eq!(
        (resumed.removed, resumed.retained, resumed.cleanup_pending),
        (2, 1, 0)
    );
    for ciphertext in originals {
        assert!(!contains_file_bytes(&root.0, &ciphertext));
    }
    assert_eq!(std::fs::read(path(&pending)).unwrap(), staged);
    assert_eq!(delete(&reopened).removed, 0);
}
