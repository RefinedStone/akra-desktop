use super::*;
use crate::adapter::outbound::vault_key_store::FakeVaultKeyStoreAdapter;
use crate::application::port::outbound::evidence_vault_port::VaultKey;
use crate::application::port::outbound::vault_key_store_port::VaultKeyStoreError;
use crate::domain::issue_work::{IssueProjectScope, IssueProvider, IssueReference};
use serde::Serialize;
use std::sync::Arc;

const KEY: &[u8] = b"0123456789abcdef0123456789abcdef";

fn issue(issue_id: &str) -> IssueReference {
    IssueReference {
        provider: IssueProvider::GitHub,
        server_id: "github.com".to_string(),
        repository_id: "R_1".to_string(),
        issue_id: issue_id.to_string(),
        project_scope: IssueProjectScope {
            workspace_dir: "/work/project".to_string(),
        },
    }
}

fn service_with_key() -> (Arc<FakeVaultKeyStoreAdapter>, EvidenceVaultUnlockService) {
    let store = Arc::new(FakeVaultKeyStoreAdapter::with_key(VaultKey::new(
        KEY.to_vec(),
    )));
    let service = EvidenceVaultUnlockService::new(store.clone());
    (store, service)
}

fn confirm(
    service: &EvidenceVaultUnlockService,
    session: &VaultViewingSessionId,
    issue_id: &str,
) -> VaultUnlockOutcome {
    service.unlock(VaultUnlockRequest {
        issue: issue(issue_id),
        session: session.clone(),
        decision: VaultUserDecision::Confirmed,
    })
}

fn grant(outcome: VaultUnlockOutcome) -> VaultUnlockGrant {
    match outcome {
        VaultUnlockOutcome::Unlocked(grant) => grant,
        VaultUnlockOutcome::SharedCopyOnly(reason) => panic!("not unlocked: {reason:?}"),
    }
}

fn shared_copy_only(reason: VaultSharedCopyReason) -> VaultUnlockOutcome {
    VaultUnlockOutcome::SharedCopyOnly(reason)
}

#[test]
fn confirmed_unlock_gives_a_grant_bound_to_the_issue_and_session() {
    let (_store, service) = service_with_key();
    let session = service.begin_session();

    let grant = grant(confirm(&service, &session, "I_1"));
    let access = service.access(&grant).expect("the grant is live");

    assert_eq!(grant.issue(), &issue("I_1"));
    assert_eq!(grant.session(), &session);
    assert_eq!(access.confirmation.issue(), &issue("I_1"));
    assert_eq!(access.key.key.expose(), KEY);
    assert!(access.key.key_id.starts_with("device-"));
}

#[test]
fn a_grant_does_not_open_another_issue_or_another_session() {
    let (_store, service) = service_with_key();
    let session = service.begin_session();
    let other_session = service.begin_session();
    grant(confirm(&service, &session, "I_1"));

    let other_issue = VaultUnlockGrant::unlisted_in_test(issue("I_2"), session.clone());
    let moved_session = VaultUnlockGrant::unlisted_in_test(issue("I_1"), other_session);

    assert_eq!(
        service.access(&other_issue).unwrap_err(),
        VaultSharedCopyReason::SessionExpired
    );
    assert_eq!(
        service.access(&moved_session).unwrap_err(),
        VaultSharedCopyReason::SessionExpired
    );
}

#[test]
fn a_grant_expires_when_its_session_ends() {
    let (_store, service) = service_with_key();
    let session = service.begin_session();
    let grant = grant(confirm(&service, &session, "I_1"));

    service.end_session(&session);

    assert_eq!(
        service.access(&grant).unwrap_err(),
        VaultSharedCopyReason::SessionExpired
    );
    assert_eq!(
        confirm(&service, &session, "I_1"),
        shared_copy_only(VaultSharedCopyReason::SessionExpired)
    );
}

#[test]
fn a_cancelled_confirmation_does_not_reach_the_key_store() {
    let (store, service) = service_with_key();
    let session = service.begin_session();

    let outcome = service.unlock(VaultUnlockRequest {
        issue: issue("I_1"),
        session,
        decision: VaultUserDecision::Cancelled,
    });

    assert_eq!(
        outcome,
        shared_copy_only(VaultSharedCopyReason::AuthenticationCancelled)
    );
    assert_eq!(store.load_count(), 0);
    assert_eq!(store.initialization_count(), 0);
    assert_eq!(store.stored_key(), Some(VaultKey::new(KEY.to_vec())));
}

#[test]
fn each_key_store_failure_gives_its_own_shared_copy_reason() {
    let cases = [
        (
            VaultKeyStoreError::Unsupported,
            VaultSharedCopyReason::KeyStoreUnsupported,
        ),
        (
            VaultKeyStoreError::AuthenticationCancelled,
            VaultSharedCopyReason::AuthenticationCancelled,
        ),
        (
            VaultKeyStoreError::Unavailable("locked".to_string()),
            VaultSharedCopyReason::KeyStoreUnavailable,
        ),
    ];
    for (failure, reason) in cases {
        let (store, service) = service_with_key();
        let session = service.begin_session();
        store.fail_with(Some(failure));

        assert_eq!(
            confirm(&service, &session, "I_1"),
            shared_copy_only(reason.clone())
        );
        assert_eq!(service.sealing_key().unwrap_err(), reason);
        // 실패는 저장된 키를 바꾸지 않는다.
        assert_eq!(store.stored_key(), Some(VaultKey::new(KEY.to_vec())));
    }
}

#[test]
fn a_lost_key_gives_key_lost_and_revokes_live_grants() {
    let (store, service) = service_with_key();
    let session = service.begin_session();
    let grant = grant(confirm(&service, &session, "I_1"));

    store.lose_key();

    assert_eq!(
        service.access(&grant).unwrap_err(),
        VaultSharedCopyReason::KeyLost
    );
    assert_eq!(
        confirm(&service, &session, "I_2"),
        shared_copy_only(VaultSharedCopyReason::KeyLost)
    );
    // 잠금 해제는 새 키를 만들지 않는다.
    assert_eq!(store.stored_key(), None);
}

#[test]
fn sealing_key_creates_one_device_key_and_reuses_it() {
    let store = Arc::new(FakeVaultKeyStoreAdapter::new());
    let service = EvidenceVaultUnlockService::new(store.clone());

    let first = service.sealing_key().expect("the key store works");
    let second = service.sealing_key().expect("the key store works");

    assert_eq!(first.key.expose().len(), 32);
    assert_eq!(first, second);
    assert_eq!(store.stored_key(), Some(first.key.clone()));
}

#[test]
fn a_key_made_after_a_loss_has_a_different_key_id() {
    let store = Arc::new(FakeVaultKeyStoreAdapter::new());
    let service = EvidenceVaultUnlockService::new(store.clone());
    let before = service.sealing_key().expect("the key store works");

    store.lose_key();
    let after = service.sealing_key().expect("the key store works");

    assert_ne!(before.key_id, after.key_id);
}

// 권한과 접근 값은 직렬화할 수 없다: Kernel 이벤트와 Gateway 응답에 넣을 수 없다.
trait NotSerialize<Marker> {
    fn proven() {}
}
impl<T: ?Sized> NotSerialize<()> for T {}
struct IsSerialize;
impl<T: ?Sized + Serialize> NotSerialize<IsSerialize> for T {}

#[test]
fn unlock_types_are_not_serializable_and_hide_the_key() {
    <VaultUnlockGrant as NotSerialize<_>>::proven();
    <VaultUnlockedAccess as NotSerialize<_>>::proven();
    <VaultViewingSessionId as NotSerialize<_>>::proven();

    let (_store, service) = service_with_key();
    let session = service.begin_session();
    let access = service
        .access(&grant(confirm(&service, &session, "I_1")))
        .expect("the grant is live");

    assert!(!format!("{access:?}").contains("0123456789abcdef"));
}
