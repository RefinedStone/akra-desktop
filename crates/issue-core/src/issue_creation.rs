//! A new issue has a repository and a local intent before it has an issue ID (#2436).
//! Only the masked, approved shared copy is journaled. Raw draft text never belongs here.
use serde::{Deserialize, Serialize};

use crate::issue_publish_intent::IssuePublishVaultField;
use crate::issue_work::{
    IssueFieldHash, IssueLocator, IssueProjectScope, IssueProvider, IssueReference, IssueSharedCopy,
};

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IssueRepositoryReference {
    pub provider: IssueProvider,
    pub server_id: String,
    pub repository_id: String,
    pub project_scope: IssueProjectScope,
}

impl IssueRepositoryReference {
    pub fn contains(&self, issue: &IssueReference) -> bool {
        self.provider == issue.provider
            && self.server_id == issue.server_id
            && self.repository_id == issue.repository_id
            && self.project_scope == issue.project_scope
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IssueCreationApproval {
    pub repository: IssueRepositoryReference,
    pub intent_id: String,
    pub shared_copy_hash: IssueFieldHash,
    pub policy_version: String,
    pub template_version: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IssueCreationApprovedCopy {
    pub approval: IssueCreationApproval,
    pub shared_copy: IssueSharedCopy,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IssueCreationIntentState {
    Prepared,
    Held,
    Recorded,
    Sent,
    NeedsConfirmation,
    Confirmed,
    Abandoned,
}

impl IssueCreationIntentState {
    pub fn may_have_been_sent(self) -> bool {
        matches!(self, Self::Sent | Self::NeedsConfirmation | Self::Confirmed)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IssueCreatedLocation {
    pub issue: IssueReference,
    pub locator: IssueLocator,
    pub url: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IssueCreationIntentRecord {
    pub intent_id: String,
    pub repository: IssueRepositoryReference,
    pub state: IssueCreationIntentState,
    /// Immutable after the first approved request, including while Held.
    pub approved: Option<IssueCreationApprovedCopy>,
    pub pending_vault_fields: Vec<IssuePublishVaultField>,
    /// Stable candidate returned by creation, or explicitly selected by the user.
    pub created: Option<IssueCreatedLocation>,
    pub observed_hash: Option<IssueFieldHash>,
    pub write_response_mismatch: bool,
    pub restore_link_finalized: bool,
    pub shared_copy_only: bool,
    pub predecessor_intent_id: Option<String>,
}

impl IssueCreationIntentRecord {
    /// Kept separate from the random update intent namespace.
    pub fn adoption_intent_id(&self) -> String {
        format!("create:{}", self.intent_id)
    }

    /// The approved text matches its hash. A full journal drops the text of an old finished issue
    /// and keeps the hash.
    pub fn approved_text_is_intact(&self) -> bool {
        self.approved.as_ref().is_some_and(|approved| {
            let copy = &approved.shared_copy;
            IssueFieldHash::of_fields(&copy.title, &copy.body) == approved.approval.shared_copy_hash
                || (self.restore_link_finalized && copy.title.is_empty() && copy.body.is_empty())
        })
    }

    /// Starting again after an uncertain attempt needs the user's acknowledgement that both
    /// issues may exist. A later record that names this one is that acknowledgement.
    pub fn acknowledged_in(&self, records: &[Self]) -> bool {
        records
            .iter()
            .any(|later| later.predecessor_intent_id.as_deref() == Some(self.intent_id.as_str()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_states_after_the_send_may_have_created_an_issue() {
        use IssueCreationIntentState::*;
        for state in [Sent, NeedsConfirmation, Confirmed] {
            assert!(state.may_have_been_sent(), "{state:?}");
        }
        for state in [Prepared, Held, Recorded, Abandoned] {
            assert!(!state.may_have_been_sent(), "{state:?}");
        }
    }

    #[test]
    fn adoption_id_namespaces_the_current_intent_not_its_predecessor() {
        let mut record = IssueCreationIntentRecord {
            intent_id: "first".into(),
            repository: IssueRepositoryReference {
                provider: IssueProvider::GitHub,
                server_id: "github.com".into(),
                repository_id: "repository-1".into(),
                project_scope: IssueProjectScope {
                    workspace_dir: "/workspace/first".into(),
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
        };
        assert_eq!(record.adoption_intent_id(), "create:first");
        let first = record.clone();
        record.predecessor_intent_id = Some(record.intent_id.clone());
        record.intent_id = "next".into();
        assert_eq!(record.adoption_intent_id(), "create:next");
        // Only a later record that names the first attempt acknowledges it.
        assert!(!first.acknowledged_in(std::slice::from_ref(&first)));
        assert!(first.acknowledged_in(&[first.clone(), record.clone()]));
    }

    #[test]
    fn repository_membership_checks_each_identity_field() {
        let project_scope = IssueProjectScope {
            workspace_dir: "/workspace/first".into(),
        };
        let repository = IssueRepositoryReference {
            provider: IssueProvider::GitHub,
            server_id: "github.com".into(),
            repository_id: "repository-1".into(),
            project_scope: project_scope.clone(),
        };
        let issue = IssueReference {
            provider: IssueProvider::GitHub,
            server_id: "github.com".into(),
            repository_id: "repository-1".into(),
            issue_id: "issue-1".into(),
            project_scope,
        };
        assert!(repository.contains(&issue));
        assert!(repository.contains(&IssueReference {
            issue_id: "issue-2".into(),
            ..issue.clone()
        }));

        let mismatches = [
            (
                "provider",
                IssueReference {
                    provider: IssueProvider::Jira,
                    ..issue.clone()
                },
            ),
            (
                "server",
                IssueReference {
                    server_id: "git.example.test".into(),
                    ..issue.clone()
                },
            ),
            (
                "repository",
                IssueReference {
                    repository_id: "repository-2".into(),
                    ..issue.clone()
                },
            ),
            (
                "project scope",
                IssueReference {
                    project_scope: IssueProjectScope {
                        workspace_dir: "/workspace/second".into(),
                    },
                    ..issue
                },
            ),
        ];
        for (field, candidate) in mismatches {
            assert!(
                !repository.contains(&candidate),
                "accepted a different {field}"
            );
        }
    }
}
