//! 확인된 판과 Vault 필드의 연결을 만드는 합성 자료이다.
use super::*;
use crate::application::port::outbound::evidence_vault_port::{
    EvidenceVaultStorePort, VaultKey, VaultRecordSaveRequest,
};
use crate::domain::issue_work::{IssueProjectScope, IssueProvider, IssueReference};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub struct Fixture {
    pub root: PathBuf,
}

impl Fixture {
    pub fn new(label: &str) -> Self {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = crate::test_utils::platform_safe_temp_dir().join(format!(
            "akra-binding-{label}-{}-{unique}",
            std::process::id()
        ));
        vault_fs::prepare_writer_root(&root).unwrap();
        Self {
            root: fs::canonicalize(root).unwrap(),
        }
    }

    pub fn store(&self) -> FilesystemEvidenceVaultStoreAdapter {
        FilesystemEvidenceVaultStoreAdapter::new(self.root.clone())
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

pub fn key() -> VaultRecordKey {
    VaultRecordKey {
        key_id: "synthetic-binding-key".to_string(),
        key: VaultKey::new(vec![7; 32]),
    }
}

pub fn issue() -> IssueReference {
    IssueReference {
        provider: IssueProvider::GitHub,
        server_id: "github.com".to_string(),
        repository_id: "R_binding".to_string(),
        issue_id: "I_binding".to_string(),
        project_scope: IssueProjectScope {
            workspace_dir: "/synthetic/binding".to_string(),
        },
    }
}

pub fn load_request() -> VaultRecordLoadRequest {
    VaultRecordLoadRequest {
        scope: VaultRecordScope::current_version(issue()),
        key: key(),
    }
}

pub fn base_version() -> String {
    format!("1:{}", "a".repeat(64))
}

pub fn fields(title: Option<&str>, body: Option<&str>) -> VaultBindingFields {
    VaultBindingFields {
        title: title.map(|value| VaultPlaintext::new(value.to_string())),
        body: body.map(|value| VaultPlaintext::new(value.to_string())),
    }
}

pub fn old_fields() -> VaultBindingFields {
    fields(Some("synthetic-old-title"), Some("synthetic-old-body"))
}

pub fn desired_fields(label: &str) -> VaultBindingFields {
    fields(
        Some(&format!("synthetic-{label}-title")),
        Some(&format!("synthetic-{label}-body")),
    )
}

pub fn request(
    expected: VaultBindingToken,
    operation: &str,
    fields: VaultBindingFields,
) -> VaultBindingCommitRequest {
    VaultBindingCommitRequest {
        expected,
        operation_id: operation.to_string(),
        base_version: base_version(),
        approval_digest: [5; 32],
        fields,
        policy: VaultBindingCommitPolicy::ReplaceExpected,
    }
}

pub fn field_scope(version: &str, field: VaultRecordField) -> VaultRecordScope {
    VaultRecordScope {
        issue: issue(),
        field,
        binding: VaultRecordBinding::ConfirmedVersion(version.to_string()),
    }
}

pub fn seed_fields(
    store: &FilesystemEvidenceVaultStoreAdapter,
    version: &str,
    fields: &VaultBindingFields,
) {
    for (field, plaintext) in [
        (VaultRecordField::Title, &fields.title),
        (VaultRecordField::Body, &fields.body),
    ] {
        if let Some(plaintext) = plaintext {
            store
                .seed_record_for_test(VaultRecordSaveRequest {
                    scope: field_scope(version, field),
                    key: key(),
                    plaintext: plaintext.clone(),
                })
                .unwrap();
        }
    }
}

pub fn seed_legacy(store: &FilesystemEvidenceVaultStoreAdapter) -> VaultBindingToken {
    seed_fields(store, &base_version(), &old_fields());
    store
        .seed_record_for_test(VaultRecordSaveRequest {
            scope: load_request().scope,
            key: key(),
            plaintext: VaultPlaintext::new(base_version()),
        })
        .unwrap();
    snapshot(store).token
}

pub fn snapshot(store: &FilesystemEvidenceVaultStoreAdapter) -> VaultBindingSnapshot {
    store
        .begin_binding(load_request())
        .unwrap()
        .snapshot()
        .clone()
}

pub fn current_fields(store: &FilesystemEvidenceVaultStoreAdapter) -> VaultBindingFields {
    let mut tx = store.begin_binding(load_request()).unwrap();
    let VaultBindingState::Readable { version } = tx.snapshot().state.clone() else {
        panic!("readable binding expected")
    };
    tx.load_version_fields(&version).unwrap()
}

pub fn all_records(root: &Path) -> BTreeMap<String, Vec<u8>> {
    let Ok(entries) = fs::read_dir(root.join("records")) else {
        return BTreeMap::new();
    };
    entries
        .map(|entry| {
            let entry = entry.unwrap();
            (
                entry.file_name().to_string_lossy().into_owned(),
                fs::read(entry.path()).unwrap(),
            )
        })
        .collect()
}
