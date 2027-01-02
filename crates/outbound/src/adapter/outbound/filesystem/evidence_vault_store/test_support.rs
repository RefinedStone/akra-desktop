//! 합성 키와 임시 Vault 이다. 실제 키나 이슈가 아니다.
use super::*;
use crate::application::port::outbound::evidence_vault_port::{VaultKey, VaultRecordKey};
use crate::domain::issue_work::{IssueProjectScope, IssueReference};
use std::fs;
use std::time::{SystemTime, UNIX_EPOCH};

pub const KEY_ID: &str = "synthetic-key-1";

pub const KEY: [u8; 32] = [7; 32];

pub fn temp_vault(label: &str) -> PathBuf {
    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("system time")
        .as_nanos();
    let path = crate::test_utils::platform_safe_temp_dir().join(format!(
        "akra-evidence-vault-{label}-{}-{unique}",
        std::process::id()
    ));
    vault_fs::prepare_writer_root(&path).expect("private temp directory");
    fs::canonicalize(path).expect("physical temp directory")
}

pub fn scope(workspace_dir: &str) -> VaultRecordScope {
    VaultRecordScope {
        issue: IssueReference {
            provider: IssueProvider::GitHub,
            server_id: "github.com".to_string(),
            repository_id: "R_1".to_string(),
            issue_id: "I_1".to_string(),
            project_scope: IssueProjectScope {
                workspace_dir: workspace_dir.to_string(),
            },
        },
        field: VaultRecordField::Body,
        binding: VaultRecordBinding::PublishIntent("intent-1".to_string()),
    }
}

pub fn project_scope() -> VaultRecordScope {
    scope("/work/project")
}

pub fn key(key_id: &str, key: &[u8]) -> VaultRecordKey {
    VaultRecordKey {
        key_id: key_id.to_string(),
        key: VaultKey::new(key.to_vec()),
    }
}

pub fn load(
    adapter: &FilesystemEvidenceVaultStoreAdapter,
    scope: VaultRecordScope,
) -> Result<VaultPlaintext, VaultStoreError> {
    adapter.load(VaultRecordLoadRequest {
        scope,
        key: key(KEY_ID, &KEY),
    })
}
