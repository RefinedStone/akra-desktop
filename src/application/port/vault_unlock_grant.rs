/*
 * 원문 열람 권한의 장부와 확인 증거이다 (#2422). 증거(`VaultUserConfirmation`)와 권한(`VaultUnlockGrant`)의 필드는
 * 비공개이고 생성자가 없다. 이 장부만 살아 있는 권한을 검사한 뒤 만든다. 키 저장소와 잠금 해제 순서는
 * `EvidenceVaultUnlockService` 가 가진다.
 *
 * 이 파일의 타입은 `Serialize`, `Deserialize` 를 구현하지 않는다. Kernel 이벤트와 Gateway 응답에 넣지 않는다.
 */
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard};

use crate::domain::issue_work::IssueReference;

/// 다른 장부에 보관 요청을 넘겨도 세션 번호가 겹치지 않는다.
static NEXT_VIEWING_SESSION: AtomicU64 = AtomicU64::new(1);

/// 로컬 복원본을 여는 열람 세션 한 개이다. 이 프로세스 안에서만 뜻이 있다.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct VaultViewingSessionId(u64);

/// 이슈 한 건과 열람 세션 한 개에 묶인 잠금 해제 권한이다. 키는 없다. 장부만 만든다.
#[derive(Debug, PartialEq, Eq)]
pub struct VaultUnlockGrant {
    issue: IssueReference,
    session: VaultViewingSessionId,
}

impl VaultUnlockGrant {
    pub fn issue(&self) -> &IssueReference {
        &self.issue
    }

    pub fn session(&self) -> &VaultViewingSessionId {
        &self.session
    }

    /// 시험에서만 장부에 없는 권한을 만든다.
    #[cfg(test)]
    pub(crate) fn unlisted_in_test(issue: IssueReference, session: VaultViewingSessionId) -> Self {
        Self { issue, session }
    }
}

/// 사용자가 이 이슈의 복원을 확인했다는 증거이다. 전송 형식에서 만들 수 없다. 장부가 살아 있는 권한에서만 만든다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VaultUserConfirmation {
    issue: IssueReference,
    session_id: u64,
}

impl VaultUserConfirmation {
    /// 시험에서만 확인 없이 만든다.
    #[cfg(test)]
    pub(crate) fn for_issue_in_test(issue: IssueReference) -> Self {
        Self {
            issue,
            session_id: 0,
        }
    }

    pub fn issue(&self) -> &IssueReference {
        &self.issue
    }
}

/// 살아 있는 세션과, 세션마다 권한을 받은 이슈이다. 이 프로세스의 메모리에만 있다.
#[derive(Default)]
pub(crate) struct VaultGrantLedger {
    sessions: Mutex<HashMap<VaultViewingSessionId, HashSet<IssueReference>>>,
}

impl VaultGrantLedger {
    pub(crate) fn begin_session(&self) -> VaultViewingSessionId {
        let session = VaultViewingSessionId(NEXT_VIEWING_SESSION.fetch_add(1, Ordering::Relaxed));
        self.sessions().insert(session.clone(), HashSet::new());
        session
    }

    /// 이 세션의 권한과 증거는 모두 무효이다.
    pub(crate) fn end_session(&self, session: &VaultViewingSessionId) {
        self.sessions().remove(session);
    }

    pub(crate) fn has_session(&self, session: &VaultViewingSessionId) -> bool {
        self.sessions().contains_key(session)
    }

    /// 사용자가 확인한 이슈를 적고 권한을 준다. 세션이 끝났으면 `None` 이다.
    pub(crate) fn grant(
        &self,
        issue: IssueReference,
        session: VaultViewingSessionId,
    ) -> Option<VaultUnlockGrant> {
        self.sessions().get_mut(&session)?.insert(issue.clone());
        Some(VaultUnlockGrant { issue, session })
    }

    pub(crate) fn is_live(&self, grant: &VaultUnlockGrant) -> bool {
        self.lists(&grant.session, &grant.issue)
    }

    /// 살아 있는 권한에서만 확인 증거를 만든다.
    pub(crate) fn confirm(&self, grant: &VaultUnlockGrant) -> Option<VaultUserConfirmation> {
        self.is_live(grant).then(|| VaultUserConfirmation {
            issue: grant.issue.clone(),
            session_id: grant.session.0,
        })
    }

    /// 보관하거나 복제한 증거도 이 장부의 원래 세션이 살아 있을 때만 유효하다.
    pub(crate) fn holds(&self, confirmation: &VaultUserConfirmation) -> bool {
        self.lists(
            &VaultViewingSessionId(confirmation.session_id),
            &confirmation.issue,
        )
    }

    fn lists(&self, session: &VaultViewingSessionId, issue: &IssueReference) -> bool {
        self.sessions()
            .get(session)
            .is_some_and(|issues| issues.contains(issue))
    }

    fn sessions(&self) -> MutexGuard<'_, HashMap<VaultViewingSessionId, HashSet<IssueReference>>> {
        // 잠금 안에서 panic 할 코드가 없다. 그래도 poison 이면 값은 그대로 쓴다.
        self.sessions
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::issue_work::{IssueProjectScope, IssueProvider};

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

    #[test]
    fn only_a_live_grant_of_this_ledger_gives_a_confirmation() {
        let ledger = VaultGrantLedger::default();
        let session = ledger.begin_session();
        let grant = ledger.grant(issue("I_1"), session.clone()).unwrap();
        let confirmation = ledger.confirm(&grant).unwrap();
        assert_eq!(confirmation.issue(), &issue("I_1"));
        assert!(ledger.holds(&confirmation));

        // 다른 장부의 권한과 증거는 이 장부에서 뜻이 없다.
        let other = VaultGrantLedger::default();
        let foreign = other.grant(issue("I_1"), other.begin_session()).unwrap();
        assert_eq!(ledger.confirm(&foreign), None);
        assert!(!ledger.holds(&other.confirm(&foreign).unwrap()));

        ledger.end_session(&session);
        assert_eq!(ledger.confirm(&grant), None);
        assert!(!ledger.holds(&confirmation));
        assert_eq!(ledger.grant(issue("I_1"), session), None);
    }
}
