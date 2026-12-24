use super::*;
use crate::adapter::outbound::vault_key_store::FakeVaultKeyStoreAdapter;
use crate::application::port::outbound::evidence_vault_port::{
    EvidenceVaultRestorePort, EvidenceVaultStorePort, VaultBindingTransaction, VaultKey,
    VaultPlaintext, VaultRecordBinding, VaultRecordField, VaultRecordLoadRequest,
    VaultRecordSaveRequest, VaultRecordScope, VaultRestoreRequest, VaultRestoreResponse,
    VaultStoreError,
};
use crate::application::port::outbound::issue_snapshot_port::{
    IssueRawFields, IssueSnapshotPort, IssueSnapshotReadRequest, IssueSnapshotResolveRequest,
    IssueSnapshotResponse,
};
use crate::application::port::vault_unlock_grant::VaultUnlockGrant;
use crate::application::service::evidence_vault_unlock::{
    EvidenceVaultUnlockService, VaultSharedCopyReason, VaultUnlockOutcome, VaultUnlockRequest,
    VaultUserDecision, VaultViewingSessionId,
};
use crate::application::service::issue_masking::{IssueSensitiveSpan, mask_issue_text};
use crate::domain::issue_masking::IssueTextField;
use crate::domain::issue_policy::{IssueDisclosurePolicy, IssueSensitiveSpanAction};
use crate::domain::issue_publish_intent::{
    IssuePublishVaultField, confirmed_version_matches_hash, confirmed_version_name,
};
use crate::domain::issue_work::{
    IssueComparisonBasis, IssueFieldHash, IssueProjectScope, IssueProvider, IssueReference,
    IssueSharedCopy,
};
use anyhow::Result;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
mod binding_transactions;
mod native_commit_gate;

// 시험용으로 만든 값이다. 실제 사람이나 경로가 아니다.
const TITLE: &str = "alice 의 빌드 실패";
const BODY: &str = "alice 가 /home/alice/app 에서 실행했다.\r\n로그는 아래에 있다.";
const MASKED_TITLE: &str = "[[akra-mask:1]] 의 빌드 실패";
const MASKED_BODY: &str =
    "[[akra-mask:2]] 가 [[akra-mask:3]] 에서 실행했다.\r\n로그는 아래에 있다.";

type ReadHook = Box<dyn Fn() + Send>;

#[derive(Default)]
struct FakeRemote {
    issues: Mutex<HashMap<IssueReference, IssueSharedCopy>>,
    fail_reads: Mutex<bool>,
    /// 읽는 도중에 일어나는 일이다 (예: 세션 종료).
    during_read: Mutex<Option<ReadHook>>,
}

impl IssueSnapshotPort for FakeRemote {
    fn resolve(&self, _: IssueSnapshotResolveRequest) -> Result<IssueSnapshotResponse> {
        anyhow::bail!("the restore path does not resolve locators")
    }

    fn read(&self, request: IssueSnapshotReadRequest) -> Result<IssueSnapshotResponse> {
        if let Some(hook) = self.during_read.lock().unwrap().as_ref() {
            hook();
        }
        if *self.fail_reads.lock().unwrap() {
            anyhow::bail!("the provider is unreachable")
        }
        let issues = self.issues.lock().unwrap();
        let copy = issues
            .get(&request.issue)
            .ok_or_else(|| anyhow::anyhow!("unknown issue"))?;
        let raw_fields = IssueRawFields::new(copy.title.clone(), copy.body.clone());
        Ok(IssueSnapshotResponse {
            issue: request.issue,
            comparison_basis: IssueComparisonBasis {
                field_hash: raw_fields.field_hash(),
                provider_updated_at: "2026-11-20T00:00:00Z".to_string(),
            },
            raw_fields,
        })
    }
}

#[derive(Default)]
struct FakeVault {
    records: Mutex<HashMap<VaultRecordScope, VaultPlaintext>>,
    /// 이 수만큼 저장한 뒤의 저장은 실패한다.
    saves_left: Mutex<Option<usize>>,
    writes: Mutex<usize>,
    fail_after_pointer: Mutex<bool>,
    after_current_load: Mutex<Option<ReadHook>>,
}

impl EvidenceVaultStorePort for FakeVault {
    fn begin_binding(
        &self,
        request: VaultRecordLoadRequest,
    ) -> Result<Box<dyn VaultBindingTransaction + '_>, VaultStoreError> {
        use crate::test_utils::vault_binding::{TestBindingHooks, begin_test_binding};
        let transaction = begin_test_binding(
            self.records.lock().unwrap(),
            request,
            TestBindingHooks {
                before_write: Some(Box::new(|_| {
                    *self.writes.lock().unwrap() += 1;
                    if let Some(left) = self.saves_left.lock().unwrap().as_mut() {
                        if *left == 0 {
                            return Err(VaultStoreError::Storage("the disk is full".to_string()));
                        }
                        *left -= 1;
                    }
                    Ok(())
                })),
                after_pointer: Some(Box::new(|| {
                    if std::mem::take(&mut *self.fail_after_pointer.lock().unwrap()) {
                        Err(VaultStoreError::WriteOutcomeUnknown)
                    } else {
                        Ok(())
                    }
                })),
            },
        )?;
        if let Some(hook) = self.after_current_load.lock().unwrap().take() {
            hook();
        }
        Ok(transaction)
    }

    fn save(&self, request: VaultRecordSaveRequest) -> Result<(), VaultStoreError> {
        if let Some(left) = self.saves_left.lock().unwrap().as_mut() {
            if *left == 0 {
                return Err(VaultStoreError::Storage("the disk is full".to_string()));
            }
            *left -= 1;
        }
        self.records
            .lock()
            .unwrap()
            .insert(request.scope, request.plaintext);
        Ok(())
    }

    fn load(&self, request: VaultRecordLoadRequest) -> Result<VaultPlaintext, VaultStoreError> {
        let result = self
            .records
            .lock()
            .unwrap()
            .get(&request.scope)
            .cloned()
            .ok_or(VaultStoreError::RecordNotFound);
        if request.scope.binding == VaultRecordBinding::CurrentVersion {
            let hook = self.after_current_load.lock().unwrap().take();
            if let Some(hook) = hook {
                hook();
            }
        }
        result
    }
}

struct Fixture {
    remote: Arc<FakeRemote>,
    vault: Arc<FakeVault>,
    unlock: Arc<EvidenceVaultUnlockService>,
    service: EvidenceVaultRestoreService,
    session: VaultViewingSessionId,
}

impl Fixture {
    /// `issue()` 에 `TITLE` / `BODY` 를 가려 게시했고, 그 판에 연결을 확정했다.
    fn published() -> Self {
        let remote = Arc::new(FakeRemote::default());
        let vault = Arc::new(FakeVault::default());
        let unlock = Arc::new(EvidenceVaultUnlockService::new(Arc::new(
            FakeVaultKeyStoreAdapter::with_key(VaultKey::new(vec![7; 32])),
        )));
        let fixture = Self {
            service: EvidenceVaultRestoreService::new(
                remote.clone(),
                vault.clone(),
                unlock.clone(),
            ),
            session: unlock.begin_session(),
            remote,
            vault,
            unlock,
        };

        let outcome = mask_issue_text(
            TITLE,
            BODY,
            &[
                sensitive(IssueTextField::Title, TITLE, "alice"),
                sensitive(IssueTextField::Body, BODY, "alice"),
                sensitive(IssueTextField::Body, BODY, "/home/alice/app"),
            ],
            &IssueDisclosurePolicy::builtin(),
        )
        .unwrap();
        assert_eq!(outcome.shared_copy, copy(MASKED_TITLE, MASKED_BODY));
        let version = version_of(MASKED_TITLE, MASKED_BODY);
        for restorable in restorable_fields(&outcome.masked_spans) {
            let field = match restorable.field {
                IssuePublishVaultField::Title => VaultRecordField::Title,
                IssuePublishVaultField::Body => VaultRecordField::Body,
            };
            fixture.put(
                VaultRecordScope {
                    issue: issue(),
                    field,
                    binding: VaultRecordBinding::ConfirmedVersion(version.clone()),
                },
                restorable.plaintext,
            );
        }
        fixture.put(
            VaultRecordScope::current_version(issue()),
            VaultPlaintext::new(version),
        );
        fixture.publish(&issue(), MASKED_TITLE, MASKED_BODY);
        fixture
    }

    fn put(&self, scope: VaultRecordScope, plaintext: VaultPlaintext) {
        self.vault.records.lock().unwrap().insert(scope, plaintext);
    }

    /// 원격의 글을 바꾼다. 다른 사람의 편집과 같다.
    fn publish(&self, issue: &IssueReference, title: &str, body: &str) {
        self.remote
            .issues
            .lock()
            .unwrap()
            .insert(issue.clone(), copy(title, body));
    }

    fn grant(&self, issue: &IssueReference) -> VaultUnlockGrant {
        match self.unlock.unlock(VaultUnlockRequest {
            issue: issue.clone(),
            session: self.session.clone(),
            decision: VaultUserDecision::Confirmed,
        }) {
            VaultUnlockOutcome::Unlocked(grant) => grant,
            VaultUnlockOutcome::SharedCopyOnly(reason) => panic!("not unlocked: {reason:?}"),
        }
    }

    fn restore(&self) -> Result<VaultRestoreResponse, VaultRestoreHold> {
        self.service.restore_for_grant(&self.grant(&issue()))
    }

    fn bound_version(&self) -> String {
        self.vault.records.lock().unwrap()[&VaultRecordScope::current_version(issue())]
            .expose()
            .to_string()
    }
}

fn issue() -> IssueReference {
    IssueReference {
        provider: IssueProvider::GitHub,
        server_id: "github.com".to_string(),
        repository_id: "R_1".to_string(),
        issue_id: "I_1".to_string(),
        project_scope: IssueProjectScope {
            workspace_dir: "/work/project".to_string(),
        },
    }
}

fn copy(title: &str, body: &str) -> IssueSharedCopy {
    IssueSharedCopy {
        title: title.to_string(),
        body: body.to_string(),
    }
}

fn version_of(title: &str, body: &str) -> String {
    confirmed_version_name(&IssueFieldHash::of_fields(title, body))
}

fn sensitive(field: IssueTextField, text: &str, needle: &str) -> IssueSensitiveSpan {
    let start = text.find(needle).unwrap();
    IssueSensitiveSpan {
        field,
        range: start..start + needle.len(),
        class: None,
        user_decision: Some(IssueSensitiveSpanAction::RestorableMask),
    }
}

fn place(field: VaultRecordField, text: &str, marker: &str) -> VaultMarkerPlace {
    VaultMarkerPlace {
        field,
        position: text.find(marker).unwrap(),
    }
}

fn mapping(field: VaultRecordField, text: &str, marker: &str) -> VaultApprovedMapping {
    VaultApprovedMapping {
        marker: marker.to_string(),
        place: place(field, text, marker),
    }
}

#[test]
fn a_matching_published_copy_restores_every_marker_of_both_fields() {
    let fixture = Fixture::published();

    let restored = fixture.restore().unwrap();

    assert_eq!(restored.title.expose(), TITLE);
    assert_eq!(restored.body.expose(), BODY);
    assert!(!format!("{restored:?}").contains("alice"));
}

#[test]
fn a_copy_under_another_project_server_repository_or_issue_is_not_bound() {
    let fixture = Fixture::published();
    let mut other_project = issue();
    other_project.project_scope.workspace_dir = "/work/other".to_string();
    let others = [
        other_project,
        IssueReference {
            server_id: "github.example".to_string(),
            ..issue()
        },
        IssueReference {
            repository_id: "R_2".to_string(),
            ..issue()
        },
        IssueReference {
            issue_id: "I_2".to_string(),
            ..issue()
        },
    ];
    for other in others {
        // 같은 글을 다른 대상에 복사했다. 표식은 같지만 연결은 없다.
        fixture.publish(&other, MASKED_TITLE, MASKED_BODY);
        let grant = fixture.grant(&other);

        assert_eq!(
            fixture.service.restore_for_grant(&grant),
            Err(VaultRestoreHold::NotBound),
            "{other:?}"
        );
        // 다른 이슈는 재연결의 대상이 아니다.
        assert_eq!(
            fixture.service.review_reconnect(&grant),
            Err(VaultRestoreHold::NotBound)
        );
        let original_grant = fixture.grant(&issue());
        let review = fixture.service.review_reconnect(&original_grant).unwrap();
        let approval = VaultReconnectApproval::from_review(
            &review,
            vec![mapping(
                VaultRecordField::Title,
                MASKED_TITLE,
                "[[akra-mask:1]]",
            )],
        )
        .unwrap();
        assert_eq!(
            fixture.service.reconnect(&grant, &approval),
            Err(VaultRestoreHold::NotBound)
        );
    }
    assert_eq!(fixture.vault.records.lock().unwrap().len(), 3);
}

#[test]
fn each_external_change_holds_the_restore_with_its_own_cause() {
    use VaultRestoreHold::*;
    let cases = [
        // 본문 한 글자.
        (
            MASKED_TITLE,
            MASKED_BODY.replace("아래", "위"),
            PublishedCopyChanged,
        ),
        // 줄 끝만 바뀌었다.
        (
            MASKED_TITLE,
            MASKED_BODY.replace("\r\n", "\n"),
            PublishedCopyChanged,
        ),
        (
            MASKED_TITLE,
            format!("{MASKED_BODY} [[akra-mask:2]]"),
            MarkerDuplicated,
        ),
        // 본문의 표식을 제목에도 복사했다.
        (
            "[[akra-mask:1]] [[akra-mask:3]]",
            MASKED_BODY.to_string(),
            MarkerDuplicated,
        ),
        (
            MASKED_TITLE,
            "[[akra-mask:3]] 가 [[akra-mask:2]] 에서 실행했다.".to_string(),
            MarkerMoved,
        ),
        (
            MASKED_TITLE,
            MASKED_BODY.replace("[[akra-mask:3]]", "어딘가"),
            MarkerMissing,
        ),
    ];
    for (title, body, cause) in cases {
        let fixture = Fixture::published();
        fixture.publish(&issue(), title, &body);

        assert_eq!(fixture.restore(), Err(cause), "{title} / {body}");
    }
}

#[test]
fn a_failed_latest_read_holds_the_restore_even_after_an_earlier_success() {
    let fixture = Fixture::published();
    fixture.restore().unwrap();

    *fixture.remote.fail_reads.lock().unwrap() = true;

    assert_eq!(fixture.restore(), Err(VaultRestoreHold::LatestReadFailed));
}

#[test]
fn a_stored_position_without_the_marker_holds_the_restore() {
    let fixture = Fixture::published();
    let moved = seal_field_spans(&[VaultRestorableSpan {
        field: VaultRecordField::Title,
        marker: "[[akra-mask:1]]".to_string(),
        position: 1,
        plaintext: VaultPlaintext::new("alice".to_string()),
    }]);
    fixture.put(
        VaultRecordScope {
            issue: issue(),
            field: VaultRecordField::Title,
            binding: VaultRecordBinding::ConfirmedVersion(fixture.bound_version()),
        },
        moved,
    );

    assert_eq!(fixture.restore(), Err(VaultRestoreHold::MarkerMoved));
}

#[test]
fn a_restore_needs_a_grant_that_is_still_live_when_the_value_is_ready() {
    let fixture = Fixture::published();
    let grant = fixture.grant(&issue());
    let (unlock, session) = (fixture.unlock.clone(), fixture.session.clone());
    // 원격을 읽는 동안 사용자가 화면을 닫았다.
    *fixture.remote.during_read.lock().unwrap() =
        Some(Box::new(move || unlock.end_session(&session)));

    let locked = VaultRestoreHold::Locked(VaultSharedCopyReason::SessionExpired);
    assert_eq!(
        fixture.service.restore_for_grant(&grant),
        Err(locked.clone())
    );
    assert_eq!(
        fixture.service.restore_for_grant(&grant),
        Err(locked.clone())
    );
    assert_eq!(fixture.service.review_reconnect(&grant), Err(locked));
}

#[test]
fn the_restore_port_gives_the_same_result_and_reports_a_hold_as_an_error() {
    let fixture = Fixture::published();
    let request = || {
        let access = fixture.unlock.access(&fixture.grant(&issue())).unwrap();
        VaultRestoreRequest {
            confirmation: access.confirmation,
            key: access.key,
        }
    };
    let port: &dyn EvidenceVaultRestorePort = &fixture.service;

    assert_eq!(port.restore(request()).unwrap().body.expose(), BODY);

    fixture.publish(&issue(), MASKED_TITLE, "다른 글");
    let error = port.restore(request()).unwrap_err();
    assert_eq!(
        error.downcast_ref::<VaultRestoreHold>(),
        Some(&VaultRestoreHold::MarkerMissing)
    );
}

#[test]
fn the_restore_port_rejects_saved_requests_after_session_end() {
    for end_during_read in [false, true] {
        let fixture = Fixture::published();
        let access = fixture.unlock.access(&fixture.grant(&issue())).unwrap();
        let request = VaultRestoreRequest {
            confirmation: access.confirmation,
            key: access.key,
        };
        if end_during_read {
            let (unlock, session) = (fixture.unlock.clone(), fixture.session.clone());
            *fixture.remote.during_read.lock().unwrap() =
                Some(Box::new(move || unlock.end_session(&session)));
        } else {
            fixture.unlock.end_session(&fixture.session);
        }
        let port: &dyn EvidenceVaultRestorePort = &fixture.service;
        let error = port.restore(request).unwrap_err();
        assert_eq!(
            error.downcast_ref::<VaultRestoreHold>(),
            Some(&VaultRestoreHold::Locked(
                VaultSharedCopyReason::SessionExpired
            ))
        );
    }
}

#[test]
fn concurrent_reconnects_do_not_interleave_their_record_transactions() {
    use std::sync::mpsc;
    use std::time::Duration;
    let fixture = Arc::new(Fixture::published());
    let edited = format!("changed: {MASKED_BODY}");
    fixture.publish(&issue(), MASKED_TITLE, &edited);
    let first_grant = fixture.grant(&issue());
    let second_grant = fixture.grant(&issue());
    let review = fixture.service.review_reconnect(&first_grant).unwrap();
    let first_approval = VaultReconnectApproval::from_review(
        &review,
        vec![mapping(
            VaultRecordField::Title,
            MASKED_TITLE,
            "[[akra-mask:1]]",
        )],
    )
    .unwrap();
    let second_approval = VaultReconnectApproval::from_review(
        &review,
        vec![mapping(VaultRecordField::Body, &edited, "[[akra-mask:2]]")],
    )
    .unwrap();
    let (entered_tx, entered_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    *fixture.vault.after_current_load.lock().unwrap() = Some(Box::new(move || {
        entered_tx.send(()).unwrap();
        release_rx.recv_timeout(Duration::from_secs(5)).unwrap();
    }));
    let first_fixture = fixture.clone();
    let first = std::thread::spawn(move || {
        first_fixture
            .service
            .reconnect(&first_grant, &first_approval)
    });
    entered_rx.recv_timeout(Duration::from_secs(5)).unwrap();
    let (started_tx, started_rx) = mpsc::channel();
    let (finished_tx, finished_rx) = mpsc::channel();
    let second_fixture = fixture.clone();
    let second = std::thread::spawn(move || {
        started_tx.send(()).unwrap();
        let result = second_fixture
            .service
            .reconnect(&second_grant, &second_approval);
        finished_tx.send(()).unwrap();
        result
    });
    started_rx.recv_timeout(Duration::from_secs(5)).unwrap();
    let waited_for_first = matches!(
        finished_rx.recv_timeout(Duration::from_millis(50)),
        Err(mpsc::RecvTimeoutError::Timeout)
    );
    release_tx.send(()).unwrap();
    first.join().unwrap().unwrap();
    assert_eq!(
        second.join().unwrap(),
        Err(VaultRestoreHold::ChangedDuringReview)
    );
    assert!(
        waited_for_first,
        "a second reconnect committed while the first was paused"
    );
    let restored = fixture.restore().unwrap();
    assert_eq!(restored.title.expose(), TITLE);
    assert_eq!(restored.body.expose(), edited);
}

#[test]
fn a_reconnect_rejects_different_mappings_from_the_same_review() {
    let fixture = Fixture::published();
    let grant = fixture.grant(&issue());
    let edited_body = format!("changed: {MASKED_BODY}");
    fixture.publish(&issue(), MASKED_TITLE, &edited_body);
    let review = fixture.service.review_reconnect(&grant).unwrap();
    let first_approval = VaultReconnectApproval::from_review(
        &review,
        vec![mapping(
            VaultRecordField::Title,
            MASKED_TITLE,
            "[[akra-mask:1]]",
        )],
    )
    .unwrap();
    let conflicting_approval = VaultReconnectApproval::from_review(
        &review,
        vec![mapping(
            VaultRecordField::Body,
            &edited_body,
            "[[akra-mask:2]]",
        )],
    )
    .unwrap();

    fixture.service.reconnect(&grant, &first_approval).unwrap();
    let committed_records = fixture.vault.records.lock().unwrap().clone();
    let committed_writes = *fixture.vault.writes.lock().unwrap();
    let restored = fixture.restore().unwrap();
    assert_eq!(restored.title.expose(), TITLE);
    assert_eq!(restored.body.expose(), edited_body);

    // 같은 승인 재시도는 성공해도 레코드를 다시 쓰지 않는다.
    fixture.service.reconnect(&grant, &first_approval).unwrap();
    assert_eq!(*fixture.vault.records.lock().unwrap(), committed_records);

    // 같은 공유본 해시라도 다른 선택은 앞서 확정된 승인의 재시도가 아니다.
    let conflict = fixture.service.reconnect(&grant, &conflicting_approval);
    assert_eq!(*fixture.vault.records.lock().unwrap(), committed_records);
    assert_eq!(fixture.restore().unwrap(), restored);
    assert_eq!(conflict, Err(VaultRestoreHold::ChangedDuringReview));
    assert_eq!(*fixture.vault.writes.lock().unwrap(), committed_writes);
}

#[test]
fn a_reconnect_commits_only_the_approved_mapping_to_the_current_version() {
    let fixture = Fixture::published();
    let grant = fixture.grant(&issue());
    // 다른 사람이 본문을 고쳤고 표식 하나를 한 번 더 붙였다.
    let edited_body = "고친 글: [[akra-mask:2]] 가 [[akra-mask:3]] 에서 실행했다. [[akra-mask:3]]";
    fixture.publish(&issue(), MASKED_TITLE, edited_body);
    assert_eq!(fixture.restore(), Err(VaultRestoreHold::MarkerDuplicated));

    let review = fixture.service.review_reconnect(&grant).unwrap();
    assert_eq!(
        review.reviewed_hash,
        IssueFieldHash::of_fields(MASKED_TITLE, edited_body)
    );
    let path_marker = &review.markers[2];
    assert_eq!(path_marker.marker, "[[akra-mask:3]]");
    assert_eq!(
        path_marker.previous,
        place(VaultRecordField::Body, MASKED_BODY, "[[akra-mask:3]]")
    );
    assert_eq!(path_marker.candidates.len(), 2);
    assert!(
        review
            .context(&path_marker.candidates[0])
            .contains("가 [[akra-mask:3]] 에서")
    );
    assert!(!format!("{review:?}").contains("고친 글"));

    // 사용자는 제목의 표식과 본문의 첫 경로 표식만 승인했다.
    let approval = VaultReconnectApproval::from_review(
        &review,
        vec![
            mapping(VaultRecordField::Title, MASKED_TITLE, "[[akra-mask:1]]"),
            VaultApprovedMapping {
                marker: "[[akra-mask:3]]".to_string(),
                place: path_marker.candidates[0].clone(),
            },
        ],
    )
    .unwrap();
    fixture.service.reconnect(&grant, &approval).unwrap();

    assert!(confirmed_version_matches_hash(
        &fixture.bound_version(),
        &review.reviewed_hash
    ));
    let restored = fixture.restore().unwrap();
    assert_eq!(restored.title.expose(), TITLE);
    assert_eq!(
        restored.body.expose(),
        "고친 글: [[akra-mask:2]] 가 /home/alice/app 에서 실행했다. [[akra-mask:3]]"
    );
    // 같은 승인을 다시 보내도 연결은 그대로이다.
    fixture.service.reconnect(&grant, &approval).unwrap();
    assert_eq!(fixture.restore().unwrap(), restored);
}

#[test]
fn a_reconnect_is_not_committed_when_the_copy_changes_again_or_the_mapping_is_wrong() {
    let fixture = Fixture::published();
    let grant = fixture.grant(&issue());
    let edited_body = format!("고친 글: {MASKED_BODY}");
    fixture.publish(&issue(), MASKED_TITLE, &edited_body);
    let review = fixture.service.review_reconnect(&grant).unwrap();
    let bound_before = fixture.bound_version();
    let approve = |mappings| VaultReconnectApproval::from_review(&review, mappings);
    let title_mapping = || mapping(VaultRecordField::Title, MASKED_TITLE, "[[akra-mask:1]]");

    let rejected = [
        // 이 이슈에 저장한 적이 없는 표식이다.
        vec![VaultApprovedMapping {
            marker: "[[akra-mask:9]]".to_string(),
            place: title_mapping().place,
        }],
        // 그 자리에 표식이 없다.
        vec![VaultApprovedMapping {
            marker: "[[akra-mask:2]]".to_string(),
            place: VaultMarkerPlace {
                field: VaultRecordField::Body,
                position: 0,
            },
        }],
        // 같은 표식을 두 번 승인했다.
        vec![title_mapping(), title_mapping()],
    ];
    for mappings in rejected {
        assert_eq!(approve(mappings), Err(VaultRestoreHold::MappingRejected));
    }

    // 저장이 `CurrentVersion` 전에 멈췄다.
    *fixture.vault.saves_left.lock().unwrap() = Some(2);
    assert!(matches!(
        fixture
            .service
            .reconnect(&grant, &approve(vec![title_mapping()]).unwrap()),
        Err(VaultRestoreHold::RecordUnavailable(_))
    ));
    *fixture.vault.saves_left.lock().unwrap() = None;
    assert_eq!(fixture.bound_version(), bound_before);
    assert_eq!(
        fixture.restore(),
        Err(VaultRestoreHold::PublishedCopyChanged)
    );

    // 검토하는 동안 다른 사람이 다시 고쳤다.
    fixture.publish(&issue(), MASKED_TITLE, &format!("{edited_body}!"));
    assert_eq!(
        fixture
            .service
            .reconnect(&grant, &approve(vec![title_mapping()]).unwrap()),
        Err(VaultRestoreHold::ChangedDuringReview)
    );
    assert_eq!(fixture.bound_version(), bound_before);

    // 원래 글로 돌아오면 이전 연결로 복원한다.
    fixture.publish(&issue(), MASKED_TITLE, MASKED_BODY);
    assert_eq!(fixture.restore().unwrap().body.expose(), BODY);
}
