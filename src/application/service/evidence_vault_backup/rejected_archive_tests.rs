use super::*;
use crate::adapter::outbound::filesystem::evidence_vault_backup::FilesystemEvidenceVaultBackupAdapter;
use crate::adapter::outbound::filesystem::evidence_vault_store::FilesystemEvidenceVaultStoreAdapter;
use crate::adapter::outbound::vault_key_store::FakeVaultKeyStoreAdapter;
use crate::application::port::outbound::evidence_vault_backup_port::{
    EvidenceVaultBackupPort, VAULT_RECOVERY_KEY_LEN, VaultBackupError, VaultBackupExportRequest,
    VaultBackupProjectApproval, VaultBackupRecoveryMode, VaultRecoveryKey,
};
use crate::application::port::outbound::evidence_vault_port::{
    EvidenceVaultStorePort, VaultBindingCommitPolicy, VaultBindingCommitRequest,
    VaultBindingCommitResult, VaultBindingFields, VaultKey, VaultPlaintext, VaultRecordBinding,
    VaultRecordField, VaultRecordKey, VaultRecordLoadRequest, VaultRecordScope,
};
use crate::application::service::evidence_vault_unlock::{
    EvidenceVaultUnlockService, VaultUserDecision,
};
use crate::domain::issue_publish_intent::confirmed_version_name;
use crate::domain::issue_work::{IssueFieldHash, IssueProjectScope, IssueProvider, IssueReference};
use std::sync::Arc;

#[test]
fn a_rejected_archive_does_not_initialize_a_key_on_a_fresh_device() {
    let key_store = Arc::new(FakeVaultKeyStoreAdapter::new());
    let root = crate::test_utils::platform_safe_temp_dir()
        .join(format!("rejected-vault-{}", rand::random::<u128>()));
    let service = EvidenceVaultBackupService::new(
        Arc::new(FilesystemEvidenceVaultStoreAdapter::new(root.clone())),
        Arc::new(FilesystemEvidenceVaultBackupAdapter::new(root)),
        Arc::new(EvidenceVaultUnlockService::new(key_store.clone())),
    );
    let (altered, recovery_key, project) = archive_with_an_altered_record();
    for (archive, recovery_key, projects, expected) in [
        (
            "not an archive".to_owned(),
            VaultRecoveryKey::new(vec![0; VAULT_RECOVERY_KEY_LEN]),
            Vec::new(),
            VaultBackupError::CorruptArchive,
        ),
        (
            altered,
            recovery_key,
            vec![project],
            VaultBackupError::RecoveryKeyRejected,
        ),
    ] {
        let result = service.import(VaultBackupApprovedImport {
            archive,
            recovery_key,
            decision: VaultUserDecision::Confirmed,
            recovery_mode: VaultBackupRecoveryMode::PreserveLocal,
            projects,
        });
        assert_eq!(result, Err(VaultBackupFailure::Backup(expected)));
        assert!(key_store.stored_key().is_none());
        assert_eq!(key_store.initialization_count(), 0);
    }
}

fn archive_with_an_altered_record() -> (String, VaultRecoveryKey, VaultBackupProjectApproval) {
    let root = crate::test_utils::platform_safe_temp_dir()
        .join(format!("altered-vault-{}", rand::random::<u128>()));
    crate::adapter::outbound::filesystem::vault_fs::prepare_writer_root(&root).unwrap();
    let scope = VaultRecordScope::current_version(IssueReference {
        provider: IssueProvider::GitHub,
        server_id: "github.com".into(),
        repository_id: "R_fixture".into(),
        issue_id: "I_1".into(),
        project_scope: IssueProjectScope {
            workspace_dir: "/synthetic/backup".into(),
        },
    });
    let key = VaultRecordKey {
        key_id: "fixture-key".into(),
        key: VaultKey::new(vec![1; 32]),
    };
    let store = FilesystemEvidenceVaultStoreAdapter::new(root.clone());
    let binding = store
        .begin_binding(VaultRecordLoadRequest {
            scope: scope.clone(),
            key: key.clone(),
        })
        .unwrap();
    let expected = binding.snapshot().token.clone();
    let committed = binding
        .commit(VaultBindingCommitRequest {
            expected,
            operation_id: "altered-synthetic".into(),
            base_version: confirmed_version_name(&IssueFieldHash::of_fields("title", "body")),
            approval_digest: [8; 32],
            fields: VaultBindingFields {
                title: None,
                body: Some(VaultPlaintext::new("original".into())),
            },
            policy: VaultBindingCommitPolicy::InstallIfMissing,
        })
        .unwrap();
    let VaultBindingCommitResult::Committed(receipt) = committed else {
        panic!("the binding is new");
    };
    let mut scopes = vec![scope.clone()];
    for field in [VaultRecordField::Title, VaultRecordField::Body] {
        scopes.push(VaultRecordScope {
            issue: scope.issue.clone(),
            field,
            binding: VaultRecordBinding::ConfirmedVersion(receipt.version.clone()),
        });
    }
    let project = VaultBackupProjectApproval {
        source: scope.issue.project_scope.clone(),
        local: scope.issue.project_scope.clone(),
    };
    let recovery_key = VaultRecoveryKey::new(vec![8; VAULT_RECOVERY_KEY_LEN]);
    let archive = FilesystemEvidenceVaultBackupAdapter::new(root)
        .export(VaultBackupExportRequest {
            scopes,
            key,
            recovery_key: recovery_key.clone(),
        })
        .unwrap();
    let mut archive: serde_json::Value = serde_json::from_str(&archive).unwrap();
    archive["records"][0]["record"] = "altered fixture".into();
    (archive.to_string(), recovery_key, project)
}
