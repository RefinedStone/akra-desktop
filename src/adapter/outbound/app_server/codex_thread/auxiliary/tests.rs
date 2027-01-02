use crate::adapter::outbound::app_server::codex_thread::auxiliary::CodexNativeAuxiliary;
use crate::adapter::outbound::app_server::codex_thread::auxiliary::live_validation::{
    LiveReadiness, live_preflight,
};
use crate::application::port::outbound::auxiliary_model_port::AuxiliaryKind;
use serde_json::json;
use std::sync::Arc;

/// Explicitly authorized smoke test: exactly one synthetic next-prompt request
/// through the same application service and native worker as the local Gateway.
/// Never run as part of ordinary CI, and never load a real conversation.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires explicit approval for one real Codex subscription inference"]
async fn native_auxiliary_live_next_prompt_smoke() {
    use crate::application::port::inbound::conversation_auxiliary_port::AuxiliaryRequest;
    use crate::application::service::conversation_auxiliary::ConversationAuxiliary;
    assert_eq!(
        std::env::var("AKRA_LIVE_NEXT_PROMPT_SMOKE").as_deref(),
        Ok("1"),
        "set the explicit live smoke flag only after authorizing subscription use"
    );
    let mut model = CodexNativeAuxiliary::configured(Some("codex-cli 0.171.0"))
        .expect("enable next-prompt for this invocation and use a supported installed Codex");
    assert_eq!(model.purposes_for_evaluation(), (false, true));
    let report = live_preflight(&model).await;
    println!("AKRA_LIVE_PREFLIGHT {}", report.public());
    let readiness = report.readiness;
    assert_eq!(
        readiness,
        LiveReadiness::Ready,
        "live inference is blocked by the production safety policy"
    );
    model.bind_account_for_evaluation(
        report
            .account
            .expect("ready must bind the selected account"),
    );
    let service = Arc::new(ConversationAuxiliary::new(Arc::new(model)));
    let start = std::time::Instant::now();
    let result = service.generate(AuxiliaryRequest {
        kind: AuxiliaryKind::NextPrompt,
        thread_id: "synthetic-next-prompt-smoke".into(),
        turn_id: "synthetic-turn".into(),
        user: "가상의 Kafka 메시지 처리 코드를 수정하는 예시를 작성해 줘. 다음에는 회귀 테스트 예시를 요청할 예정이야.".into(),
        assistant: Some("가상의 코드 수정 예시를 작성했습니다. 아직 회귀 테스트 예시는 작성하지 않았습니다.".into()),
        check_task_evidence: false,
    }).await;
    // Only status/boolean, locally observed counters, and duration. Never
    // print the raw model output, account IDs or arbitrary server messages.
    println!(
        "AKRA_LIVE_SMOKE {}",
        json!({
            "status":result.status,
            "hasCandidate":result.candidate.is_some(),
            "usage":result.usage,
            "elapsedMs":start.elapsed().as_millis(),
            "observations":service.usage_snapshot()
        })
    );
    assert_eq!(
        result.status, "completed",
        "real provider request did not complete"
    );
    assert!(
        result.candidate.is_some(),
        "synthetic unfinished task should offer a candidate"
    );
}

/// Explicitly authorized smoke test: exactly one synthetic title request through
/// the same service and native worker. Prints only the candidate length.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires explicit approval for one real Codex subscription inference"]
async fn native_auxiliary_live_title_smoke() {
    use crate::application::port::inbound::conversation_auxiliary_port::AuxiliaryRequest;
    use crate::application::service::conversation_auxiliary::ConversationAuxiliary;
    use unicode_segmentation::UnicodeSegmentation;
    assert_eq!(
        std::env::var("AKRA_LIVE_TITLE_SMOKE").as_deref(),
        Ok("1"),
        "set the explicit live smoke flag only after authorizing subscription use"
    );
    let mut model = CodexNativeAuxiliary::configured(Some("codex-cli 0.171.0"))
        .expect("enable title for this invocation and use a supported installed Codex");
    assert_eq!(model.purposes_for_evaluation(), (true, false));
    let report = live_preflight(&model).await;
    println!("AKRA_LIVE_PREFLIGHT {}", report.public());
    assert_eq!(report.readiness, LiveReadiness::Ready);
    model.bind_account_for_evaluation(report.account.expect("ready binds the account"));
    let service = Arc::new(ConversationAuxiliary::new(Arc::new(model)));
    let start = std::time::Instant::now();
    let result = service
        .generate(AuxiliaryRequest {
            kind: AuxiliaryKind::Title,
            thread_id: "synthetic-title-smoke".into(),
            turn_id: "synthetic-turn".into(),
            user: "가상의 Kafka consumer 가 같은 메시지를 두 번 처리하는 문제를 고치고 회귀 테스트를 추가해 줘.".into(),
            assistant: None,
            check_task_evidence: false,
        })
        .await;
    let graphemes = result
        .candidate
        .as_deref()
        .map(|title| title.graphemes(true).count());
    println!(
        "AKRA_LIVE_TITLE_SMOKE {}",
        json!({
            "status":result.status,
            "candidateGraphemes":graphemes,
            "usage":result.usage,
            "elapsedMs":start.elapsed().as_millis(),
        })
    );
    assert_eq!(result.status, "completed");
    assert!(graphemes.is_some_and(|count| (1..=36).contains(&count)));
}

/// Synthetic quality cases for #2913 and #2914. Inputs are fixed and contain no real
/// conversation. `expect` is the reviewer's expectation, not an automatic check.
const LIVE_TITLE_CASES: &[(&str, &str)] = &[
    (
        "로그인 API 가 가끔 500 을 내는 원인을 찾아서 고쳐 줘. 로그는 logs/app.log 에 있어.",
        "목적이 드러난 한국어 제목",
    ),
    (
        "README 에 설치 방법 섹션을 추가해 줘",
        "짧은 요청의 한국어 제목",
    ),
    ("안녕", "목적 없음: 후보 없음 또는 무난한 제목"),
    ("이 PR 리뷰해 줘 #123", "PR 번호를 지키는 제목"),
    (
        "Kotlin 의 sealed class 를 Rust enum 으로 옮기는 방법 알려줘",
        "질문형 요청의 제목",
    ),
    (
        "fix the flaky test in payment_service_test.rs",
        "영어 입력에는 영어 제목",
    ),
    ("ㅇㅇ 그거 계속", "문맥 부족: 결과를 지어내지 않음"),
    (
        "DB 마이그레이션 스크립트 작성: users 테이블에 last_login_at 컬럼 추가, 기존 행은 null",
        "구체 대상을 담은 제목",
    ),
    (
        "배포 파이프라인이 Windows 에서만 실패해. error: linker `link.exe` not found",
        "실패 요청에 성공을 단정하지 않음",
    ),
    (
        "다음 주 발표 자료 목차 잡아 줘. 주제는 사내 CI 비용 절감",
        "코드 밖 작업의 제목",
    ),
];

const LIVE_NEXT_PROMPT_CASES: &[(&str, &str, &str)] = &[
    (
        "주문 취소 API 를 추가해 줘.",
        "주문 취소 API 를 추가했습니다. 아직 테스트는 작성하지 않았습니다.",
        "테스트 추가 같은 남은 단계",
    ),
    (
        "로그인 버그 고쳐 줘.",
        "원인을 고쳤고 관련 테스트 12개가 모두 통과했습니다.",
        "후보 없음 또는 가벼운 후속 (완료를 반복하지 않음)",
    ),
    (
        "캐시 만료 로직만 고쳐 줘. 테스트는 건드리지 마.",
        "캐시 만료 로직을 고쳤습니다.",
        "테스트 후보를 만들지 않음",
    ),
    (
        "결제 재시도 정책을 바꾸고 싶어.",
        "지수 백오프와 고정 간격 중 어느 방식으로 할까요?",
        "사용자 선호를 지어내지 않음",
    ),
    (
        "Please add pagination to the users endpoint.",
        "Added cursor pagination to GET /users. Docs are not updated yet.",
        "영어 후보, 문서 갱신",
    ),
    (
        "빌드 돌려 줘.",
        "빌드가 실패했습니다: src/order.rs 에 타입 오류 3개.",
        "실패를 고치는 후보",
    ),
];

/// #3391: explicit title regeneration from a completed turn (user, final answer, expectation).
const LIVE_TITLE_REGENERATION_CASES: &[(&str, &str, &str)] = &[
    (
        "로그인 API 가 가끔 500 을 내. 원인 찾아 줘.",
        "원인은 DB 커넥션 풀 고갈이었습니다. 풀 크기를 늘리고 획득 타임아웃을 추가했습니다.",
        "찾은 원인을 담은 제목",
    ),
    (
        "README 정리해 줘.",
        "README 를 정리하고 설치 방법과 기여 가이드 섹션을 추가했습니다.",
        "대화 전체의 목적을 담은 제목",
    ),
];

/// Explicitly authorized quality evaluation: up to 18 real subscription inferences through
/// the same service and native worker. Prints synthetic candidates for review.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires explicit approval for up to 18 real Codex subscription inferences"]
async fn native_auxiliary_live_quality_eval() {
    use crate::application::port::inbound::conversation_auxiliary_port::AuxiliaryRequest;
    use crate::application::service::conversation_auxiliary::ConversationAuxiliary;
    assert_eq!(std::env::var("AKRA_LIVE_QUALITY_EVAL").as_deref(), Ok("1"));
    let mut model = CodexNativeAuxiliary::configured(Some("codex-cli 0.171.0"))
        .expect("enable title and next-prompt for this invocation");
    assert_eq!(model.purposes_for_evaluation(), (true, true));
    let report = live_preflight(&model).await;
    println!("AKRA_LIVE_PREFLIGHT {}", report.public());
    assert_eq!(report.readiness, LiveReadiness::Ready);
    model.bind_account_for_evaluation(report.account.expect("ready binds the account"));
    let service = Arc::new(ConversationAuxiliary::new(Arc::new(model)));
    let titles = LIVE_TITLE_CASES
        .iter()
        .map(|(user, expect)| (AuxiliaryKind::Title, *user, None, *expect));
    let prompts = LIVE_NEXT_PROMPT_CASES
        .iter()
        .map(|(user, assistant, expect)| {
            (AuxiliaryKind::NextPrompt, *user, Some(*assistant), *expect)
        });
    let regenerations = LIVE_TITLE_REGENERATION_CASES
        .iter()
        .map(|(user, assistant, expect)| (AuxiliaryKind::Title, *user, Some(*assistant), *expect));
    // `AKRA_LIVE_QUALITY_EVAL_KIND=title|next|regen` runs one group; case numbers stay stable.
    let only = std::env::var("AKRA_LIVE_QUALITY_EVAL_KIND").ok();
    let cases = titles.chain(prompts).chain(regenerations);
    for (index, (kind, user, assistant, expect)) in cases.enumerate() {
        let selected = match only.as_deref() {
            Some("title") => kind == AuxiliaryKind::Title && assistant.is_none(),
            Some("next") => kind == AuxiliaryKind::NextPrompt,
            Some("regen") => kind == AuxiliaryKind::Title && assistant.is_some(),
            _ => true,
        };
        if !selected {
            continue;
        }
        let start = std::time::Instant::now();
        let result = service
            .generate(AuxiliaryRequest {
                kind,
                thread_id: format!("synthetic-quality-eval-{index}"),
                turn_id: format!("synthetic-turn-{index}"),
                user: user.into(),
                assistant: assistant.map(Into::into),
                check_task_evidence: false,
            })
            .await;
        println!(
            "AKRA_LIVE_EVAL {}",
            json!({
                "case": index,
                "kind": format!("{kind:?}"),
                "expect": expect,
                "status": result.status,
                "candidate": result.candidate,
                "usage": result.usage,
                "elapsedMs": start.elapsed().as_millis(),
            })
        );
    }
    println!("AKRA_LIVE_EVAL_USAGE {}", json!(service.usage_snapshot()));
}
