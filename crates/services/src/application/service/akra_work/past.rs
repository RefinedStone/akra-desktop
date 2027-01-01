//! 기획에 빌린 물음마다 빠진 답을 확인한다 (#4782).
use super::{AkraWorkStorePort, PastQuestion, PieceKind, Work, WorkStage, give_back, question_key};
use crate::application::port::inbound::project_context_port::ListResponse;
use crate::domain::akra_work::DecidedBy;
use crate::domain::project_context::{
    Piece, ReadPiece, SourceKind,
    locked_names::LockedNames,
    rules::{AllowedProjects, mentions_name, unmarked},
};
use std::collections::BTreeSet;

/// 검색 밖에 남은 결정이 없으면 다른 글이 잘려도 괜찮다. 결정이 남았다면 같은 기획에서
/// 따로 정한 물음임을 장부로 확인한다. 검색 밖의 답을 보충하거나 글을 건네지 않는다.
pub(super) fn all_answers_shown(
    questions: &[PastQuestion],
    ledger: &dyn AkraWorkStorePort,
    listed: &ListResponse,
    allowed: &AllowedProjects<'_>,
    names: &LockedNames,
) -> Vec<bool> {
    let given: BTreeSet<_> = questions
        .iter()
        .flat_map(|q| &q.answers)
        .map(|a| (&a.piece.project_id, &a.piece.piece_id))
        .collect();
    let mut missing = listed
        .pieces
        .iter()
        .map(|row| &row.piece)
        .filter(|piece| {
            piece.kind == PieceKind::Decision
                && piece.covered_by.is_none()
                && allowed.shows(&piece.project_id, &piece.id)
                && !given.contains(&(&piece.project_id, &piece.id))
        })
        .peekable();
    let Some(first) = missing.peek() else {
        return vec![true; questions.len()];
    };
    let Some(work) = prior_plan(first, questions, ledger, listed) else {
        return vec![false; questions.len()];
    };
    let owner = &first.project_id;
    let verified = |piece: &ReadPiece| &piece.project_id == owner && from_plan(&work, piece);
    let mut clear: Vec<_> = questions
        .iter()
        .map(|q| q.answers.iter().all(|a| verified(&a.piece)))
        .collect();
    let keys: Vec<_> = questions.iter().map(|q| question_key(&q.ask)).collect();
    for piece in missing {
        let other = question_key(&names.mask(piece.ask.as_deref().unwrap_or_default()));
        if other.is_empty() || !verified(&ReadPiece::from(piece)) {
            return vec![false; questions.len()];
        }
        for ((key, question), safe) in keys.iter().zip(questions).zip(&mut clear) {
            if *safe
                && (may_overlap(key, &other)
                    || question
                        .answers
                        .iter()
                        .any(|a| unmarked(&a.piece.piece_id) == unmarked(&piece.id)))
            {
                *safe = false;
            }
        }
    }
    clear
}

fn decision_id(piece_id: &str) -> Option<(&str, &str)> {
    unmarked(piece_id).split_once("/given/")
}

/// 보낸 결정과 같은 프로젝트와 작업 번호일 때만 그 장부를 한 번 읽는다.
fn prior_plan(
    missing: &Piece,
    questions: &[PastQuestion],
    ledger: &dyn AkraWorkStorePort,
    listed: &ListResponse,
) -> Option<Work> {
    let (id, _) = decision_id(&missing.id)?;
    let mut sent = questions.iter().flat_map(|q| &q.answers);
    if !sent.any(|a| {
        a.piece.project_id == missing.project_id
            && decision_id(&a.piece.piece_id).is_some_and(|(work, _)| work == id)
    }) {
        return None;
    }
    let work = ledger.work(id).ok()??;
    let project = give_back::project_of(&work, listed)?;
    // 프로젝트 세대를 적기 전의 일은 잊기 전 첫 세대에서만 쓴다.
    let same = work
        .project_id
        .as_ref()
        .map_or(project.generation == 0, |key| {
            key.id == project.id && key.generation == project.generation
        });
    (work.stage == WorkStage::Done && project.id == missing.project_id && same).then_some(work)
}

/// 번호 모양만 흉내 낸 조각, 고쳐진 문구, 잠겼거나 빌려 온 결정을 증거로 쓰지 않는다.
fn from_plan(work: &Work, piece: &ReadPiece) -> bool {
    let Some((owner, id)) = decision_id(&piece.piece_id) else {
        return false;
    };
    owner == work.id
        && work.decisions.iter().any(|decision| {
            decision.id == id
                && !decision.locked
                && decision.borrowed.is_none()
                && piece.ask.as_ref() == Some(&decision.ask)
                && Some(piece.text.as_str()) == decision.answer.as_deref().map(str::trim)
                && matches!(
                    (decision.by, piece.source_kind),
                    (DecidedBy::Person, SourceKind::Said) | (DecidedBy::Research, SourceKind::File)
                )
        })
}

/// 서로 다른 결정 번호라도 같은 물음의 재진술일 수 있다. 조사와 어미가 바뀐 경우를
/// 포함해 낱말이나 한글 두 글자가 겹치면 사람이 고른다. 이 검사는 빌리기를 막을 때만 쓴다.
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
    let a = compact(one);
    let b = compact(other);
    a == b
        || overlaps(one, other)
        || overlaps(other, one)
        || a.chars().zip(a.chars().skip(1)).any(|(x, y)| {
            ('가'..='힣').contains(&x)
                && ('가'..='힣').contains(&y)
                && b.contains(&format!("{x}{y}"))
        })
}
