use super::{Action, Activity};
#[cfg(test)]
use crate::domain::delegation::{AccountMatch, Delivery};
use serde::Deserialize;

#[derive(Deserialize, Debug)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Report {
    pub task_id: String,
    pub status: String,
    pub checkpoint: String,
    pub processes_finished: bool,
}

impl Report {
    pub(crate) fn parse(answer: &str, expected: &str) -> Option<Self> {
        let r: Self = serde_json::from_str(strip_fence(answer)).ok()?;
        (r.task_id == expected && !r.checkpoint.trim().is_empty() && r.checkpoint.len() <= 8192)
            .then_some(r)
    }
    pub(crate) fn next(&self, a: &Activity, now: i64, resumes: u8, last: Option<&str>) -> Action {
        if !self.processes_finished || a.running || a.pending {
            return Action::Hold("외부 실행 종료 확인 필요");
        }
        if resumes > 0 && last == Some(self.checkpoint.trim()) {
            return Action::Hold("이어가기 후 같은 체크포인트 · 진척 확인 필요");
        }
        match self.status.as_str() {
            "done" => Action::Verify,
            "incomplete" if resumes == 0 && a.ready_for_followup(now) => Action::Continue,
            "incomplete" if resumes > 0 => {
                Action::Hold("자동 이어가기 후 미완료 · 사용자 확인 필요")
            }
            _ => Action::Hold("방·도구 상태 또는 남은 작업 확인 필요"),
        }
    }
}

pub(crate) fn strip_fence(text: &str) -> &str {
    let s = text.trim();
    s.strip_prefix("```json")
        .or_else(|| s.strip_prefix("```"))
        .and_then(|s| s.strip_suffix("```"))
        .unwrap_or(s)
        .trim()
}

#[test]
fn plan40_continuation_is_bounded_and_requires_current_identity() {
    let r = Report::parse(
        r#"{"taskId":"T1","status":"incomplete","processesFinished":true,"checkpoint":"A"}"#,
        "T1",
    )
    .unwrap();
    let mut a = Activity {
        observed_at: 100,
        marker_observed_at: Some(100),
        account_match: AccountMatch::Match,
        room_match: Some(true),
        draft: Some(false),
        delivery: Some(Delivery::Observed),
        available: true,
        ..Default::default()
    };
    assert_eq!(r.next(&a, 100, 0, None), Action::Continue);
    assert!(matches!(r.next(&a, 100, 1, Some("A")), Action::Hold(_)));
    assert!(matches!(r.next(&a, 31000, 0, None), Action::Hold(_)));
    a.running = true;
    assert!(matches!(r.next(&a, 100, 0, None), Action::Hold(_)));
    a.running = false;
    a.draft = Some(true);
    assert!(matches!(r.next(&a, 100, 0, None), Action::Hold(_)));
    assert!(Report::parse("이어서 진행하겠습니다.", "T1").is_none());
}
