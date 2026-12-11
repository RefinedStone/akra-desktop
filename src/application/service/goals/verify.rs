use super::*;
impl GoalService {
    pub(super) fn verify_step(&self, g: &mut Goal, room: &Room, now: i64) {
        let evidence = self.verifier.verify(
            room,
            &g.tasks[g.index],
            g.report.as_deref().unwrap_or_default(),
        );
        match disposition(&evidence, g.repairs) {
            Action::Accept => g.finish_step(now),
            Action::Repair => {
                if let Evidence::Fail(missing) = evidence {
                    g.report = Some(format!("미충족 기준만 보완하세요. {missing}"));
                    g.repairs += 1;
                    g.change(Phase::Queued, "미충족 조건 1회 보완 예약", now);
                }
            }
            Action::Wait => g.change(Phase::Verify, "검증 자료 대기 · 상태 재확인 필요", now),
            _ => g.change(
                Phase::Verify,
                "검증 결과와 완료 기준을 직접 확인하세요",
                now,
            ),
        }
    }
}
fn disposition(e: &Evidence, repairs: u8) -> Action {
    match e {
        Evidence::Pass => Action::Accept,
        Evidence::Pending => Action::Wait,
        Evidence::Fail(_) if repairs == 0 => Action::Repair,
        Evidence::Fail(_) | Evidence::NeedsReview => Action::Verify,
    }
}
#[test]
fn plan40_verification_retry_is_not_rework() {
    assert_eq!(disposition(&Evidence::Pending, 0), Action::Wait);
    assert_eq!(
        disposition(&Evidence::Fail("test".into()), 0),
        Action::Repair
    );
    assert_eq!(
        disposition(&Evidence::Fail("test".into()), 1),
        Action::Verify
    );
    assert_eq!(disposition(&Evidence::NeedsReview, 0), Action::Verify);
}
