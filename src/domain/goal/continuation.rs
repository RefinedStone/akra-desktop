use super::{Action, Activity, Goal};
use crate::domain::delegation::{AccountMatch, Delivery};
use serde::{Deserialize, Serialize};

/// A single automatic follow-up. Times record independent evidence for the same attempt.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Continuation {
    pub task_id: String,
    pub sequence: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub remaining: Option<String>,
    pub intent_at: i64,
    pub send_started_at: Option<i64>,
    pub received_at: Option<i64>,
    pub response_started_at: Option<i64>,
    pub verified_progress_at: Option<i64>,
    pub verification: Option<ContinuationCheck>,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ContinuationCheck {
    pub at: i64,
    pub result: ContinuationVerification,
}

impl Continuation {
    pub(crate) fn observe(&mut self, activity: &Activity, fresh: bool, now: i64) {
        if let Some(at) = activity
            .send_started_at
            .filter(|at| *at >= self.intent_at && *at <= now)
        {
            self.send_started_at.get_or_insert(at);
        }
        let Some(sent_at) = self.send_started_at else {
            return;
        };
        if fresh
            && activity.account_match == AccountMatch::Match
            && activity.delivery == Some(Delivery::Observed)
            && activity.marker_is_fresh(now)
            && let Some(at) = activity.marker_observed_at.filter(|at| *at >= sent_at)
        {
            self.received_at.get_or_insert(at);
            if activity
                .progress_at
                .is_some_and(|progress| (sent_at..=at).contains(&progress))
            {
                self.response_started_at.get_or_insert(at);
            }
        }
    }

    pub(crate) fn record_verification(&mut self, result: ContinuationVerification, at: i64) {
        if self.verification.is_none_or(|check| check.result != result) {
            self.verification = Some(ContinuationCheck { at, result });
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) enum ContinuationVerification {
    Passed,
    Incomplete,
    Unconfirmed,
    NoProgress,
}

#[derive(Deserialize, Debug)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Report {
    pub task_id: String,
    pub status: String,
    #[serde(deserialize_with = "checkpoint_text")]
    pub checkpoint: String,
    pub processes_finished: bool,
}

fn checkpoint_text<'de, D: serde::Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    match serde_json::Value::deserialize(d)? {
        serde_json::Value::String(text) => Ok(text),
        serde_json::Value::Object(fields) if !fields.is_empty() => {
            Ok(serde_json::Value::Object(fields).to_string())
        }
        _ => Err(serde::de::Error::custom(
            "expected checkpoint text or a nonempty object",
        )),
    }
}

impl Report {
    pub(crate) fn parse(answer: &str, expected: &str) -> Option<Self> {
        let r: Self = serde_json::from_str(strip_fence(answer)).ok()?;
        (r.task_id == expected && !r.checkpoint.trim().is_empty() && r.checkpoint.len() <= 8192)
            .then_some(r)
    }
    pub(crate) fn next(
        &self,
        a: &Activity,
        now: i64,
        resumes: u8,
        limit: u8,
        last: Option<&str>,
    ) -> Action {
        if !self.processes_finished || a.running || a.pending {
            return Action::Hold("외부 실행 종료 확인 필요");
        }
        if resumes > 0 && last.map(str::trim) == Some(self.checkpoint.trim()) {
            return Action::Hold("이어가기 후 같은 체크포인트 · 진척 확인 필요");
        }
        match self.status.as_str() {
            "done" => Action::Verify,
            "incomplete" if resumes < limit && a.ready_for_followup(now) => Action::Continue,
            "incomplete" if resumes >= limit => {
                Action::Hold("자동 이어가기 후 미완료 · 사용자 확인 필요")
            }
            _ => Action::Hold("방·도구 상태 또는 남은 작업 확인 필요"),
        }
    }
}

impl Goal {
    /// The current step's report. Full automation retries a blocked step as unfinished work,
    /// within its follow-up limit. A manual goal holds a blocked step for a person.
    pub(crate) fn current_report(&self, answer: &str) -> Option<Report> {
        let mut report = Report::parse(answer, &self.tasks.get(self.index)?.id)?;
        if self.auto && report.status == "blocked" {
            report.status = "incomplete".to_owned();
        }
        Some(report)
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
    assert_eq!(r.next(&a, 100, 0, 1, None), Action::Continue);
    assert!(matches!(r.next(&a, 100, 1, 1, Some("A")), Action::Hold(_)));
    assert!(matches!(r.next(&a, 31000, 0, 1, None), Action::Hold(_)));
    a.running = true;
    assert!(matches!(r.next(&a, 100, 0, 1, None), Action::Hold(_)));
    a.running = false;
    a.draft = Some(true);
    assert!(matches!(r.next(&a, 100, 0, 1, None), Action::Hold(_)));
    assert!(Report::parse("이어서 진행하겠습니다.", "T1").is_none());
}
