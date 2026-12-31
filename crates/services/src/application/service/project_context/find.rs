//! M7. 허용 목록을 먼저 정하고 같은 범위에서만 후보와 읽을 글을 고른다.
use super::pieces::{ProjectContextService, refused, storage};
use crate::application::port::inbound::project_context_port::*;
use crate::application::port::outbound::project_context_store_port::ProjectGeneration;
use crate::application::port::outbound::talk_index_port::{
    TalkKey, TalkMatch, TalkSearch, TalkTerm,
};
use crate::domain::project_context::{locked_names::LockedNames, rules, *};
use std::cell::LazyCell;
use std::collections::BTreeSet;

const CARD_CHARS: usize = 500;
const EXCERPT_CHARS: usize = 400;
/// 조각들에 없는 낱말이 맞은 낱말의 이만큼보다 드물면, 말투가 아니라 답하지 않은 다른 주제이다.
const TOPIC: f64 = 0.5;
/// 다시 찾을 때 열린 프로젝트의 말에서 따로 더하는 토막의 수이다. 이미 읽은 72개의 질문으로 골랐다 (#4567).
const FROM_CURRENT: usize = 5;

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
    let meaning = LazyCell::new(|| meaning(service, &request.query));
    search(service, &request, &meaning)?.response(service)
}

/// 글자 수를 세기 전에 고른 것이다. 고를 때는 원문을 보고, 고른 뒤에 가린다.
fn search(
    service: &ProjectContextService,
    request: &FindRequest,
    meaning: &LazyCell<Option<Vec<f32>>, impl FnOnce() -> Option<Vec<f32>>>,
) -> ContextResult<Selection> {
    Ok(select(service, request, meaning)?.hidden())
}

fn select(
    service: &ProjectContextService,
    request: &FindRequest,
    meaning: &LazyCell<Option<Vec<f32>>, impl FnOnce() -> Option<Vec<f32>>>,
) -> ContextResult<Selection> {
    let projects = service.store.projects().map_err(storage)?;
    let scope = allowed(
        &projects,
        request.current_project.as_deref(),
        &request.granted_projects,
        ContextRecipient::Local,
    );
    let ids = scope.ids();
    let initial = rules::rank(&scope, &request.query, &[]);
    let chosen =
        |ranked, pieces, weights: &Weights| Selection::new(ranked, pieces, weights, &scope);
    if ids.is_empty() {
        return Ok(chosen(initial, Vec::new(), &Weights(Vec::new())));
    }
    let terms = search_terms(request, &projects, &initial);
    let weights = Weights::new(service, &ids, &terms);
    let mut pieces = service.store.pieces(&ids).map_err(storage)?;
    pieces.retain(|piece| {
        scope.shows(&piece.project_id, &piece.id)
            && piece.covered_by.is_none()
            && (piece.pinned
                || piece.kind == PieceKind::State
                || weights.held_by(&words(piece)) > 0.0)
    });
    let first = chosen(initial, pieces, &weights);
    if terms.is_empty() || first.answered(&weights) {
        return Ok(first);
    }

    let mut search = TalkSearch {
        allowed_projects: ids,
        terms,
        meaning: LazyCell::force(meaning).clone(),
        talks: None,
        limit: rules::MAX_EXCERPTS,
        excerpt_chars: EXCERPT_CHARS,
    };
    let mut hits = service.index.find(&search).map_err(storage)?;
    let ranked = rank_hits(service, &scope, request, &search, &hits)?;
    let mut selected = chosen(ranked, first.pieces, &weights);
    if selected.answered(&weights) {
        return Ok(selected);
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
    selected.excerpts = ranked_excerpts(hits, &selected.ranked);
    Ok(selected)
}

/// 다시 들을 때이다. 처음 답에 토막을 두 번 더한다: 프로젝트를 줄이지 않은 순위에서, 그리고 처음에 찾은 대화 안에서.
/// 열린 프로젝트가 있으면 그 안의 순위에서 한 번 더 더한다. 앞의 것을 밀어내지 않게 글자 수를 따로 세고 맨 뒤에 둔다.
/// 허용 목록은 `find` 와 같다. 이미 준 말은 건너뛰고, 글자 수를 넘기면 더 짧은 뒤의 토막도 되살리지 않는다 (#4664).
/// 토막은 검색어로만 고른다. 조각은 처음에 준 것도 다시 준다: 첫 답이 그것으로 답했을 수 있고, 그 답은 버린다.
pub(super) fn find_more(
    service: &ProjectContextService,
    request: FindRequest,
) -> ContextResult<FindResponse> {
    let meaning = LazyCell::new(|| meaning(service, &request.query));
    let chosen = search(service, &request, &meaning)?;
    let mut response = chosen.response(service)?;
    let projects = service.store.projects().map_err(storage)?;
    let scope = allowed(
        &projects,
        request.current_project.as_deref(),
        &request.granted_projects,
        ContextRecipient::Local,
    );
    let named = rules::rank(&scope, &request.query, &[]);
    let allowed_projects = scope.ids();
    let terms = search_terms(&request, &projects, &named);
    if allowed_projects.is_empty() || terms.is_empty() {
        return Ok(response);
    }
    if !request.terms.is_empty() {
        let kept = service.store.pieces(&allowed_projects).map_err(storage)?;
        if !kept.is_empty() {
            let asked = FindRequest {
                terms: Vec::new(),
                ..request.clone()
            };
            let before = search(service, &asked, &meaning)?;
            add_pieces(service, &mut response, &chosen, &before)?;
        }
    }
    let mut search = TalkSearch {
        allowed_projects,
        terms,
        meaning: LazyCell::force(&meaning).clone(),
        talks: None,
        limit: 0,
        excerpt_chars: EXCERPT_CHARS,
    };
    let mut talks: Vec<TalkKey> = Vec::new();
    for excerpt in &response.excerpts {
        let talk = TalkKey {
            provider: excerpt.provider,
            source_id: excerpt.source_id.clone(),
        };
        if !talks.contains(&talk) {
            talks.push(talk);
        }
    }
    let same = |one: &TalkExcerpt, other: &TalkExcerpt| {
        (one.provider, &one.source_id, &one.item_id)
            == (other.provider, &other.source_id, &other.item_id)
    };
    let first = response.excerpts.len();
    let mut found = std::mem::take(&mut response.excerpts);
    for talks in [None, Some(talks)] {
        search.talks = talks;
        search.limit = found.len() + rules::MAX_EXCERPTS;
        let hits = service.index.find(&search).map_err(storage)?;
        let mut new: Vec<_> = hits.into_iter().map(|hit| hit.excerpt).collect();
        new.retain(|it| !found.iter().any(|old| same(old, it)));
        new.truncate(rules::MAX_EXCERPTS);
        hide(&mut new, &scope.locked_names);
        found.append(&mut new);
    }
    let mut used = 0;
    let fits = found.iter().take_while(|it| {
        used += it.text.chars().count() + 1;
        used <= rules::MAX_MORE_CHARS
    });
    let kept = fits.count().max(first);
    let left = found.split_off(kept);
    response.omitted += left.len() as u64;
    let current = request.current_project.filter(|id| scope.contains(id));
    if let Some(current) = current {
        search.allowed_projects = vec![current];
        search.talks = None;
        search.limit = found.len() + FROM_CURRENT;
        let hits = service.index.find(&search).map_err(storage)?;
        let mut new: Vec<_> = hits.into_iter().map(|hit| hit.excerpt).collect();
        new.retain(|it| !found.iter().any(|old| same(old, it)));
        new.truncate(FROM_CURRENT);
        hide(&mut new, &scope.locked_names);
        let back = left.iter();
        let back = back.filter(|it| new.iter().any(|new| same(it, new)));
        response.omitted -= back.count() as u64;
        response.from_current = new;
    }
    // 처음에 글자 수로 뺀 토막이 이번에 들어왔으면 뺀 것이 아니다.
    let back = found[first..].iter().chain(&response.from_current);
    let back = back.filter(|it| chosen.excerpts.iter().any(|old| same(old, it)));
    response.omitted -= back.count() as u64;
    let of_pieces = response.pieces.iter().map(|it| &it.project_id);
    let of_excerpts = found[first..].iter().map(|it| &it.project_id);
    for id in of_pieces.chain(of_excerpts) {
        let new = |it: &&Project| {
            it.id == *id && !(response.candidates.iter()).any(|old| old.project_id == it.id)
        };
        if let Some(project) = projects.iter().find(new) {
            response.candidates.push(ProjectCandidate {
                project_id: project.id.clone(),
                name: project.name.clone(),
            });
        }
    }
    response.excerpts = found;
    Ok(response)
}

/// 처음에 준 조각을 앞에 둔다. 글이 넘치면 뒤의 것부터 빠진다. 장부에서 다시 읽은 것이므로 그 사이에 잠근 것은 없다.
fn add_pieces(
    service: &ProjectContextService,
    response: &mut FindResponse,
    chosen: &Selection,
    before: &Selection,
) -> ContextResult<()> {
    let now = (service.inputs.now_ms)();
    let mut left: BTreeSet<_> = (chosen.ranked_pieces().into_iter())
        .chain(before.ranked_pieces())
        .map(|it| (&it.project_id, &it.id))
        .collect();
    let counted = chosen.ranked_pieces().len() - response.pieces.len();
    let mut given = std::mem::take(&mut response.pieces);
    for piece in before.limited(&[]).pieces {
        let same =
            |it: &ReadPiece| (&it.project_id, &it.piece_id) == (&piece.project_id, &piece.id);
        response.pieces.push(match given.iter().position(same) {
            Some(at) => given.remove(at),
            None => snapshot(service, piece, now, &before.names)?,
        });
    }
    response.pieces.append(&mut given);
    left.retain(|(project, id)| {
        !(response.pieces.iter()).any(|it| (&it.project_id, &it.piece_id) == (*project, *id))
    });
    response.omitted = response.omitted + left.len() as u64 - counted as u64;
    Ok(())
}

/// 글자에는 검색어를 쓰고 뜻에는 물은 말을 그대로 쓴다. 모델을 쓰지 못하면 글자만으로 찾는다.
fn meaning(service: &ProjectContextService, query: &str) -> Option<Vec<f32>> {
    (service.inputs.meaning)(query).unwrap_or_else(|error| {
        tracing::warn!(error = %format!("{error:#}"), "the search model failed; the letters alone answer");
        None
    })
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

/// 물음의 낱말마다, 그것을 나눈 색인의 낱말과 무게이다. 토막의 점수와 같은 기준이므로, 흔한 말투만 같은 조각은 가볍고 조사가
/// 달라도 맞는다.
struct Weights(Vec<Vec<TalkTerm>>);

impl Weights {
    fn new(service: &ProjectContextService, allowed: &[String], terms: &[String]) -> Self {
        if terms.is_empty() {
            return Self(Vec::new());
        }
        // 조각은 색인이 없어도 답이 된다. 색인의 실패는 토막을 찾을 때 알린다.
        let mut weighed = service.index.weigh(allowed, terms).unwrap_or_default();
        weighed.resize(terms.len(), Vec::new());
        for (term, parts) in std::iter::zip(terms, &mut weighed) {
            if parts.is_empty() {
                // 색인이 없거나, 한 글자처럼 색인에 담지 않는 낱말이다. 쓴 그대로 견준다.
                parts.push(TalkTerm {
                    text: term.clone(),
                    weight: 1.0,
                    in_talks: false,
                });
            }
        }
        Self(weighed)
    }

    /// 이 글이 담은 무게이다. 찾는 말이 없으면 모든 글이 같다.
    fn held_by(&self, words: &str) -> f64 {
        if self.0.is_empty() {
            return 1.0;
        }
        self.0.iter().map(|word| mean(word, words).1).sum()
    }

    /// 대화에서 더 찾을 것이 없다. 대화에 없는 낱말은 찾아도 나오지 않으므로 보지 않는다.
    fn answered_by(&self, words: &str) -> bool {
        let (mut met, mut missing) = (0.0_f64, 0.0_f64);
        for word in &self.0 {
            let known: Vec<_> = word.iter().filter(|it| it.in_talks).cloned().collect();
            let (all, held) = mean(&known, words);
            if held * 2.0 >= all {
                met = met.max(all);
            } else {
                missing = missing.max(all);
            }
        }
        self.held_by(words) > 0.0 && missing <= met * TOPIC
    }
}

/// 한 낱말의 무게와, 그 가운데 이 글이 담은 무게이다. 나눈 것이 많다고 무거워지지 않는다.
fn mean(word: &[TalkTerm], words: &str) -> (f64, f64) {
    let held = word.iter().filter(|it| words.contains(&it.text));
    let sums = [
        word.iter().map(|it| it.weight).sum::<f64>(),
        held.map(|it| it.weight).sum(),
    ];
    let [all, held] = sums.map(|sum| sum / word.len().max(1) as f64);
    (all, held)
}

fn words(piece: &Piece) -> String {
    let ask = piece.ask.as_deref().unwrap_or_default();
    format!("{ask}\n{}", piece.text).to_lowercase()
}

fn ranked_excerpts(mut hits: Vec<TalkMatch>, ranked: &rules::RankedProjects) -> Vec<TalkExcerpt> {
    hits.retain(|hit| ranked.contains(&hit.excerpt.project_id) && hit.score.is_finite());
    hits.sort_by(|a, b| b.score.total_cmp(&a.score));
    hits.into_iter().map(|hit| hit.excerpt).collect()
}

/// 색인은 원문으로 찾는다. 줄 때만 가린다.
fn hide(excerpts: &mut [TalkExcerpt], names: &LockedNames) {
    for excerpt in excerpts {
        // 상한만큼 긴 토막은 앞뒤가 잘렸을 수 있다.
        excerpt.text = match excerpt.text.chars().count() {
            EXCERPT_CHARS.. => names.mask_cut(&excerpt.text),
            _ => names.mask(&excerpt.text),
        };
    }
}

fn card(candidate: &ProjectCandidate, pieces: &[&Piece]) -> String {
    let mut text: String = candidate.name.chars().take(CARD_CHARS).collect();
    let mut remaining = CARD_CHARS - text.chars().count();
    for piece in pieces
        .iter()
        .filter(|piece| piece.project_id == candidate.project_id)
    {
        // 상태는 확인 표시가 있는 조각으로만 보낸다. 다른 프로젝트를 본 봇의 글도 조각으로만 보낸다: 카드만 받은 봇은 그
        // 프로젝트를 본 줄 모른다.
        if piece.kind == PieceKind::State || rules::seen_by_writer(&piece.id).next().is_some() {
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
    excerpts: Vec<TalkExcerpt>,
    has_locked: bool,
    names: LockedNames,
}

impl Selection {
    fn new(
        ranked: rules::RankedProjects,
        mut pieces: Vec<Piece>,
        weights: &Weights,
        scope: &rules::AllowedProjects<'_>,
    ) -> Self {
        // 물음에 가까운 조각이 먼저이고, 같으면 후보의 순서를 지킨다.
        pieces.sort_by_key(|piece| {
            ranked
                .candidates()
                .iter()
                .position(|c| c.project_id == piece.project_id)
        });
        let held = |piece: &Piece| weights.held_by(&words(piece));
        pieces.sort_by(|a, b| held(b).total_cmp(&held(a)));
        let cards = cards(&ranked, &pieces);
        Self {
            ranked,
            pieces,
            cards,
            excerpts: Vec::new(),
            has_locked: scope.has_locked,
            names: scope.locked_names.clone(),
        }
    }

    /// 글자 수는 가린 뒤의 글로 센다. 출처의 주소는 확인한 뒤에 `snapshot` 이 가린다.
    fn hidden(mut self) -> Self {
        for piece in &mut self.pieces {
            piece.ask = piece.ask.as_ref().map(|ask| self.names.mask(ask));
            piece.text = self.names.mask(&piece.text);
        }
        self.cards = cards(&self.ranked, &self.pieces);
        hide(&mut self.excerpts, &self.names);
        self
    }

    fn ranked_pieces(&self) -> Vec<&Piece> {
        rules::rank_pieces(&self.ranked, &self.pieces)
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

    fn answered(&self, weights: &Weights) -> bool {
        // 실제로 돌려줄 조각이 답이어야 한다. 상한 밖의 글은 답이 될 수 없다. 두 가지를 함께 물었으면 조각도 둘이다.
        let given = self.limited(&[]).pieces;
        let given: Vec<_> = given.into_iter().map(words).collect();
        !given.is_empty() && weights.answered_by(&given.join("\n"))
    }

    fn response(&self, service: &ProjectContextService) -> ContextResult<FindResponse> {
        let limited = self.limited(&self.excerpts);
        let now = (service.inputs.now_ms)();
        let mut read = Vec::new();
        for piece in limited.pieces {
            read.push(snapshot(service, piece, now, &self.names)?);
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
            from_current: Vec::new(),
            omitted: limited.omitted,
            has_locked: self.has_locked,
            candidates: self.ranked.candidates().to_vec(),
        })
    }
}

fn cards(ranked: &rules::RankedProjects, pieces: &[Piece]) -> Vec<ProjectCard> {
    let order = rules::rank_pieces(ranked, pieces);
    let candidates = ranked.candidates().iter();
    let cards = candidates.map(|candidate| ProjectCard {
        project_id: candidate.project_id.clone(),
        text: card(candidate, &order),
    });
    cards.collect()
}

/// 출처의 주소도 가리므로, 출처를 확인한 뒤에 가린다.
fn snapshot(
    service: &ProjectContextService,
    piece: &Piece,
    now: i64,
    names: &LockedNames,
) -> ContextResult<ReadPiece> {
    let mut read = ReadPiece {
        status: service.freshness(piece, now)?,
        ..ReadPiece::from(piece)
    };
    names.hide(&mut read);
    Ok(read)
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
        .filter(|r| scope.shows(&r.project_id, &r.piece_id))
        .filter(|r| seen.insert((&r.project_id, &r.piece_id)))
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
        // 같은 시도의 재전송은 그때 적은 글을 돌려준다. 수정한 뒤의 글과 섞지 않는다. 그 뒤에 잠근 이름은 가린다.
        if let Some(prior) = saved.iter().find(|l| {
            l.piece.project_id == reference.project_id && l.piece.piece_id == reference.piece_id
        }) {
            let mut prior = prior.clone();
            scope.locked_names.hide(&mut prior.piece);
            lends.push(prior);
            continue;
        }
        let piece = service.active(reference)?;
        let lend = Lend {
            work_id: request.work_id.clone(),
            attempt_id: request.attempt_id.clone(),
            piece: snapshot(service, &piece, now, &scope.locked_names)?,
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
