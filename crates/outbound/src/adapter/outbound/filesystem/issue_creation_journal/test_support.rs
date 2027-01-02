//! 비공개 runtime 폴더와 작업 폴더를 가진 임시 저장소이다.
use super::*;
use crate::domain::issue_creation::{
    IssueCreationIntentRecord, IssueCreationIntentState, IssueRepositoryReference,
};
use crate::domain::issue_work::{IssueProjectScope, IssueProvider};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

pub struct Fixture {
    pub root: PathBuf,
    pub workspace: PathBuf,
    pub runtime: PathBuf,
}

impl Fixture {
    pub fn new(label: &str) -> Self {
        let root = std::env::temp_dir().join(format!(
            "akra-create-journal-{label}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&root).unwrap();
        let root = fs::canonicalize(root).unwrap();
        let workspace = root.join("workspace");
        let runtime = root.join("runtime");
        fs::create_dir(&workspace).unwrap();
        fs::create_dir(&runtime).unwrap();
        fs::set_permissions(&runtime, fs::Permissions::from_mode(0o700)).unwrap();
        Self {
            root,
            workspace,
            runtime,
        }
    }

    pub fn adapter(&self) -> IssueCreationJournalAdapter {
        let runtime = self.runtime.clone();
        IssueCreationJournalAdapter::new(move |_| Ok(runtime.clone()))
    }

    pub fn record(&self) -> IssueCreationIntentRecord {
        IssueCreationIntentRecord {
            intent_id: "intent-1".to_string(),
            repository: IssueRepositoryReference {
                provider: IssueProvider::GitHub,
                server_id: "github.com".to_string(),
                repository_id: "R_1".to_string(),
                project_scope: IssueProjectScope {
                    workspace_dir: self.workspace.to_str().unwrap().to_string(),
                },
            },
            state: IssueCreationIntentState::Prepared,
            approved: None,
            pending_vault_fields: Vec::new(),
            created: None,
            observed_hash: None,
            write_response_mismatch: false,
            restore_link_finalized: false,
            shared_copy_only: false,
            predecessor_intent_id: None,
        }
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}
