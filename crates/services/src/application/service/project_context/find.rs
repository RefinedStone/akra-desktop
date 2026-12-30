//! M7. 허용 목록을 먼저 정하고 같은 범위에서만 후보와 읽을 글을 고른다.
use super::pieces::{ProjectContextService, refused, storage};
use crate::application::port::inbound::project_context_port::*;
use crate::application::port::outbound::project_context_store_port::ProjectGeneration;
use crate::application::port::outbound::talk_index_port::{TalkMatch, TalkSearch};
use crate::domain::project_context::{rules, *};
use std::collections::BTreeSet;

const CARD_CHARS: usize = 500;
const EXCERPT_CHARS: usize = 400;

fn allowed<'a>(
    projects: &'a [Project],
    current: Option<&str>,
    granted: &[String],
    recipient: ContextRecipient,
) -> rules::AllowedProjects<'a> {
    // 밖으로 보낼 때는 지금 프로젝트라는 예외가 없다.
    let local = match recipient {
        ContextRecipient::Local => current,
        ContextRecipient::Dot => None,
    };
    rules::may_lend(projects, local, granted)
}

pub(super) fn find(
    service: &ProjectContextService,
    request: FindRequest,
) -> ContextResult<FindResponse> {
    let projects = service.store.projects().map_err(storage)?;
    let scope = allowed(
        &projects,
        request.current_project.as_deref(),
        &request.granted_projects,
        ContextRecipient::Local,
    );
    let ids = scope.ids();
    if ids.is_empty() {
        return Ok(FindResponse {
            has_locked: scope.has_locked,
            ..Default::default()
        });
    }
    let initial = rules::rank(&scope, &request.query, &[]);
    let terms = search_terms(&request, &projects, &initial);
    let mut pieces = service.store.pieces(&ids).map_err(storage)?;
    pieces.retain(|piece| {
        scope.contains(&piece.project_id)
            && piece.covered_by.is_none()
            && (piece.pinned || piece.kind == PieceKind::State || matches_terms(piece, &terms))
    });
    let first = Selection::new(initial, pieces);
    if terms.is_empty() || first.answered(&terms) {
        return first.response(service, &[], scope.has_locked);
    }

    let mut search = TalkSearch {
        allowed_projects: ids,
        terms,
        limit: rules::MAX_EXCERPTS,
        excerpt_chars: EXCERPT_CHARS,
    };
    let mut hits = service.index.find(&search).map_err(storage)?;
    let ranked = rank_hits(service, &scope, &request, &search, &hits)?;
    let selected = Selection::new(ranked, first.pieces);
    if selected.answered(&search.terms) {
        return selected.response(service, &[], scope.has_locked);
    }
    // 전체 허용 목록으로 찾은 열 자리가 다른 프로젝트로 찼을 수 있다.
    if hits.len() >= search.limit
        && hits
            .iter()
            .any(|h| !selected.ranked.contains(&h.excerpt.project_id))
    {
        search
            .allowed_projects
            .retain(|id| selected.ranked.contains(id));
        hits = service.index.find(&search).map_err(storage)?;
    }
    let excerpts = ranked_excerpts(hits, &selected.ranked);
    selected.response(service, &excerpts, scope.has_locked)
}

/// 토막 열 개를 한 프로젝트가 차지해도 그 다음 후보의 점수를 본다.
/// BM25를 서로 견줄 수 있도록 허용 목록과 검색어는 그대로 두고, 추가 조회는
/// 토막 본문 없이 순위에 필요한 결과 수만 늘린다.
fn rank_hits(
    service: &ProjectContextService,
    scope: &rules::AllowedProjects<'_>,
    request: &FindRequest,
    search: &TalkSearch,
    first: &[TalkMatch],
) -> ContextResult<rules::RankedProjects> {
    let current = request
        .current_project
        .as_deref()
        .filter(|id| scope.contains(id));
    let slots = (2 + usize::from(current.is_some())).min(search.allowed_projects.len());
    let mut probe = TalkSearch {
        excerpt_chars: 0,
        ..search.clone()
    };
    let mut more;
    let mut hits = first;
    loop {
        let scores: Vec<_> = hits
            .iter()
            .map(|hit| (hit.excerpt.project_id.as_str(), hit.score))
            .collect();
        let ranked = rules::rank(scope, &request.query, &scores);
        // 빈자리가 있는데도 점수를 받은 프로젝트가 후보에서 빠졌으면
        // M4가 명시한 이름·별명만 고른 것이다.
        if hits.len() < probe.limit
            || ranked.candidates().len() >= slots
            || scores.iter().any(|(id, _)| !ranked.contains(id))
        {
            return Ok(ranked);
        }
        probe.limit = probe.limit.saturating_mul(2);
        more = service.index.find(&probe).map_err(storage)?;
        hits = &more;
    }
}

fn search_terms(
    request: &FindRequest,
    projects: &[Project],
    ranked: &rules::RankedProjects,
) -> Vec<String> {
    let mut terms: Vec<_> = request
        .terms
        .iter()
        .map(|term| term.trim())
        .filter(|term| !term.is_empty())
        .map(str::to_lowercase)
        .collect();
    if terms.is_empty() {
        let query = request.query.trim().to_lowercase();
        let name_only = projects.iter().filter(|p| ranked.contains(&p.id)).any(|p| {
            std::iter::once(&p.name)
                .chain(&p.aliases)
                .any(|name| name.trim().to_lowercase() == query)
        });
        if !name_only {
            terms.extend(query.split_whitespace().map(str::to_owned));
        }
    }
    terms
}

fn matches_terms(piece: &Piece, terms: &[String]) -> bool {
    let text = piece.text.to_lowercase();
    let ask = piece.ask.as_deref().unwrap_or_default().to_lowercase();
    terms.is_empty()
        || terms
            .iter()
            .any(|term| text.contains(term) || ask.contains(term))
}

fn ranked_excerpts(mut hits: Vec<TalkMatch>, ranked: &rules::RankedProjects) -> Vec<TalkExcerpt> {
    hits.retain(|hit| ranked.contains(&hit.excerpt.project_id) && hit.score.is_finite());
    // 점수가 같으면 나중에 한 말이 먼저이다.
    let at = |hit: &TalkMatch| hit.excerpt.said_at.unwrap_or(hit.excerpt.seen_at);
    hits.sort_by(|a, b| b.score.total_cmp(&a.score).then(at(b).cmp(&at(a))));
    hits.into_iter().map(|hit| hit.excerpt).collect()
}

fn card(candidate: &ProjectCandidate, pieces: &[&Piece]) -> String {
    let mut text: String = candidate.name.chars().take(CARD_CHARS).collect();
    let mut remaining = CARD_CHARS - text.chars().count();
    for piece in pieces
        .iter()
        .filter(|piece| piece.project_id == candidate.project_id)
    {
        // 상태는 확인 표시가 있는 조각으로만 보낸다.
        if piece.kind == PieceKind::State {
            continue;
        }
        let length = 3 + piece.text.chars().count();
        if length > remaining {
            break;
        }
        text.push_str("\n- ");
        text.push_str(&piece.text);
        remaining -= length;
    }
    text
}

struct Selection {
    ranked: rules::RankedProjects,
    pieces: Vec<Piece>,
    cards: Vec<ProjectCard>,
}

impl Selection {
    fn new(ranked: rules::RankedProjects, mut pieces: Vec<Piece>) -> Self {
        // 같은 우선순위에서는 후보의 순서를 지킨다.
        pieces.sort_by_key(|piece| {
            ranked
                .candidates()
                .iter()
                .position(|c| c.project_id == piece.project_id)
        });
        let order = rules::rank_pieces(&ranked, &pieces);
        let cards = ranked
            .candidates()
            .iter()
            .map(|candidate| ProjectCard {
                project_id: candidate.project_id.clone(),
                text: card(candidate, &order),
            })
            .collect();
        Self {
            ranked,
            pieces,
            cards,
        }
    }

    fn limited<'a>(&'a self, excerpts: &'a [TalkExcerpt]) -> rules::LimitedContext<'a> {
        let cards: Vec<_> = self
            .cards
            .iter()
            .map(|c| rules::ProjectCard {
                project_id: &c.project_id,
                text: &c.text,
            })
            .collect();
        rules::limit_context(&self.ranked, &cards, &self.pieces, excerpts)
    }

    fn answered(&self, terms: &[String]) -> bool {
        // 실제로 돌려줄 조각에 검색어가 있어야 한다. 상한 밖의 글은 답이 될 수 없다.
        self.limited(&[])
            .pieces
            .iter()
            .any(|piece| matches_terms(piece, terms))
    }

    fn response(
        &self,
        service: &ProjectContextService,
        excerpts: &[TalkExcerpt],
        has_locked: bool,
    ) -> ContextResult<FindResponse> {
        let limited = self.limited(excerpts);
        let now = (service.inputs.now_ms)();
        let mut read = Vec::new();
        for piece in limited.pieces {
            read.push(snapshot(service, piece, now)?);
        }
        let cards = limited
            .cards
            .into_iter()
            .map(|c| ProjectCard {
                project_id: c.project_id.to_owned(),
                text: c.text.to_owned(),
            })
            .collect();
        Ok(FindResponse {
            cards,
            pieces: read,
            excerpts: limited.excerpts.into_iter().cloned().collect(),
            omitted: limited.omitted,
            has_locked,
            candidates: self.ranked.candidates().to_vec(),
        })
    }
}

fn snapshot(service: &ProjectContextService, piece: &Piece, now: i64) -> ContextResult<ReadPiece> {
    Ok(ReadPiece {
        status: service.freshness(piece, now)?,
        ..ReadPiece::from(piece)
    })
}

pub(super) fn lend(
    service: &ProjectContextService,
    request: LendRequest,
) -> ContextResult<LendResponse> {
    let projects = service.store.projects().map_err(storage)?;
    let scope = allowed(
        &projects,
        request.current_project.as_deref(),
        &request.granted_projects,
        request.recipient,
    );
    let mut seen = BTreeSet::new();
    let references: Vec<_> = request
        .pieces
        .iter()
        .filter(|r| scope.contains(&r.project_id) && seen.insert((&r.project_id, &r.piece_id)))
        .collect();
    if references.is_empty() {
        return Ok(LendResponse::default());
    }

    let saved = service
        .store
        .attempt_lends(std::slice::from_ref(&request.attempt_id))
        .map_err(storage)?;
    if saved.iter().any(|lend| lend.work_id != request.work_id) {
        return Err(refused("attempt_work_mismatch"));
    }
    let now = (service.inputs.now_ms)();
    let mut lends = Vec::new();
    let mut fresh = Vec::new();
    for reference in references {
        // 같은 시도의 재전송은 그때 적은 글을 돌려준다. 수정한 뒤의 글과 섞지 않는다.
        if let Some(prior) = saved.iter().find(|l| {
            l.piece.project_id == reference.project_id && l.piece.piece_id == reference.piece_id
        }) {
            lends.push(prior.clone());
            continue;
        }
        let piece = service.active(reference)?;
        let lend = Lend {
            work_id: request.work_id.clone(),
            attempt_id: request.attempt_id.clone(),
            piece: snapshot(service, &piece, now)?,
            at: now,
        };
        fresh.push(lend.clone());
        lends.push(lend);
    }
    if !fresh.is_empty() {
        let generations: Vec<_> = projects
            .iter()
            .filter(|p| fresh.iter().any(|l| l.piece.project_id == p.id))
            .map(|p| ProjectGeneration {
                project_id: p.id.clone(),
                generation: p.generation,
            })
            .collect();
        service
            .store
            .save_lends(&fresh, &generations)
            .map_err(storage)?;
    }
    Ok(LendResponse { lends })
}
