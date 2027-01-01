//! 모델은 번호를 세지 않는다. 말의 앞뒤, 같은 글이 나온 순서와 빠진 절은 코드가 지킨다.
use super::*;
use crate::domain::project_context::{
    locked_names::LockedNames,
    rules::{may_lend, project_at, rank},
};

#[derive(Debug, Clone)]
pub(super) struct Clause {
    pub part: SpeechPart,
    pub said_at: i64,
    pub previous: Option<String>,
    pub named: Vec<String>,
    pub current: Option<String>,
    pub locked: Option<String>,
    pub protected: bool,
}

const CONNECTORS: &[&str] = &["그리고 ", "그런데 ", "그다음 ", "또 ", "and ", "then "];

/// 따옴표와 괄호 안의 구두점은 절의 끝이 아니다. 인용이 닫히지 않아도 안쪽을 따로 보내지 않는다.
fn slices(text: &str) -> Vec<&str> {
    let mut start = 0;
    let mut result = vec![];
    let mut expected = Vec::new();
    let mut escaped = false;
    let mut take = |end| {
        let mut clause = text[start..end].trim();
        start = end;
        for prefix in CONNECTORS {
            clause = clause.strip_prefix(prefix).unwrap_or(clause).trim_start();
        }
        if !clause.is_empty() && !matches!(clause, "그리고" | "또" | "and" | "then") {
            result.push(clause);
        }
    };
    for (i, c) in text.char_indices() {
        let end = i + c.len_utf8();
        if escaped {
            escaped = false;
            continue;
        }
        if c == '\\' {
            escaped = true;
            continue;
        }
        if expected.last() == Some(&c) {
            expected.pop();
            continue;
        }
        let close = match c {
            '“' => Some('”'),
            '‘' => Some('’'),
            '「' => Some('」'),
            '『' => Some('』'),
            '(' => Some(')'),
            '[' => Some(']'),
            '"' | '`' => Some(c),
            '\'' if !text[..i].ends_with(char::is_alphanumeric) => Some(c),
            _ => None,
        };
        if let Some(close) = close {
            expected.push(close);
            continue;
        }
        if !expected.is_empty() {
            continue;
        }
        let rest = &text[end..];
        if matches!(c, '\n' | ';' | '。' | '！' | '？')
            || (matches!(c, '.' | '!' | '?' | ',')
                && (rest.is_empty() || rest.starts_with(char::is_whitespace)))
            || (c.is_whitespace() && CONNECTORS.iter().any(|word| rest.starts_with(word)))
        {
            take(end);
        }
    }
    take(text.len());
    if result.is_empty() {
        result.push(text);
    }
    result
}

/// 분명한 대상 정정만 안내로 바꾼다. 문장 전체를 맞춰서 인용, 물음, 금지, 새 부탁은 끌어오지 않는다.
pub(super) fn corrects_project(text: &str) -> bool {
    let words = text
        .trim_end_matches(['.', '!', '。', '！', ','])
        .trim_end();
    let words = ["아니 ", "아니,", "아니요,"]
        .iter()
        .find_map(|prefix| words.strip_prefix(prefix))
        .unwrap_or(words)
        .trim_start();
    let Some(rest) = ["그건 ", "그거 ", "그 일은 ", "그것은 "]
        .iter()
        .find_map(|prefix| words.strip_prefix(prefix))
        .and_then(|it| it.trim_start().strip_prefix("다른 프로젝트"))
    else {
        return false;
    };
    matches!(
        rest,
        "" | "야" | "예요" | "입니다" | "의 일이야" | "의 일입니다"
    )
}

/// 앞 프로젝트를 금지한 뒤에 정정을 부탁할 수 있다. 뒷부분도 금지하거나 인용하면 안내하지 않는다.
pub(super) fn redirects(text: &str) -> bool {
    !quoted(text)
        && text.rsplit_once("말고").is_some_and(|(_, after)| {
            !negative(after)
                && !conditional(after)
                && (after.contains("고쳐 맡")
                    || after.contains("고쳐맡")
                    || (after.contains("다른 프로젝트") && after.contains("옮겨")))
        })
}

/// 같은 입력에서 원문과 번호를 대조한 절들이다. 쉼표 앞의 ‘아니’도 바로 뒤가 정정일 때만 함께 안내한다.
/// 후속 ‘네’가 화면에 나오지도 않은 기록 선택 물음으로 이어지지 않도록 기억하기 전에 처리한다.
pub(super) fn corrections(turns: &mut BTreeMap<PartId, Turn>) {
    let mut prefix: Option<(&PartId, &mut Turn)> = None;
    for (id, turn) in turns {
        if turn.action == Action::Correct
            && (quoted(&turn.text) || (negative(&turn.text) && !redirects(&turn.text)))
        {
            turn.action = Action::Skip;
        } else if turn.action == Action::Correct
            && turn.text.ends_with(['?', '？'])
            && !request(&turn.text)
            && !redirects(&turn.text)
        {
            turn.action = Action::Ask;
        } else if corrects_project(&turn.text) || redirects(&turn.text) {
            turn.action = Action::Correct;
            if let Some((before, no)) = prefix.take()
                && before.number == id.number
                && before.order + 1 == id.order
            {
                no.action = Action::Correct;
            }
        }
        prefix = matches!(turn.text.as_str(), "아니," | "아니요,").then_some((id, turn));
    }
}

pub(super) fn shared(text: &str) -> bool {
    let lower = text.to_lowercase();
    [
        "둘 다",
        "둘다",
        "셋 다",
        "셋다",
        "넷 다",
        "모두 ",
        "모든 프로젝트",
        "양쪽",
        "공통",
        "both ",
        "for all ",
    ]
    .iter()
    .any(|prefix| lower.starts_with(prefix))
}

pub(super) fn negative(text: &str) -> bool {
    let lower = text.to_lowercase();
    [
        "안 돼",
        "안돼",
        "안 됩",
        "안됩",
        "안 된다",
        "안된다",
        "안 되는",
        "안되는",
        "안 해",
        "안해",
        "절대로",
        "말아 줘",
        "말아줘",
        "금한다",
        "해서는 안",
        "않도록",
        "지 않",
        "지않",
        "지는 마",
        "지는 말",
        "지 마",
        "지마",
        "하지 말",
        "지 말",
        "지말",
        "하지 않",
        "말고",
        "금지",
        "건드리지",
        "빼 줘",
        "빼줘",
        "don't ",
        "do not ",
        "never ",
        "must not ",
    ]
    .iter()
    .any(|word| lower.contains(word))
}

/// 다른 절에서 지켜야 할 선행 조건일 수 있다. 이번 절 전체에 담기지 않으면 대상부터 확인한다.
pub(super) fn conditional(text: &str) -> bool {
    let lower = text.to_lowercase();
    // "only after"는 조건이지만 "read-only mode"의 only는 단어의 일부다.
    const CONDITIONS: &[&str] = &[
        "if", "unless", "only", "after", "before", "until", "provided", "once", "when",
    ];
    if lower
        .split(|c: char| !c.is_alphanumeric() && c != '-' && c != '_')
        .any(|word| CONDITIONS.contains(&word))
    {
        return true;
    }
    [
        "조건",
        "만약",
        "승인",
        "허락",
        "확인 후",
        "한 뒤",
        "은 뒤",
        "된 뒤",
        "뒤에",
        "전에",
        "전까",
        "후에",
        "이후",
        "일 때",
        "할 때",
        "때만",
        "경우",
        "한해서",
        "있으면",
        "없으면",
        "되면",
        "해야만",
        "끝나면",
        "마치면",
    ]
    .iter()
    .any(|marker| lower.contains(marker))
}

pub(super) fn quoted(text: &str) -> bool {
    let lower = text.to_lowercase();
    [
        "라고 했",
        "라고 하",
        "라고 말",
        "다고 했",
        "라던데",
        " said ",
        " told ",
        "인용",
    ]
    .iter()
    .any(|word| lower.contains(word))
        || text.contains(['"', '\'', '“', '”', '‘', '’', '「', '『', '`'])
}

pub(super) fn asks_status(lower: &str) -> bool {
    [
        "어디까지",
        "됐어",
        "진행 상황",
        "어떻게 됐",
        "정했",
        "뭐였",
        "what is",
        "status of",
    ]
    .iter()
    .any(|word| lower.contains(word))
}

/// 질문과 인용은 후보를 골라도 실행할 일이 되지 않는다. 표지에 프로젝트 이름이
/// 있는 것만으로는 부족하다. 불분명하면 새로 맡길 내용을 다시 묻는다.
pub(super) fn request(text: &str) -> bool {
    let lower = text.to_lowercase();
    !quoted(text)
        && !negative(text)
        && !shared(text)
        && !asks_status(&lower)
        && [
            "해 줘",
            "써 줘",
            "써줘",
            "작성해",
            "그려 줘",
            "손봐",
            "손보",
            "해줘",
            "주세요",
            "해 주",
            "해주",
            "해 봐",
            "부탁",
            "만들",
            "만드",
            "넣어",
            "넣고",
            "고쳐",
            "고치",
            "추가",
            "바꿔",
            "바꾸",
            "수정",
            "구현",
            "옮겨",
            "진행해",
            "달아",
            "붙여",
            "지워",
            "삭제",
            "빼고",
            "해결",
            "정리해",
            "개선",
            "설계",
            "연결해",
            "적용",
            "빼줘",
            "띄워",
            "보여줘",
            "fix ",
            "add ",
            "create ",
            "change ",
            "update ",
            "make ",
            "build ",
            "implement ",
            "remove ",
            "move ",
            "please ",
        ]
        .iter()
        .any(|word| lower.contains(word))
}

/// 알 수 없는 다른 이름을 말했을 때 열린 폴더를 쓰지 않는다.
pub(super) fn local(text: &str) -> bool {
    let lower = text.to_lowercase();
    [
        "여기",
        "지금 연",
        "열린 폴더",
        "이 폴더",
        "이 프로젝트",
        "이 저장소",
        "this repo",
        "this project",
        "here ",
    ]
    .iter()
    .any(|prefix| lower.starts_with(prefix))
}

pub(super) fn points(text: &str) -> bool {
    [
        "그거",
        "그 일",
        "그곳",
        "거기",
        "이어서",
        "방금",
        "그 프로젝트",
        "그쪽",
        "그걸",
    ]
    .iter()
    .any(|s| text.contains(s))
}

pub(super) fn whole(said: &Said) -> Clause {
    Clause {
        part: crate::domain::akra_work::speech::legacy_part(said, None),
        said_at: said.at,
        previous: None,
        named: vec![],
        current: None,
        locked: None,
        protected: true,
    }
}

fn one_name(known: &[Project], ids: &[String], text: &str) -> bool {
    let text = text.to_lowercase();
    let mut candidates = known.iter().filter(|p| ids.contains(&p.id));
    let names = |p: &Project| {
        std::iter::once(&p.name)
            .chain(&p.aliases)
            .map(|name| name.trim().to_lowercase())
            .filter(|name| !name.is_empty() && text.contains(name))
            .collect::<BTreeSet<_>>()
    };
    let Some(first) = candidates.next() else {
        return false;
    };
    let names_used = names(first);
    !names_used.is_empty() && candidates.all(|p| names(p) == names_used)
}

pub(super) fn split(said: &Said, known: &[Project]) -> Vec<Clause> {
    let current =
        project_at(known, &said.workspace.iter().collect::<Vec<_>>()).map(|p| p.id.clone());
    let allowed = may_lend(known, None, &[]);
    let hidden: Vec<_> = known
        .iter()
        .filter(|p| p.locked)
        .map(|p| (&p.id, LockedNames::new([p], None, &[])))
        .collect();
    let named = |text: &str| {
        // 찾기의 순위는 그대로 둔다. "여기에만"처럼 겹친 조사는 마지막 조사만
        // 떼어 한 번 더 확인한다. 원래 이름과 다르게 잡히면 둘을 모두 남긴다.
        let mut ids: Vec<_> = rank(&allowed, text, &[])
            .into_candidates()
            .into_iter()
            .map(|p| p.project_id)
            .collect();
        if text.contains("에만") || text.contains("에서만") || text.contains("로만") {
            let words = text
                .split_whitespace()
                .map(|word| {
                    if word.ends_with("에만") || word.ends_with("에서만") || word.ends_with("로만")
                    {
                        word.strip_suffix('만').unwrap_or(word)
                    } else {
                        word
                    }
                })
                .collect::<Vec<_>>()
                .join(" ");
            for p in rank(&allowed, &words, &[]).into_candidates() {
                if !ids.contains(&p.project_id) {
                    ids.push(p.project_id);
                }
            }
        }
        ids
    };
    let mentioned = |text: &str| {
        !named(text).is_empty() || hidden.iter().any(|(_, mask)| mask.mask(text) != text)
    };
    let mut parts = vec![];
    for slice in slices(&said.text) {
        if parts.len() >= 64 {
            return vec![whole(said)];
        }
        // "가에는 검색을 넣고 나에는 결제를 넣어 줘"처럼 쉼표 없이 이어진 독립된 절.
        let mut pending = slice;
        while let Some((i, _)) = pending.match_indices("고 ").find(|(i, _)| {
            let (left, right) = pending.split_at(i + "고".len());
            !negative(left) && !quoted(pending) && mentioned(left) && mentioned(right)
        }) {
            if parts.len() >= 63 {
                return vec![whole(said)];
            }
            let (left, right) = pending.split_at(i + "고".len());
            parts.push(left.trim());
            pending = right.trim_start();
        }
        parts.push(pending);
    }
    parts
        .into_iter()
        .enumerate()
        .map(|(order, text)| {
            let index = text.as_ptr() as usize - said.text.as_ptr() as usize;
            let occurrence = said.text[..index].matches(text).count() + 1;
            let mut ids = named(text);
            let masked: Vec<_> = hidden
                .iter()
                .filter(|(_, mask)| mask.mask(text) != text)
                .map(|(id, _)| (*id).clone())
                .collect();
            // 이름이 같은 후보는 되묻는다. 다른 두 이름을 떼지 못하면 어느 쪽에도 보내지 않는다.
            let protected = (!masked.is_empty() && (!ids.is_empty() || masked.len() != 1))
                || (ids.len() > 1 && !one_name(known, &ids, text));
            let locked = if masked.is_empty() && ids.is_empty() {
                current
                    .as_ref()
                    .filter(|id| hidden.iter().any(|(locked, _)| locked == id))
                    .cloned()
            } else {
                masked.first().cloned()
            };
            ids.extend(masked);
            let part = SpeechPart {
                id: PartId {
                    number: said.number,
                    order: (order + 1) as u32,
                },
                version: 1,
                text: text.into(),
                occurrence: occurrence as u32,
                project: None,
                work_id: None,
                state: PartState::Unheard,
                candidates: vec![],
            };
            Clause {
                part,
                said_at: said.at,
                previous: None,
                named: ids,
                locked,
                current: current.clone(),
                protected,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_quote_and_the_negative_inside_a_clause_cannot_be_promoted() {
        assert_eq!(
            slices("키캡은 ‘이것도. 지워 줘’라고 했다. 그리고 창은 고치지 마. 창은 고치지 마."),
            [
                "키캡은 ‘이것도. 지워 줘’라고 했다.",
                "창은 고치지 마.",
                "창은 고치지 마."
            ]
        );
        assert!(negative("바꾸지 말아 줘."));
        assert!(quoted("‘넣어 줘’라고 한다."));
        assert!(shared("둘 다 합치지는 마."));
    }
}
