use super::{Action, Activity, Outcome, Sample};
pub(crate) const STALL_MS: i64 = 5 * 60 * 1000;

impl Activity {
    pub(crate) fn ready_for_followup(&self, now: i64) -> bool {
        self.account_match == "match"
            && self.room_match == Some(true)
            && self.draft == Some(false)
            && !self.approval
            && !self.pending
            && !self.running
            && self.available
            && (self.calls == 0 || self.terminal)
            && self.delivery == "observed"
            && self.retry_at.is_none_or(|at| at <= now)
            && (0..=30_000).contains(&now.saturating_sub(self.observed_at))
    }
    pub(crate) fn description(&self, now: i64) -> &'static str {
        if self.approval {
            return "도구 승인 대기";
        }
        if self.account_match == "mismatch" || self.room_match == Some(false) {
            return "대상 확인 필요";
        }
        if self.retry_at.is_some_and(|t| t > now) {
            return "사용량 제한 · 재시도 시각 대기";
        }
        if self.running || self.pending {
            return "도구 작업 상태 확인 중";
        }
        if matches!(self.phase.as_str(), "disconnected" | "unreachable") {
            return "연결 복구 중 · 기존 요청 관찰";
        }
        if self.phase == "blocked" {
            return "사용자 조치 대기";
        }
        if !self.available {
            return "응답 관찰 중 · 도구 기록 확인 불가";
        }
        "응답 관찰 중"
    }
}

pub(crate) fn assess(sample: &Sample, progress: i64, now: i64, threshold: i64) -> Action {
    let a = &sample.activity;
    match sample.state {
        Outcome::NotSent => Action::Hold("미전송 확인 · 실행 대상과 전송 조건 확인 필요"),
        Outcome::DriverMissing => Action::Hold("드라이버 요청 기록 누락 · 전송 결과 불명"),
        Outcome::StopUnknown => Action::Hold("중지 확인 응답 없음 · 외부 실행 확인 필요"),
        Outcome::Missing => Action::Hold("전송 결과 불명 · 기존 요청 확인 필요"),
        Outcome::Conflict => Action::Hold("계정·방 또는 최근 요청 변경 · 상태 확인 필요"),
        Outcome::Stopped => Action::Hold("사용자가 중지한 요청"),
        Outcome::Failed => Action::Hold("이전 실행 종료 미확인 · 자동 전송 보류"),
        Outcome::Complete { .. } => Action::Verify,
        Outcome::Live
            if a.approval || a.retry_at.is_some_and(|at| at > now) || a.running || a.pending =>
        {
            Action::Wait
        }
        Outcome::Live if now.saturating_sub(progress) >= threshold || now < progress => {
            Action::Inspect
        }
        Outcome::Live => Action::Wait,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn plan40_quiet_time_only_requests_inspection() {
        let mut sample = Sample {
            state: Outcome::Live,
            activity: Activity::default(),
        };
        assert_eq!(assess(&sample, 0, STALL_MS - 1, STALL_MS), Action::Wait);
        assert_eq!(assess(&sample, 0, STALL_MS, STALL_MS), Action::Inspect);
        sample.activity.approval = true;
        assert_eq!(assess(&sample, 0, STALL_MS, STALL_MS), Action::Wait);
        sample.activity.approval = false;
        sample.activity.running = true;
        assert_eq!(assess(&sample, 0, 2 * STALL_MS, STALL_MS), Action::Wait);
        sample.state = Outcome::Missing;
        assert!(matches!(
            assess(&sample, 0, 2 * STALL_MS, STALL_MS),
            Action::Hold(_)
        ));
    }
}
