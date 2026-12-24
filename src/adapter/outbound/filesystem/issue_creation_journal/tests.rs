use super::IssueCreationJournalAdapter;
use super::test_support::*;
use crate::application::port::outbound::issue_creation_journal_port::IssueCreationJournalPort;
use crate::domain::issue_creation::IssueRepositoryReference;
use crate::domain::issue_work::IssueProvider;
use anyhow::Result;
use std::fs;
use std::os::unix::fs::symlink;
use std::path::Path;

mod workspace_identity {
    use std::sync::Arc;

    use super::*;
    use crate::adapter::outbound::db::SqlitePlanningAuthorityAdapter;
    use crate::application::port::inbound::issue_draft_port::IssueCreationTarget;
    use crate::application::port::outbound::evidence_vault_port::{
        EvidenceVaultStorePort, VaultPlaintext, VaultRecordLoadRequest, VaultRecordSaveRequest,
        VaultStoreError,
    };
    use crate::application::port::outbound::issue_create_port::{
        IssueCreatePort, IssueCreateRequest, IssueCreateResponse, IssueRepositoryResolveRequest,
    };
    use crate::application::port::outbound::issue_publish_intent_journal_port::IssuePublishIntentJournalPort;
    use crate::application::port::outbound::issue_snapshot_port::{
        IssueSnapshotPort, IssueSnapshotReadRequest, IssueSnapshotResolveRequest,
        IssueSnapshotResponse,
    };
    use crate::application::port::outbound::issue_update_port::{
        IssueUpdatePort, IssueUpdateRequest, IssueUpdateResponse,
    };
    use crate::application::service::issue_creation::IssueCreationService;
    use crate::application::service::issue_publish_journal::IssueJournaledPublishService;
    use crate::domain::issue_publish_intent::IssuePublishIntentRecord;

    struct RepositoryOnly;

    impl IssueCreatePort for RepositoryOnly {
        fn resolve_repository(
            &self,
            request: IssueRepositoryResolveRequest,
        ) -> Result<IssueRepositoryReference> {
            Ok(IssueRepositoryReference {
                provider: IssueProvider::GitHub,
                server_id: "github.com".to_string(),
                repository_id: "R_1".to_string(),
                project_scope: request.project_scope,
            })
        }
        fn create_issue(&self, _: IssueCreateRequest) -> Result<IssueCreateResponse> {
            panic!("opening a draft must never create an issue")
        }
    }

    impl IssueSnapshotPort for RepositoryOnly {
        fn resolve(&self, _: IssueSnapshotResolveRequest) -> Result<IssueSnapshotResponse> {
            panic!("opening a creation intent must not resolve an existing issue")
        }
        fn read(&self, _: IssueSnapshotReadRequest) -> Result<IssueSnapshotResponse> {
            panic!("opening a creation intent must not read an existing issue")
        }
    }

    impl IssueUpdatePort for RepositoryOnly {
        fn update_title_and_body(&self, _: IssueUpdateRequest) -> Result<IssueUpdateResponse> {
            panic!("opening a draft must never update an issue")
        }
    }

    impl EvidenceVaultStorePort for RepositoryOnly {
        fn begin_binding(
        &self,
        _request: VaultRecordLoadRequest,
        ) -> std::result::Result<Box<dyn crate::application::port::outbound::evidence_vault_port::VaultBindingTransaction + '_>, VaultStoreError>{
            unreachable!("this test does not use Vault binding transactions")
        }

        fn save(&self, _: VaultRecordSaveRequest) -> Result<(), VaultStoreError> {
            panic!("opening a draft must not write the Vault")
        }
        fn load(&self, _: VaultRecordLoadRequest) -> Result<VaultPlaintext, VaultStoreError> {
            panic!("opening a draft must not read the Vault")
        }
    }

    impl IssuePublishIntentJournalPort for RepositoryOnly {
        fn save(&self, _: &str, _: &IssuePublishIntentRecord) -> Result<()> {
            panic!("opening a draft must not write the publish journal")
        }
        fn load(&self, _: &str) -> Result<Vec<IssuePublishIntentRecord>> {
            panic!("opening a draft must not read the publish journal")
        }
    }

    fn service(fixture: &Fixture) -> (IssueCreationService, Arc<IssueCreationJournalAdapter>) {
        let runtime = fixture.runtime.clone();
        let journal = Arc::new(
            IssueCreationJournalAdapter::new(move |_| Ok(runtime.clone())).with_workspace_resolver(
                |cwd| {
                    SqlitePlanningAuthorityAdapter::resolve_primary_checkout_root(cwd)?
                        .and_then(|path| path.to_str().map(str::to_string))
                        .ok_or_else(|| anyhow::anyhow!("the repository has no primary checkout"))
                },
            ),
        );
        let ports = Arc::new(RepositoryOnly);
        let publisher = Arc::new(IssueJournaledPublishService::new(
            ports.clone(),
            ports.clone(),
            ports.clone(),
            ports.clone(),
        ));
        (
            IssueCreationService::new(
                ports.clone(),
                ports.clone(),
                journal.clone(),
                ports,
                publisher,
            ),
            journal,
        )
    }

    fn git(workspace: &Path, args: &[&str]) {
        let output = crate::test_utils::git_command()
            .current_dir(workspace)
            .args([
                "-c",
                "core.hooksPath=/dev/null",
                "-c",
                "commit.gpgsign=false",
                "-c",
                "user.name=Akra Scope Test",
                "-c",
                "user.email=scope@example.invalid",
            ])
            .args(args)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    #[test]
    fn linked_worktree_subdirectory_and_alias_reopen_one_durable_creation_intent() {
        let fixture = Fixture::new("kernel-project-scope");
        git(&fixture.workspace, &["init", "--quiet"]);
        git(
            &fixture.workspace,
            &["commit", "--allow-empty", "--quiet", "-m", "scope fixture"],
        );
        let linked = fixture.root.join("linked-worktree");
        git(
            &fixture.workspace,
            &[
                "worktree",
                "add",
                "--quiet",
                "--detach",
                linked.to_str().unwrap(),
                "HEAD",
            ],
        );
        let nested = linked.join("nested");
        fs::create_dir(&nested).unwrap();
        let alias = fixture.root.join("linked-alias");
        symlink(&linked, &alias).unwrap();
        let target = |path: &Path| IssueCreationTarget {
            cwd: path.to_str().unwrap().to_string(),
            owner: "sample".to_string(),
            repository: "widgets".to_string(),
        };
        let (first, journal) = service(&fixture);
        let opened = first.open(&target(&fixture.workspace)).unwrap();
        for workspace in [&linked, &nested, &alias] {
            assert_eq!(first.open(&target(workspace)).unwrap(), opened);
        }
        let (restarted, _) = service(&fixture);
        assert_eq!(restarted.open(&target(&alias)).unwrap(), opened);
        assert_eq!(
            opened.repository.project_scope.workspace_dir,
            fixture.workspace.to_str().unwrap()
        );
        assert_eq!(
            journal
                .begin(alias.to_str().unwrap())
                .unwrap()
                .records()
                .unwrap(),
            vec![opened],
        );
    }
}
