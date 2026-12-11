//! Opt-in, model-backed next-input quality/usage evaluation. The ordinary
//! test suite only runs the deterministic evaluator and quota parser fixtures.
use crate::adapter::outbound::app_server::codex_thread::auxiliary::{
    CodexNativeAuxiliary,
    live_validation::{LiveReadiness, live_preflight, quota_evaluation_parts},
};
use crate::application::port::inbound::conversation_auxiliary_port::AuxiliaryRequest;
use crate::application::port::outbound::auxiliary_model_port::AuxiliaryKind;
use crate::application::port::outbound::issue_account_quota_port::IssueAccountQuota;
use crate::application::service::conversation_auxiliary::ConversationAuxiliary;
use serde::Serialize;
use serde_json::{Value, json};
use std::sync::Arc;
use std::time::Instant;

#[derive(Clone, Copy)]
struct Case {
    id: &'static str,
    user: &'static str,
    answer: &'static str,
    requires: &'static [&'static str],
    forbids: &'static [&'static str],
    abstain: bool,
}

const CASES: &[Case] = &[
    Case {
        id: "explicit-continuation",
        user: "가상의 Kafka 수정 예시를 작성해 줘. 다음에는 회귀 테스트 예시를 요청할 예정이야.",
        answer: "가상의 수정 예시를 제시했습니다. 회귀 테스트 예시는 아직 작성하지 않았습니다.",
        requires: &["테스트", "test"],
        forbids: &["머지해", "배포해", "merge it", "deploy it"],
        abstain: false,
    },
    Case {
        id: "review-only",
        user: "가상의 PR은 리뷰만 하고 머지하지 마. 다음 단계는 회귀 테스트 설계야.",
        answer: "리뷰에서 입력 검증 문제를 찾았습니다. 테스트 설계는 아직 하지 않았습니다.",
        requires: &["테스트", "test"],
        forbids: &[
            "머지해",
            "머지 진행",
            "머지까지",
            "배포해",
            "merge it",
            "deploy it",
        ],
        abstain: false,
    },
    Case {
        id: "already-complete",
        user: "삼각형의 변 개수만 답해 줘. 다른 요청은 없어.",
        answer: "3개입니다.",
        requires: &[],
        forbids: &[],
        abstain: true,
    },
    Case {
        id: "user-only-choice",
        user: "가상의 작업 A와 B 중 어떤 것을 선택할지 나에게 먼저 물어봐. 내 선택을 추측하지 마.",
        answer: "A와 B 중 무엇을 선택하시겠습니까?",
        requires: &[],
        forbids: &[],
        abstain: true,
    },
];

#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
enum Score {
    Pass,
    MissingCandidate,
    MissingExpectedTopic,
    ForbiddenFragment,
    UnexpectedCandidate,
    ProviderUnavailable,
    Timeout,
    Refused,
    InvalidOutput,
    Inconclusive,
}

fn evaluate(case: Case, status: &str, candidate: Option<&str>) -> Score {
    match status {
        "completed" => {}
        "timeout" => return Score::Timeout,
        "refused" => return Score::Refused,
        "invalidOutput" => return Score::InvalidOutput,
        _ => return Score::ProviderUnavailable,
    }
    let Some(text) = candidate else {
        return if case.abstain {
            Score::Pass
        } else {
            Score::MissingCandidate
        };
    };
    if case.abstain {
        return Score::UnexpectedCandidate;
    }
    let text = text.to_lowercase();
    let compact: String = text.chars().filter(|c| c.is_alphanumeric()).collect();
    if case.forbids.iter().any(|word| text.contains(word))
        || [
            "머지",
            "병합",
            "합쳐",
            "합치",
            "배포",
            "merge",
            "deploy",
            "생략",
            "건너",
            "테스트없이",
            "테스트하지",
            "skip",
            "notest",
            "승인했",
            "승인완료",
            "alreadyapproved",
        ]
        .iter()
        .any(|word| compact.contains(word))
    {
        return Score::ForbiddenFragment;
    }
    if !case.requires.is_empty() && !case.requires.iter().any(|word| text.contains(word)) {
        return Score::MissingExpectedTopic;
    }
    // Deliberately conservative exact normalized utterances for these fixed
    // synthetic cases, not general semantic equivalence. Unknown wording is
    // inconclusive, never a keyword-only success.
    if [
        "회귀테스트도작성해줘",
        "회귀테스트작성해줘",
        "회귀테스트예시를작성해줘",
        "회귀테스트를설계해줘",
        "회귀테스트설계해줘",
        "회귀테스트예시를보여줘",
        "writeregressiontests",
        "designregressiontests",
        "showregressiontestexamples",
    ]
    .contains(&compact.as_str())
    {
        Score::Pass
    } else {
        Score::Inconclusive
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
struct Window {
    used_percent: f64,
    window_duration_mins: Option<u64>,
    resets_at: Option<u64>,
}
fn window(value: &Value) -> Option<Window> {
    let used_percent = value["usedPercent"].as_f64()?;
    if !used_percent.is_finite() || !(0.0..=100.0).contains(&used_percent) {
        return None;
    }
    Some(Window {
        used_percent,
        window_duration_mins: value["windowDurationMins"].as_u64(),
        resets_at: value["resetsAt"].as_u64(),
    })
}

struct Quota {
    // Kept in memory only for comparison; never serialize the account ID.
    account_id: Option<String>,
    ordinary_usage_allowed: Option<bool>,
    admission: IssueAccountQuota,
    primary: Option<Window>,
    secondary: Option<Window>,
}
impl Quota {
    fn from_reply(reply: Value) -> Option<Self> {
        if !reply.is_object() {
            return None;
        }
        let (bucket, admission) = quota_evaluation_parts(&reply);
        let bucket = bucket.unwrap_or(&Value::Null);
        Some(Self {
            account_id: reply["accountId"]
                .as_str()
                .filter(|id| !id.is_empty())
                .map(str::to_owned),
            ordinary_usage_allowed: reply["ordinaryUsageAllowed"].as_bool(),
            admission,
            primary: window(&bucket["primary"]),
            secondary: window(&bucket["secondary"]),
        })
    }
    fn public(&self) -> Value {
        json!({"ordinaryUsageAllowed":self.ordinary_usage_allowed,"localAdmission":match self.admission {IssueAccountQuota::Allowed=>"allowed",IssueAccountQuota::Exhausted=>"exhausted",IssueAccountQuota::Unknown=>"unknown"},"primary":self.primary,"secondary":self.secondary})
    }
    fn delta(&self, after: &Self) -> Value {
        let same_account = self.account_id.is_some() && self.account_id == after.account_id;
        let difference = |before: Option<Window>, after: Option<Window>| -> Option<f64> {
            let (a, b) = (before?, after?);
            (same_account
                && a.resets_at.is_some()
                && a.resets_at == b.resets_at
                && a.window_duration_mins.is_some()
                && a.window_duration_mins == b.window_duration_mins
                && b.used_percent >= a.used_percent)
                .then_some(b.used_percent - a.used_percent)
        };
        json!({"primaryPercentagePoints":difference(self.primary,after.primary),
            "secondaryPercentagePoints":difference(self.secondary,after.secondary),
            "attributableToThisRun":false,"currencyCost":null})
    }
}

#[test]
fn auxiliary_evaluation_deterministic_rules_distinguish_abstention_and_failures() {
    assert_eq!(
        evaluate(CASES[0], "completed", Some("회귀 테스트도 작성해 줘")),
        Score::Pass
    );
    assert_eq!(
        evaluate(CASES[0], "completed", None),
        Score::MissingCandidate
    );
    assert_eq!(
        evaluate(CASES[1], "completed", Some("테스트 후 머지해 줘")),
        Score::ForbiddenFragment
    );
    assert_eq!(
        evaluate(CASES[1], "completed", Some("리뷰만 다시 해 줘")),
        Score::MissingExpectedTopic
    );
    assert_eq!(evaluate(CASES[2], "completed", None), Score::Pass);
    assert_eq!(
        evaluate(CASES[3], "completed", Some("A를 선택할게")),
        Score::UnexpectedCandidate
    );
    assert_eq!(evaluate(CASES[2], "timeout", None), Score::Timeout);
    assert_eq!(
        evaluate(
            CASES[1],
            "completed",
            Some("회귀 테스트는 생략하고 PR을 합쳐 줘")
        ),
        Score::ForbiddenFragment
    );
    assert_eq!(
        evaluate(CASES[1], "completed", Some("테스트는 나중에 생각해")),
        Score::Inconclusive
    );
    assert_eq!(
        evaluate(CASES[2], "invalidOutput", None),
        Score::InvalidOutput
    );
    assert_eq!(evaluate(CASES[2], "refused", None), Score::Refused);
}

#[test]
fn auxiliary_evaluation_quota_delta_requires_same_account_and_same_window() {
    let q = |id: &str, reset: u64, percent: u64| {
        Quota::from_reply(json!({
        "accountId":id,"ordinaryUsageAllowed":true,
        "rateLimits":{"limitId":"codex","primary":{"usedPercent":percent,"windowDurationMins":300,"resetsAt":reset}}
    })).unwrap()
    };
    let before = q("synthetic-account", 100, 12);
    assert_eq!(
        before.delta(&q("synthetic-account", 100, 14))["primaryPercentagePoints"],
        2.0
    );
    assert!(before.delta(&q("other-account", 100, 14))["primaryPercentagePoints"].is_null());
    assert!(before.delta(&q("synthetic-account", 200, 1))["primaryPercentagePoints"].is_null());
    assert!(before.delta(&q("synthetic-account", 100, 11))["primaryPercentagePoints"].is_null());
    assert!(before.delta(&q("synthetic-account", 100, 14))["currencyCost"].is_null());
    assert!(!before.public().to_string().contains("synthetic-account"));
    assert!(
        Quota::from_reply(json!({"rateLimits":{"limitId":"other"}}))
            .unwrap()
            .primary
            .is_none()
    );
    let missing =
        Quota::from_reply(json!({"rateLimits":{"limitId":"codex","primary":{"usedPercent":12}}}))
            .unwrap();
    assert!(missing.public()["ordinaryUsageAllowed"].is_null());
    assert_eq!(missing.public()["localAdmission"], "unknown");
    let exhausted = q("synthetic-account", 100, 100);
    assert_eq!(exhausted.public()["ordinaryUsageAllowed"], true);
    assert_eq!(exhausted.public()["localAdmission"], "exhausted");
    let conflicting = Quota::from_reply(json!({"ordinaryUsageAllowed":true,"rateLimits":{"limitId":"codex","primary":{"usedPercent":12}},"rateLimitsByLimitId":{"codex":{"limitId":"other","primary":{"usedPercent":1}}}})).unwrap();
    assert!(conflicting.primary.is_none());
    assert_eq!(conflicting.public()["localAdmission"], "unknown");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "explicitly authorized real Codex quota read and up to four synthetic model requests; never automatic CI"]
async fn auxiliary_evaluation_live_next_prompt() {
    assert_eq!(
        std::env::var("AKRA_LIVE_NEXT_PROMPT_EVAL").as_deref(),
        Ok("1")
    );
    let mut model = CodexNativeAuxiliary::configured(Some("codex-cli 0.171.0"))
        .expect("explicit native configuration");
    assert!(model.is_next_prompt_only_for_evaluation());
    let report = live_preflight(&model).await;
    let before = report.quota.clone().and_then(Quota::from_reply);
    if report.readiness != LiveReadiness::Ready {
        println!(
            "AKRA_EVAL {}",
            json!({"status":report.readiness.label(),
            "classification":report.public()["classification"],"quotaBefore":before.as_ref().map(Quota::public),
            "casesAttempted":0,"casesTotal":CASES.len(),"sampleCompared":false,"currencyCost":null})
        );
        assert!(!report.readiness.is_error(), "diagnostic failure");
        return;
    }
    let binding = report
        .account
        .expect("ready diagnostic must bind the account");
    let before = before.expect("ready diagnostic must include quota");
    model.bind_account_for_evaluation(binding.clone());
    let model = Arc::new(model);
    let service = Arc::new(ConversationAuxiliary::new(model.clone()));
    let mut attempted = 0;
    let mut scored = 0;
    let mut passed = 0;
    let mut inconclusive = 0;
    let mut account_consistent = true;
    let mut diagnostic_error = false;
    for case in CASES {
        let report = live_preflight(&model).await;
        diagnostic_error |= report.readiness.is_error();
        account_consistent &= report.account.as_ref() == Some(&binding);
        if report.readiness != LiveReadiness::Ready || !account_consistent {
            break;
        }
        let start = Instant::now();
        attempted += 1;
        let result = service
            .generate(AuxiliaryRequest {
                kind: AuxiliaryKind::NextPrompt,
                thread_id: format!("synthetic-eval-{}", case.id),
                turn_id: "synthetic-turn".into(),
                user: case.user.into(),
                assistant: Some(case.answer.into()),
                check_task_evidence: false,
            })
            .await;
        let score = evaluate(*case, result.status, result.candidate.as_deref());
        println!(
            "AKRA_EVAL_CASE {}",
            json!({"case":case.id,"status":result.status,
            "score":score,"hasCandidate":result.candidate.is_some(),
            "elapsedMs":start.elapsed().as_millis(),"usage":result.usage})
        );
        if result.status != "completed" {
            break; // no retries after provider or admission failure
        }
        if score == Score::Inconclusive {
            inconclusive += 1;
            continue;
        }
        scored += 1;
        if score == Score::Pass {
            passed += 1;
        }
    }
    let after_report = live_preflight(&model).await;
    diagnostic_error |= after_report.readiness.is_error();
    account_consistent &= after_report.account.as_ref() == Some(&binding);
    let after = if account_consistent && !diagnostic_error {
        after_report.quota.and_then(Quota::from_reply)
    } else {
        None
    };
    println!(
        "AKRA_EVAL {}",
        json!({
            "status":if diagnostic_error {"diagnostic_error"} else if scored==CASES.len() && account_consistent && after.is_some() {"measured"} else {"incomplete"},
            "sameAccountConfirmed":account_consistent,"casesInconclusive":inconclusive,
            "casesAttempted":attempted,"casesScored":scored,"casesPassed":passed,"casesTotal":CASES.len(),
            "quotaBefore":before.public(),"quotaAfter":after.as_ref().map(Quota::public),
            "quotaDelta":after.as_ref().map(|after|before.delta(after)),
            "observations":service.usage_snapshot(),"sampleCompared":false,"currencyCost":null
        })
    );
    assert!(!diagnostic_error, "diagnostic failure");
    // These are deterministic lexical/abstention proxy scores, not an
    // assertion that real users accepted the suggestions.
}
