use super::*;
use crate::adapter::outbound::db::SqlitePlanningAuthorityAdapter;
use crate::adapter::outbound::git::parallel_mode_runtime::GitParallelModeRuntimeAdapter;
use crate::adapter::outbound::github::automation::GithubAutomationAdapter;
use crate::application::service::parallel_mode::ParallelModeService;
use crate::composition::issue_work_execution::AkraIssueWorkExecutionAdapter;

fn planning_execution() -> Arc<AkraIssueWorkExecutionAdapter> {
    let authority = Arc::new(SqlitePlanningAuthorityAdapter::new());
    let parallel = ParallelModeService::new(
        authority.clone(),
        Arc::new(GithubAutomationAdapter::new()),
        Arc::new(GitParallelModeRuntimeAdapter::new()),
    );
    Arc::new(AkraIssueWorkExecutionAdapter::new(
        authority.clone(),
        authority,
        parallel,
    ))
}

#[test]
fn recovered_release_clears_only_its_issue_and_does_not_undo_a_newer_hold() {
    for newer_hold in [false, true] {
        let (fixture, execution) = (Fixture::new(), planning_execution());
        let workspace = &fixture.workspace;
        let issue = &fixture.issue;
        let work_order_id =
            crate::domain::issue_automation::coordinator::issue_work_order_id(issue);
        let mut other = issue.clone();
        other.issue_id = "I_other".to_owned();
        let binding = fixture
            .store
            .get_collection_projection(workspace)
            .unwrap()
            .unwrap()
            .binding
            .unwrap();
        let tracked = fixture.store.get_issue(workspace, issue).unwrap().unwrap();
        let other_tracked =
            TrackedIssue::discovered(other.clone(), &binding, tracked.snapshot().clone()).unwrap();
        fixture
            .store
            .insert_issue(workspace, &other_tracked)
            .unwrap();
        let hold = |target: &IssueReference, command_id: &str, epoch| {
            let request = IssueInterventionRequest {
                issue: target.clone(),
                command_id: command_id.into(),
                action: IssueInterventionAction::Hold,
            };
            fixture
                .store
                .begin_issue_intervention(workspace, &request)
                .unwrap();
            fixture
                .store
                .finish_issue_intervention(
                    workspace,
                    &IssueInterventionReceipt {
                        issue: target.clone(),
                        command_id: request.command_id,
                        action: request.action.label().into(),
                        work_order_id: Some(
                            crate::domain::issue_automation::coordinator::issue_work_order_id(
                                target,
                            ),
                        ),
                        authorization_epoch: epoch,
                        changed: true,
                        delivery: None,
                        handoff: None,
                    },
                )
                .unwrap();
        };
        let read = |target| fixture.store.get_issue(workspace, target).unwrap().unwrap();
        hold(issue, "initial-hold", 1);
        hold(&other, "unrelated-hold", 1);
        let previous_other = read(&other).revision();
        execution
            .apply_control(
                workspace,
                &work_order_id,
                "initial-hold",
                IssueWorkControlAction::Hold,
            )
            .unwrap();
        let observed_at = now();
        fixture.comment("release", TRUSTED, IssueCommentCommandKind::Release);
        let open_service = || {
            let runtime = fixture.root.join("runtime");
            let store = Arc::new(SqliteIssueAutomationStoreAdapter::new(move |_| {
                Ok(runtime.clone())
            }));
            IssueCommentCommandService::new(
                fixture.workspace.clone(),
                store.clone(),
                store,
                fixture.source.clone(),
                IssueAutomationPolicyService::new(fixture.policy.clone()),
                fixture.interventions.clone(),
            )
            .with_request_execution(planning_execution())
        };
        open_service()
            .poll(&IssueCollectionCancellation::new(), observed_at, &|_| {})
            .unwrap();
        let key = IssueCommentRequestKey {
            issue: issue.clone(),
            comment_id: "release".into(),
        };
        let (basis, _) = fixture.store.request_state(&key).unwrap().unwrap();
        let request = StoredIssueCommentRequest { key, basis };
        assert!(fixture.store.claim_request(&request).unwrap());
        let command_id = request.key.command_id().unwrap();
        let released = execution
            .apply_confirmed_control(
                workspace,
                &ConfirmedIssueControl {
                    work_order_id: &work_order_id,
                    command_id: &command_id,
                    action: IssueWorkControlAction::Release,
                    expected_epoch: 1,
                    authorize: &|| Ok(true),
                },
            )
            .unwrap()
            .unwrap();
        assert!(!released.held);
        assert!(read(issue).flags().held);
        if newer_hold {
            hold(issue, "newer-hold", 3);
            execution
                .apply_control(
                    workspace,
                    &work_order_id,
                    "newer-hold",
                    IssueWorkControlAction::Hold,
                )
                .unwrap();
        }
        let expected = execution.control(workspace, &work_order_id).unwrap();
        drop(execution);
        let before = fixture
            .store
            .get_collection_projection(workspace)
            .unwrap()
            .unwrap();
        open_service().recover_requests().unwrap();
        let revision = read(issue).revision();
        let after = fixture
            .store
            .get_collection_projection(workspace)
            .unwrap()
            .unwrap();
        assert_ne!(after, before);
        open_service().recover_requests().unwrap();
        assert_eq!(
            planning_execution()
                .control(workspace, &work_order_id)
                .unwrap(),
            expected
        );
        assert_eq!(read(issue).revision(), revision);
        assert_eq!(
            fixture.store.get_collection_projection(workspace).unwrap(),
            Some(after)
        );
        let receipt = fixture
            .store
            .get_issue_intervention(workspace, &command_id)
            .unwrap()
            .unwrap()
            .receipt
            .unwrap();
        assert_eq!(receipt.issue, *issue);
        assert_eq!(receipt.authorization_epoch, 2);
        assert_eq!(read(issue).flags().held, newer_hold);
        assert_eq!(
            fixture
                .store
                .issue_authorization_epoch(workspace, issue)
                .unwrap(),
            if newer_hold { 3 } else { 2 }
        );
        assert!(read(&other).flags().held);
        assert_eq!(read(&other).revision(), previous_other);
        assert_eq!(
            fixture
                .store
                .issue_authorization_epoch(workspace, &other)
                .unwrap(),
            1
        );
    }
}
