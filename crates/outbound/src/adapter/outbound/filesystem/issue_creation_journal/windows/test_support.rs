//! Windows 의 비공개 폴더에 둔 생성 일지와 합성 이슈이다.
use super::super::IssueCreationJournalAdapter;
use super::*;
use crate::domain::issue_automation::source::IssueSourceRepository;
use crate::domain::issue_creation::{
    IssueCreationApproval, IssueCreationApprovedCopy, IssueCreationIntentState,
    IssueRepositoryReference,
};
use crate::domain::issue_work::{
    IssueFieldHash, IssueProjectScope, IssueProvider, IssueSharedCopy,
};

pub struct Fixture(pub PathBuf);

impl Fixture {
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        let root = crate::test_utils::platform_safe_temp_dir().join(format!(
            "akra-create-win-{}-{:016x}",
            std::process::id(),
            rand::random::<u64>()
        ));
        for dir in [
            &root,
            &root.join("workspace"),
            &root.join("runtime"),
            &root.join("vault"),
        ] {
            crate::private_directory::ensure_private_directory(dir).unwrap();
        }
        Self(fs::canonicalize(root).unwrap())
    }
    pub fn workspace(&self) -> String {
        self.0.join("workspace").to_str().unwrap().to_string()
    }
    pub fn runtime(&self) -> PathBuf {
        self.0.join("runtime")
    }
    pub fn adapter(&self) -> IssueCreationJournalAdapter {
        let runtime = self.runtime();
        IssueCreationJournalAdapter::new(move |_| Ok(runtime.clone()))
    }
    pub fn repository(&self) -> IssueRepositoryReference {
        IssueRepositoryReference {
            provider: IssueProvider::GitHub,
            server_id: "github.com".into(),
            repository_id: "R_WIDGET".into(),
            project_scope: IssueProjectScope {
                workspace_dir: self.workspace(),
            },
        }
    }
    pub fn source(&self) -> IssueSourceRepository {
        let r = self.repository();
        IssueSourceRepository {
            provider: r.provider,
            server_id: r.server_id,
            repository_id: r.repository_id,
            project_scope: r.project_scope,
        }
    }
    pub fn sent(&self) -> IssueCreationIntentRecord {
        let repository = self.repository();
        let copy = copy();
        IssueCreationIntentRecord {
            intent_id: "intent-1".into(),
            repository: repository.clone(),
            state: IssueCreationIntentState::Sent,
            approved: Some(IssueCreationApprovedCopy {
                approval: IssueCreationApproval {
                    repository,
                    intent_id: "intent-1".into(),
                    shared_copy_hash: IssueFieldHash::of_fields(&copy.title, &copy.body),
                    policy_version: "policy-1".into(),
                    template_version: None,
                },
                shared_copy: copy,
            }),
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
        let _ = fs::remove_dir_all(&self.0);
    }
}

pub fn copy() -> IssueSharedCopy {
    IssueSharedCopy {
        title: "Synthetic issue".into(),
        body: "Details: [private value removed]".into(),
    }
}

/// 디스크의 기록을 제품의 검사를 거쳐 읽는다.
/// 루트의 시험만 쓴다. 이 crate 만 시험할 때 쓰지 않는 코드가 되지 않게 feature 로만 연다.
#[cfg(feature = "test-support")]
pub fn stored_records(runtime: &std::path::Path) -> Vec<IssueCreationIntentRecord> {
    super::read_validated_records(runtime).unwrap()
}
