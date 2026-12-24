use super::*;
use crate::adapter::outbound::filesystem::evidence_vault_backup::FilesystemEvidenceVaultBackupAdapter;
use crate::adapter::outbound::filesystem::evidence_vault_store::FilesystemEvidenceVaultStoreAdapter;
use crate::adapter::outbound::filesystem::issue_publish_intent_journal::IssuePublishIntentJournalAdapter;
use crate::adapter::outbound::filesystem::vault_fs;
use crate::application::port::outbound::evidence_vault_backup_port::{
    EvidenceVaultBackupPort, VaultBackupError, VaultBackupExportRequest, VaultBackupImportRequest,
    VaultBackupProjectApproval, VaultBackupRecoveryMode, VaultRecoveryKey,
};
use crate::application::port::outbound::evidence_vault_port::{
    EvidenceVaultStorePort, VaultBindingCommitPolicy, VaultBindingCommitRequest,
    VaultBindingCommitResult, VaultBindingFields, VaultBindingState, VaultKey, VaultPlaintext,
    VaultRecordBinding, VaultRecordField, VaultRecordKey, VaultRecordLoadRequest,
    VaultRecordSaveRequest, VaultRecordScope, VaultStoreError,
};
use crate::application::service::evidence_vault_lifecycle::LocalVaultMaintenance;
use std::sync::Arc;

#[test]
fn typed_delete_is_scoped_and_retries_after_interruption_without_allowing_backup_restore() {
    let root = vault_fs::DisposableVault::new();
    let vault_root = root.0.join("vault");
    vault_fs::prepare_writer_root(&vault_root).unwrap();
    let runtime = root.0.join("runtime");
    vault_fs::prepare_writer_root(&runtime).unwrap();
    let journal = Arc::new(IssuePublishIntentJournalAdapter::new(move |_| {
        Ok(runtime.clone())
    }));
    let vault = Arc::new(FilesystemEvidenceVaultStoreAdapter::new(vault_root.clone()));
    let backup = FilesystemEvidenceVaultBackupAdapter::new(vault_root.clone());
    let key = VaultRecordKey {
        key_id: "fixture-key".to_owned(),
        key: VaultKey::new(vec![19; 32]),
    };
    let project = IssueProjectScope {
        workspace_dir: "/fixture/workspace".to_owned(),
    };
    let request = |issue: &str| VaultRecordLoadRequest {
        scope: VaultRecordScope::current_version(IssueReference {
            provider: IssueProvider::GitHub,
            server_id: "github.com".to_owned(),
            repository_id: "R_fixture".to_owned(),
            issue_id: issue.to_owned(),
            project_scope: project.clone(),
        }),
        key: key.clone(),
    };
    let first = request("I_first");
    let second = request("I_second");
    let install = |request: &VaultRecordLoadRequest, value: &str| {
        let binding = vault.begin_binding(request.clone()).unwrap();
        let expected = binding.snapshot().token.clone();
        let result = binding
            .commit(VaultBindingCommitRequest {
                expected,
                operation_id: value.to_owned(),
                base_version: "fixture-revision".to_owned(),
                approval_digest: [1; 32],
                fields: VaultBindingFields {
                    title: None,
                    body: Some(VaultPlaintext::new(value.to_owned())),
                },
                policy: VaultBindingCommitPolicy::InstallIfMissing,
            })
            .unwrap();
        let VaultBindingCommitResult::Committed(receipt) = result else {
            panic!("{result:?}")
        };
        receipt.version
    };
    let one = install(&first, "one");
    let other = install(&second, "two");
    let scope = |request: &VaultRecordLoadRequest, version: &str, field| VaultRecordScope {
        issue: request.scope.issue.clone(),
        binding: VaultRecordBinding::ConfirmedVersion(version.to_owned()),
        field,
    };
    let legacy = scope(&first, "legacy-unindexed", VaultRecordField::Body);
    vault
        .seed_record_for_test(VaultRecordSaveRequest {
            scope: legacy,
            key: key.clone(),
            plaintext: VaultPlaintext::new("legacy".to_owned()),
        })
        .unwrap();
    let recovery_key = VaultRecoveryKey::new(vec![21; 32]);
    let archive = backup
        .export(VaultBackupExportRequest {
            scopes: vec![
                first.scope.clone(),
                scope(&first, &one, VaultRecordField::Body),
                scope(&first, &one, VaultRecordField::Title),
            ],
            key: key.clone(),
            recovery_key: recovery_key.clone(),
        })
        .unwrap();
    let deletion = |vault: &Arc<FilesystemEvidenceVaultStoreAdapter>, mut input: &[u8]| {
        let mut stdout = Vec::new();
        let maintenance = LocalVaultMaintenance {
            workspace: first.scope.issue.project_scope.workspace_dir.clone(),
            vault: vault.clone(),
            journal: journal.clone(),
            key: key.clone(),
        };
        let status = execute(
            &maintenance,
            Execution {
                issue: first.scope.issue.clone(),
                action: VaultLifecycleAction::DeleteIssue,
            },
            (&mut input, &mut stdout),
        );
        (status, String::from_utf8(stdout).unwrap())
    };
    assert_eq!(deletion(&vault, b"DELETE I_second\n").0.unwrap(), 1);
    assert!(matches!(
        vault.begin_binding(first.clone()).unwrap().snapshot().state,
        VaultBindingState::Readable { .. }
    ));

    vault_fs::install_after_atomic_replace_error_hook("fixture lost tombstone acknowledgement");
    let (interrupted, _) = deletion(&vault, b"DELETE I_first\n");
    assert_eq!(
        interrupted.unwrap_err().downcast_ref::<VaultStoreError>(),
        Some(&VaultStoreError::WriteOutcomeUnknown)
    );
    let reopened = Arc::new(FilesystemEvidenceVaultStoreAdapter::new(vault_root));
    let deleted = reopened
        .begin_binding(first.clone())
        .unwrap()
        .snapshot()
        .clone();
    assert_eq!(deleted.state, VaultBindingState::Deleted);
    // The protected preview can still authenticate the old archive without reopening its binding.
    assert_eq!(
        crate::composition::desktop_restore::inspect_archive(&archive, &recovery_key).unwrap(),
        (2, vec![project.clone()])
    );
    assert_eq!(
        reopened
            .begin_binding(first.clone())
            .unwrap()
            .snapshot()
            .token,
        deleted.token
    );
    assert_eq!(
        backup.import(VaultBackupImportRequest {
            archive,
            recovery_key,
            local_key: key.clone(),
            projects: vec![VaultBackupProjectApproval {
                source: project.clone(),
                local: project
            }],
            recovery_mode: VaultBackupRecoveryMode::RecoverUnreadable,
        }),
        Err(VaultBackupError::Record(VaultStoreError::IssueDeleted))
    );

    let (status, output) = deletion(&reopened, b"DELETE I_first\n");
    assert_eq!(status.unwrap(), 2);
    assert!(output.contains("removed: 2; retained: 0; cleanup pending: 0"));
    assert!(output.contains("not verified or erased"));
    let (status, output) = deletion(&reopened, b"DELETE I_first\n");
    assert_eq!(status.unwrap(), 2);
    assert!(output.contains("removed: 0; retained: 0; cleanup pending: 0"));
    let mut binding = reopened.begin_binding(second).unwrap();
    assert_eq!(
        binding
            .load_version_fields(&other)
            .unwrap()
            .body
            .unwrap()
            .expose(),
        "two"
    );
}

#[test]
fn a_held_publication_blocks_vault_maintenance_only_if_it_may_have_been_sent() {
    use crate::application::port::inbound::vault_maintenance_port::VaultMaintenancePort;
    use crate::application::port::outbound::issue_publish_intent_journal_port::IssuePublishIntentJournalPort;
    use crate::domain::issue_publish_intent::{IssuePublishIntentRecord, IssuePublishIntentState};
    use crate::domain::issue_work::IssueFieldHash;

    let root = vault_fs::DisposableVault::new();
    let vault_root = root.0.join("vault");
    vault_fs::prepare_writer_root(&vault_root).unwrap();
    let runtime = root.0.join("runtime");
    vault_fs::prepare_writer_root(&runtime).unwrap();
    let journal = Arc::new(IssuePublishIntentJournalAdapter::new(move |_| {
        Ok(runtime.clone())
    }));
    let workspace = "/fixture/workspace";
    let issue = IssueReference {
        provider: IssueProvider::GitHub,
        server_id: "github.com".to_owned(),
        repository_id: "R_fixture".to_owned(),
        issue_id: "I_held".to_owned(),
        project_scope: IssueProjectScope {
            workspace_dir: workspace.to_owned(),
        },
    };
    let maintenance = LocalVaultMaintenance {
        workspace: workspace.to_owned(),
        vault: Arc::new(FilesystemEvidenceVaultStoreAdapter::new(vault_root)),
        journal: journal.clone(),
        key: VaultRecordKey {
            key_id: "fixture-key".to_owned(),
            key: VaultKey::new(vec![19; 32]),
        },
    };
    for (write_attempted, allowed) in [(None, false), (Some(true), false), (Some(false), true)] {
        journal
            .save(
                workspace,
                &IssuePublishIntentRecord {
                    intent_id: "held".to_owned(),
                    issue: issue.clone(),
                    previous_hash: IssueFieldHash::of_fields("Old", "old"),
                    approved_hash: IssueFieldHash::of_fields("New", "new"),
                    pending_vault_fields: Vec::new(),
                    state: IssuePublishIntentState::Held,
                    observed_hash: None,
                    restore_link_finalized: false,
                    restore_binding_attempt: None,
                    write_response_mismatch: false,
                    write_attempted,
                    sequence: 1,
                },
            )
            .unwrap();
        let result = maintenance.maintain(
            issue.clone(),
            VaultLifecycleAction::DeleteIssue,
            &mut || Ok(true),
        );
        assert_eq!(result.is_ok(), allowed, "{write_attempted:?}: {result:?}");
    }
}
