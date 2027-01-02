//! Identify code lookups separately from product choices. A question id is a
//! presentation hint, never permission to send, spend, merge or change a setting.
use crate::domain::akra_work::{Work, WorkStage};

pub(super) fn pending(work: &Work) -> Vec<String> {
    if work.stage != WorkStage::Deciding {
        return Vec::new();
    }
    work.questions
        .iter()
        .filter_map(|q| {
            let id = q.decision_id.as_ref()?;
            let d = work.decisions.iter().find(|d| &d.id == id)?;
            (d.answer.is_none()
                && !d.locked
                && d.borrowed.is_none()
                && q.options.is_empty()
                && q.text == d.ask
                && legacy_lookup(&q.text))
            .then(|| q.id.clone())
        })
        .collect()
}

// Legacy rows sometimes chain two code facts. This hint only folds the
// row. It never changes the ledger or enables automatic delegation.
fn legacy_lookup(text: &str) -> bool {
    let mut questions = text.trim().trim_end_matches(['?', '？']).split(['?', '？']);
    lookup(questions.next().unwrap_or_default())
        && questions.all(|part| {
            // A follow-up may omit the symbol, but must still concern code.
            lookup(part)
                || (["오류", "실패", "시험", "반환"]
                    .iter()
                    .any(|term| part.contains(term))
                    && classify(part, true))
        })
}

pub(super) fn lookup(text: &str) -> bool {
    classify(text, false)
}

fn classify(text: &str, follows_symbol: bool) -> bool {
    let text = text.trim().to_ascii_lowercase();
    // A mixed request must not inherit the classification of its first clause.
    let question = text.trim_end_matches(['?', '？']);
    if question.contains(['?', '？', '!', ';', '\n', '。']) || question.contains(". ") {
        return false;
    }
    let has = |words: &[&str]| words.iter().any(|word| text.contains(word));
    if has(&[
        "허용",
        "허락",
        "승인",
        "동의",
        "권한",
        "보내",
        "전송",
        "공유할",
        "병합",
        "배포",
        "예산",
        "비용",
        "요금",
        "삭제",
        "변경",
        "선택",
        "할까요",
        "할까",
        "원하",
        "할지",
        "해야 할",
        "approve",
        "permission",
        "allow",
        "consent",
        "merge",
        "deploy",
        "delete",
        "should ",
        "would ",
        "can we",
        "budget",
        "cost",
        "choose",
        "send ",
        "enable ",
        " or ",
        " and ",
        "want ",
        "prefer",
        "retention",
        "기간",
        "보관",
        "또는",
        "아니면",
    ]) {
        return false;
    }
    // Only existing implementation facts. A product name or a snake_case
    // preference alone is not evidence that an operator can be skipped.
    let code = follows_symbol
        || has(&[
            "::",
            ".rs",
            ".tsx",
            ".ts ",
            ".py ",
            "함수",
            "모듈",
            "호출 경로",
            "반환값",
            "구현부",
            "구현 파일",
            "코드 위치",
            "function ",
            "method ",
            "call site",
            "stack trace",
            "defined in",
        ])
        || (has(&[
            "호출",
            "구현",
            "코드",
            "오류",
            "읽기",
            "defined",
            "called",
            "implemented",
        ]) && text.split_whitespace().any(|word| {
            word.split_once('_')
                .is_some_and(|(a, b)| !a.is_empty() && !b.is_empty())
        }));
    let factual = text.trim_end_matches(['?', '？']);
    code && ([
        "있는가",
        "인가",
        "하는가",
        "되는가",
        "읽는가",
        "어디",
        "어디에 있나요",
        "어디인가요",
        "있나요",
        "정의되어 있습니까",
    ]
    .iter()
    .any(|end| factual.ends_with(end))
        || ((factual.starts_with("where is ") || factual.starts_with("where are "))
            && [
                " defined",
                " implemented",
                " called",
                " located",
                " declared",
            ]
            .iter()
            .any(|end| factual.ends_with(end))))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn mixed_legacy_requests_are_only_folded_when_every_part_is_technical() {
        let facts = "설정을 읽는 함수가 있는가? 오류를 어느 단계에서 구분하는가?";
        assert!(legacy_lookup(facts));
        assert!(!lookup(facts));
        assert!(!legacy_lookup(
            "Where is read_config defined? Do you want retention?"
        ));
    }

    #[test]
    fn implementation_questions_only() {
        for text in [
            "review_repository와 run_gh_api의 호출 경로는 어디인가?",
            "해당 오류를 구분할 수 있는 기존 함수나 시험이 있는가?",
            "Where is read_config defined?",
        ] {
            assert!(lookup(text), "{text}");
        }
        for text in [
            "Where is read_config defined? Do you want a 30-day or 90-day retention period?",
            "어느 함수에서 읽는가? 저장 기간은 며칠인가?",
            "기록은 어디에 표시하나요?",
            "user_id를 어느 메뉴에 표시할까요?",
            "어느 함수에서 처리하시겠습니까?",
            "코드 위치를 어디로 변경할까요?",
            "run_gh_api는 어느 권한이 필요한가?",
            "Where should we deploy my_app?",
            "어느 함수에서 외부 전송을 허용하나요?",
            "PR을 병합할까요?",
        ] {
            assert!(!lookup(text), "{text}");
        }
    }
}
