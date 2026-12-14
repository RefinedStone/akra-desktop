use super::{Action, Activity, GoalConflict, GoalReadiness, Outcome, Sample};
use crate::domain::delegation::{AccountMatch, Delivery, Phase as PagePhase, TunnelConnection};
use serde::{Deserialize, Serialize};

pub(crate) const STALL_MS: i64 = 5 * 60 * 1000;
pub(crate) const PAGE_MAX_AGE_MS: i64 = 30_000;
// The existing account health check runs once per minute.
const TUNNEL_MAX_AGE_MS: i64 = 90_000;

pub(crate) fn observation_is_fresh(at: i64, now: i64) -> bool {
    at > 0 && (0..=PAGE_MAX_AGE_MS).contains(&now.saturating_sub(at))
}

impl Activity {
    pub(crate) fn ready_for_followup(&self, now: i64) -> bool {
        observation_is_fresh(self.observed_at, now)
            && self.marker_is_fresh(now)
            && self.account_match == AccountMatch::Match
            && self.room_match == Some(true)
            && self.draft == Some(false)
            && !self.identity_unconfirmed
            && !self.page_disconnected()
            && !self.tunnel_offline(now)
            && !self.approval
            && !self.pending
            && !self.running
            && self.available
            && (self.calls == 0 || self.terminal)
            && self.delivery == Some(Delivery::Observed)
            && self.retry_at.is_none_or(|at| at <= now)
    }

    /// Full automation without a local tool record: the same checks, with the answer's own
    /// processesFinished report as the termination proof.
    pub(crate) fn ready_for_followup_without_tool_record(&self, now: i64) -> bool {
        Self {
            available: true,
            calls: 0,
            ..self.clone()
        }
        .ready_for_followup(now)
    }

    pub(crate) fn marker_is_fresh(&self, now: i64) -> bool {
        self.room_match == Some(true)
            && self
                .marker_observed_at
                .is_some_and(|at| observation_is_fresh(at, now))
    }

    fn page_disconnected(&self) -> bool {
        self.transport_lost_at.is_some()
            || matches!(
                self.phase,
                Some(PagePhase::Disconnected | PagePhase::Unreachable)
            )
    }

    fn tunnel_offline(&self, now: i64) -> bool {
        self.tunnel.is_some_and(|signal| {
            signal.connection == TunnelConnection::Offline
                && (0..=TUNNEL_MAX_AGE_MS).contains(&now.saturating_sub(signal.observed_at))
        })
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) enum RecoveryState {
    AwaitingFreshObservation,
    Observing,
    Stalled,
    PageDisconnected,
    TunnelOffline,
    ToolsActive,
    AwaitingApproval,
    AwaitingUser,
    RateLimited,
    DeliveryUnknown,
    NotSent,
    LoginRequired,
    AccountMismatch,
    AccountUnverified,
    ExecutionUnknown,
    TargetMismatch,
    Ended,
    EndedIncomplete,
    Stopping,
    Stopped,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) enum RecoveryAction {
    Observe,
    Wait,
    Review,
    Confirm,
    Stop,
    Continue,
    None,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RecoveryStatus {
    pub state: RecoveryState,
    pub next_action: RecoveryAction,
    pub page_observed_at: Option<i64>,
    pub marker_observed_at: Option<i64>,
    pub tunnel_observed_at: Option<i64>,
    pub next_check_at: Option<i64>,
    pub can_stop: bool,
}

pub(crate) struct RecoveryDecision {
    pub action: Action,
    pub status: RecoveryStatus,
    pub reason: &'static str,
    pub fresh: bool,
}

pub(crate) fn assess(
    sample: &Sample,
    progress: i64,
    previous_page_at: Option<i64>,
    now: i64,
    stall_ms: i64,
) -> RecoveryDecision {
    use RecoveryAction as Next;
    use RecoveryState::*;
    let a = &sample.activity;
    let ordered = previous_page_at.is_none_or(|at| a.observed_at >= at);
    let fresh = ordered && !a.identity_unconfirmed && observation_is_fresh(a.observed_at, now);
    let known_page_loss = a
        .transport_lost_at
        .is_some_and(|at| observation_is_fresh(at, now))
        || (fresh && a.page_disconnected());
    let page_at = if fresh {
        Some(a.observed_at)
    } else {
        previous_page_at
    };
    let stall_at = progress.saturating_add(stall_ms);
    let page_expiry = a.observed_at.saturating_add(PAGE_MAX_AGE_MS);
    let retry_at = a.retry_at.filter(|at| *at > now);
    let target_conflict = if fresh && a.account_match == AccountMatch::Mismatch {
        Some(GoalConflict::Account)
    } else if fresh && a.room_match == Some(false) {
        Some(GoalConflict::Conversation)
    } else {
        None
    };
    let assess = |state, action, next_action, reason, next_check_at| RecoveryDecision {
        action,
        status: RecoveryStatus {
            state,
            next_action,
            page_observed_at: page_at,
            marker_observed_at: a.marker_observed_at.filter(|_| a.marker_is_fresh(now)),
            tunnel_observed_at: a.tunnel.map(|signal| signal.observed_at),
            next_check_at,
            can_stop: sample.state == Outcome::Live && state != TargetMismatch,
        },
        reason,
        fresh,
    };
    let hold = |state, reason| assess(state, Action::Hold(reason), Next::Confirm, reason, None);
    let inspect = |state, reason, due| assess(state, Action::Inspect, Next::Observe, reason, due);
    let wait = |state, reason, due| assess(state, Action::Wait, Next::Wait, reason, due);
    if let Some(conflict) = target_conflict
        && matches!(sample.state, Outcome::Live | Outcome::Complete { .. })
    {
        return hold(TargetMismatch, conflict.reason());
    }
    match sample.state {
        Outcome::DriverMissing => hold(DeliveryUnknown, "드라이버 요청 기록 누락 · 전송 결과 불명"),
        Outcome::Missing => hold(DeliveryUnknown, "전송 결과 불명 · 기존 요청 확인 필요"),
        Outcome::StopUnknown => hold(
            ExecutionUnknown,
            "중지 확인 응답 없음 · 외부 실행 확인 필요",
        ),
        Outcome::Conflict(conflict) => hold(TargetMismatch, conflict.reason()),
        Outcome::Stopped => hold(Stopped, "사용자가 중지한 요청"),
        _ if retry_at.is_some() => wait(RateLimited, "사용량 제한 · 재시도 시각 대기", retry_at),
        Outcome::Failed => hold(ExecutionUnknown, "이전 실행 종료 미확인 · 자동 전송 보류"),
        _ if fresh && a.approval => wait(AwaitingApproval, "도구 승인 대기", None),
        Outcome::Complete { .. } if !ordered && a.observed_at > 0 => inspect(
            AwaitingFreshObservation,
            "이전 페이지 응답 도착 · 최신 상태 재확인",
            page_at,
        ),
        Outcome::Complete { .. } => assess(
            Ended,
            Action::Verify,
            Next::Review,
            "종료 기록 확인 · 결과 검증 대기",
            None,
        ),
        Outcome::Live if a.tunnel_offline(now) => inspect(
            TunnelOffline,
            "이 PC Tunnel 연결 끊김 · 기존 요청 확인 중",
            a.tunnel.map(|signal| signal.observed_at),
        ),
        Outcome::Live if known_page_loss => inspect(
            PageDisconnected,
            "페이지 연결 끊김 · 기존 요청 확인 중",
            a.transport_lost_at.or(page_at),
        ),
        Outcome::Live if a.identity_unconfirmed => inspect(
            AwaitingFreshObservation,
            "원래 계정과 페이지 재확인 대기",
            page_at,
        ),
        Outcome::Live if matches!(a.delivery, Some(Delivery::Sending | Delivery::Uncertain)) => {
            inspect(
                DeliveryUnknown,
                "전송 확인 대기 · 기존 요청 확인 중",
                page_at,
            )
        }
        Outcome::Live if !fresh || now < progress => inspect(
            AwaitingFreshObservation,
            "새 페이지 관측 대기 · 동일 요청 재확인 중",
            page_at,
        ),
        Outcome::Live if a.running || a.pending => {
            wait(ToolsActive, "도구 작업 상태 확인 중", Some(page_expiry))
        }
        Outcome::Live if a.phase == Some(PagePhase::Blocked) => {
            wait(AwaitingUser, "사용자 조치 대기", None)
        }
        Outcome::Live if now >= stall_at => inspect(
            Stalled,
            "진척 정체 의심 · 동일 요청 재확인 중",
            Some(stall_at),
        ),
        Outcome::Live => wait(
            Observing,
            if a.available {
                "응답 관찰 중"
            } else {
                "응답 관찰 중 · 도구 기록 확인 불가"
            },
            Some(stall_at.min(page_expiry)),
        ),
        Outcome::NotSent if a.readiness_refusal.is_some() => {
            let readiness = a.readiness_refusal.unwrap();
            let state = match readiness {
                GoalReadiness::LoginRequired => LoginRequired,
                GoalReadiness::AccountMismatch => AccountMismatch,
                GoalReadiness::AccountUnverified => AccountUnverified,
                _ => NotSent,
            };
            hold(state, readiness.reason())
        }
        Outcome::NotSent => hold(
            NotSent,
            if a.draft == Some(true) {
                "미전송 확인 · ChatGPT 입력창에 초안이 남아 있습니다. 확인 후 재시도하세요"
            } else {
                "미전송 확인 · 기존 대화와 입력창 확인 후 재시도"
            },
        ),
    }
}

#[cfg(test)]
mod tests {
    use crate::domain::goal::TunnelSignal;

    use super::*;

    #[test]
    fn plan40_assesses_recovery_before_considering_stall() {
        let start = 1_000;
        let now = start + STALL_MS;
        let mut sample = Sample {
            state: Outcome::Live,
            activity: Activity {
                observed_at: now - 1,
                ..Activity::default()
            },
        };
        let at = |sample: &Sample, clock| assess(sample, start, None, clock, STALL_MS);
        assert_eq!(at(&sample, now - 1).status.state, RecoveryState::Observing);
        let stall = at(&sample, now);
        assert_eq!(stall.action, Action::Inspect);
        assert_eq!(stall.status.state, RecoveryState::Stalled);
        assert_eq!(stall.status.next_check_at, Some(now));

        sample.activity.phase = Some(PagePhase::Disconnected);
        sample.activity.running = true;
        assert_eq!(
            at(&sample, now).status.state,
            RecoveryState::PageDisconnected
        );
        sample.activity.tunnel = Some(TunnelSignal {
            observed_at: now,
            connection: TunnelConnection::Offline,
        });
        assert_eq!(at(&sample, now).status.state, RecoveryState::TunnelOffline);
        sample.activity.tunnel = None;
        sample.activity.approval = true;
        assert_eq!(
            at(&sample, now).status.state,
            RecoveryState::AwaitingApproval
        );
        sample.activity.account_match = AccountMatch::Mismatch;
        assert_eq!(at(&sample, now).status.state, RecoveryState::TargetMismatch);
    }

    #[test]
    fn plan40_rechecks_expired_and_misordered_samples_without_advancing() {
        let mut sample = Sample {
            state: Outcome::Live,
            activity: Activity {
                observed_at: 100,
                ..Activity::default()
            },
        };
        let now = 100 + PAGE_MAX_AGE_MS + 1;
        assert_eq!(
            assess(&sample, 0, Some(100), now, STALL_MS).status.state,
            RecoveryState::AwaitingFreshObservation
        );
        sample.state = Outcome::Complete {
            answer: "old frame".into(),
            exact: true,
        };
        let reversed = assess(&sample, 0, Some(101), now, STALL_MS);
        assert_eq!(reversed.action, Action::Inspect);
        assert_eq!(reversed.status.page_observed_at, Some(101));
        assert!(!reversed.fresh);
        sample.state = Outcome::Failed;
        sample.activity.retry_at = Some(now + 60_000);
        let cooldown = assess(&sample, 0, Some(101), now, STALL_MS);
        assert_eq!(cooldown.status.state, RecoveryState::RateLimited);
        assert_eq!(cooldown.status.next_check_at, sample.activity.retry_at);
        sample.state = Outcome::StopUnknown;
        assert_eq!(
            assess(&sample, 0, Some(101), now, STALL_MS).status.state,
            RecoveryState::ExecutionUnknown
        );
    }
}
