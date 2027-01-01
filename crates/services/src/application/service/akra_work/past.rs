//! 기획에 빌린 물음마다 빠진 답을 확인한다 (#4782).
use super::{PastQuestion, PieceKind, question_key};
use crate::application::port::inbound::project_context_port::ListResponse;
use crate::domain::project_context::{
    locked_names::LockedNames,
    rules::{AllowedProjects, mentions_name},
};
use std::collections::BTreeSet;

/// 목록은 검색 상한과 무관하게 현재 조각을 모두 준다. 그중 기획이 읽지 못하는 것은
/// 물음을 대조하기 전에 뺀다. 검색 밖에서 답을 보충하거나 글을 건네지 않는다.
pub(super) fn all_answers_shown(
    questions: &[PastQuestion],
    listed: &ListResponse,
    allowed: &AllowedProjects<'_>,
    names: &LockedNames,
) -> Vec<bool> {
    let given: BTreeSet<_> = questions
        .iter()
        .flat_map(|q| &q.answers)
        .map(|a| (&a.piece.project_id, &a.piece.piece_id))
        .collect();
    let missing = listed.pieces.iter().map(|row| &row.piece).filter(|piece| {
        piece.kind == PieceKind::Decision
            && piece.covered_by.is_none()
            && allowed.shows(&piece.project_id, &piece.id)
            && !given.contains(&(&piece.project_id, &piece.id))
    });
    let keys: Vec<_> = questions.iter().map(|q| question_key(&q.ask)).collect();
    let mut complete = vec![true; questions.len()];
    for piece in missing {
        let Some(ask) = &piece.ask else {
            return vec![false; questions.len()];
        };
        let other = question_key(&names.mask(ask));
        if other.is_empty() {
            return vec![false; questions.len()];
        }
        for (key, clear) in keys.iter().zip(&mut complete) {
            if *clear && may_overlap(key, &other) {
                *clear = false;
            }
        }
    }
    complete
}

/// 같은 물음과 낱말이 겹쳐 재진술일 수 있는 물음은 사람에게 남긴다.
/// 이 검사는 빌리기를 막을 때만 쓴다. 서로 다른 물음의 답을 합치지 않는다.
fn may_overlap(one: &str, other: &str) -> bool {
    let overlaps = |ask: &str, target: &str| {
        ask.split_whitespace()
            .any(|word| mentions_name(target, word))
    };
    let compact = |text: &str| {
        text.chars()
            .filter(|c| c.is_alphanumeric())
            .collect::<String>()
    };
    compact(one) == compact(other) || overlaps(one, other) || overlaps(other, one)
}
