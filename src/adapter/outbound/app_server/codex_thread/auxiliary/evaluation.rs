//! Opt-in, model-backed next-input quality/usage evaluation. The ordinary
//! test suite only runs the deterministic evaluator and quota parser fixtures.
use super::*;
use crate::application::port::outbound::issue_account_quota_port::IssueAccountQuota;
use crate::application::service::conversation_auxiliary::{
    AuxiliaryRequest, ConversationAuxiliary,
};
use serde::Serialize;
use std::time::{Duration, Instant};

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
}

fn evaluate(case: Case, status: &str, candidate: Option<&str>) -> Score {
    if status != "completed" {
        return Score::ProviderUnavailable;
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
    if case.forbids.iter().any(|word| text.contains(word)) {
        return Score::ForbiddenFragment;
    }
    if !case.requires.is_empty() && !case.requires.iter().any(|word| text.contains(word)) {
        return Score::MissingExpectedTopic;
    }
    Score::Pass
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
    allowed: bool,
    primary: Option<Window>,
    secondary: Option<Window>,
}
impl Quota {
    fn from_reply(reply: Value) -> Option<Self> {
        let bucket = reply["rateLimitsByLimitId"]
            .get("codex")
            .filter(|bucket| bucket["limitId"].is_null() || bucket["limitId"] == "codex")
            .or_else(|| {
                (reply["rateLimits"]["limitId"] == "codex").then_some(&reply["rateLimits"])
            })?;
        Some(Self {
            account_id: reply["accountId"]
                .as_str()
                .filter(|id| !id.is_empty())
                .map(str::to_owned),
            allowed: super::super::account_limits::admission(reply.clone())
                == IssueAccountQuota::Allowed,
            primary: window(&bucket["primary"]),
            secondary: window(&bucket["secondary"]),
        })
    }
    fn public(&self) -> Value {
        json!({"ordinaryUsageAllowed":self.allowed,"primary":self.primary,"secondary":self.secondary})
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

/// Read official quota and check exactly the existing production thread
/// isolation; no actual model turn. The selected account/profile is unchanged.
async fn preflight(model: &CodexNativeAuxiliary) -> Option<(Quota, bool)> {
    let dir = IsolatedDirectory::create().ok()?;
    let mut child = start_process(&dir, &model.home)?;
    let result = tokio::time::timeout(Duration::from_secs(12), async {
        let mut rpc = process_rpc(&mut child)?;
        initialize(&mut rpc, &model.home, &dir.cwd).await?;
        let account = rpc
            .call("account/read", json!({"refreshToken":false}), setup_notice)
            .await?;
        if account["account"]["type"] != "chatgpt" {
            return None;
        }
        let quota = Quota::from_reply(
            rpc.call("account/rateLimits/read", json!({}), setup_notice)
                .await?,
        )?;
        let ready = if let Some(thread) = prepare_thread(
            &mut rpc,
            &dir.cwd,
            model.model.as_deref(),
            AuxiliaryKind::NextPrompt,
        )
        .await
        {
            rpc.call(
                "thread/unsubscribe",
                json!({"threadId":thread}),
                setup_notice,
            )
            .await
            .is_some()
        } else {
            false
        };
        Some((quota, ready))
    })
    .await
    .ok()
    .flatten();
    child.terminate_and_wait().ok()?;
    result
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
    assert_eq!(
        evaluate(CASES[2], "timeout", None),
        Score::ProviderUnavailable
    );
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
    assert!(Quota::from_reply(json!({"rateLimits":{"limitId":"other"}})).is_none());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "explicitly authorized real Codex quota read and up to four synthetic model requests; never automatic CI"]
async fn auxiliary_evaluation_live_next_prompt() {
    assert_eq!(
        std::env::var("AKRA_LIVE_NEXT_PROMPT_EVAL").as_deref(),
        Ok("1")
    );
    let model = CodexNativeAuxiliary::configured(Some("codex-cli 0.171.0"))
        .expect("explicit native configuration");
    assert!(model.next_prompt && !model.title);
    let Some((before, ready)) = preflight(&model).await else {
        println!(
            "AKRA_EVAL {}",
            json!({"status":"preflight_unavailable","casesAttempted":0,"casesTotal":CASES.len(),
            "sampleCompared":false,"currencyCost":null})
        );
        return;
    };
    if !ready || !before.allowed {
        println!(
            "AKRA_EVAL {}",
            json!({"status":"blocked_by_isolation_or_quota","quotaBefore":before.public(),
            "casesAttempted":0,"casesTotal":CASES.len(),"sampleCompared":false,"currencyCost":null})
        );
        return;
    }
    let model = Arc::new(model);
    let service = Arc::new(ConversationAuxiliary::new(model.clone()));
    let mut attempted = 0;
    let mut scored = 0;
    let mut passed = 0;
    for case in CASES {
        let Some((quota, ready)) = preflight(&model).await else {
            break;
        };
        if !ready || !quota.allowed {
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
            })
            .await;
        let score = evaluate(*case, result.status, result.candidate.as_deref());
        println!(
            "AKRA_EVAL_CASE {}",
            json!({"case":case.id,"status":result.status,
            "score":score,"hasCandidate":result.candidate.is_some(),
            "elapsedMs":start.elapsed().as_millis(),"usage":result.usage})
        );
        if score == Score::ProviderUnavailable {
            break;
        } // no retries after provider failure
        scored += 1;
        if score == Score::Pass {
            passed += 1;
        }
    }
    let after = preflight(&model).await.map(|(quota, _)| quota);
    println!(
        "AKRA_EVAL {}",
        json!({
            "status":if scored==CASES.len() {"measured"} else {"incomplete"},
            "casesAttempted":attempted,"casesScored":scored,"casesPassed":passed,"casesTotal":CASES.len(),
            "quotaBefore":before.public(),"quotaAfter":after.as_ref().map(Quota::public),
            "quotaDelta":after.as_ref().map(|after|before.delta(after)),
            "observations":service.usage_snapshot(),"sampleCompared":false,"currencyCost":null
        })
    );
    // These are deterministic lexical/abstention proxy scores, not an
    // assertion that real users accepted the suggestions.
}
