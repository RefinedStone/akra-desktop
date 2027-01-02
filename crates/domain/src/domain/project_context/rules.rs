//! D1 §6–§8. M7은 먼저 `may_lend`의 ID로 장부와 색인을 제한하고, 그 결과를
//! `rank`와 `limit_context`에 넘긴다. 허용되지 않은 프로젝트는 뺀 수에도 들어가지 않는다.
use super::locked_names::LockedNames;
use super::{
    Piece, PieceAuthor, PieceKind, PieceStatus, Project, ProjectCandidate, ProjectPlace,
    SourceKind, TalkExcerpt,
};
use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

pub const MAX_PROJECTS: usize = 3;
pub const MAX_PIECES: usize = 10;
pub const MAX_EXCERPTS: usize = 10;
pub const MAX_CONTEXT_CHARS: usize = 6_000;
/// 다시 들을 때 처음의 토막과 더한 토막의 글을 합친 상한이다.
pub const MAX_MORE_CHARS: usize = 12_000;
pub const MAX_PIECE_CHARS: usize = 200;
const WEEK_MS: i64 = 7 * 24 * 60 * 60 * 1_000;

/// 말을 벡터로 만드는 창의 글자 수이다. 토막의 상한과 같아서 가까운 창을 그대로 보인다.
const WINDOW_CHARS: usize = 400;

/// 벡터 하나로 만드는 글들과 그 시작 자리 (글자 수) 이다. 반씩 겹치고, 마지막 창은 말의 끝에 맞춘다. 이 모양은 #4567 에서
/// 잰 것이다.
pub fn meaning_windows(text: &str) -> Vec<(usize, String)> {
    let chars: Vec<char> = text.chars().collect();
    let last = chars.len().saturating_sub(WINDOW_CHARS);
    let starts = (0..last).step_by(WINDOW_CHARS / 2).chain([last]);
    let window = |start: usize| chars[start..].iter().take(WINDOW_CHARS).collect();
    starts.map(|start| (start, window(start))).collect()
}

/// 이번 요청에만 유효하다. 잠금 탓에 빠진 프로젝트는 존재 여부만 알린다.
#[derive(Debug)]
pub struct AllowedProjects<'a> {
    projects: BTreeMap<&'a str, &'a Project>,
    current: Option<&'a str>,
    denied: BTreeSet<&'a str>,
    pub has_locked: bool,
    /// 허용한 프로젝트의 글에서도 가릴 이름이다.
    pub locked_names: LockedNames,
}

impl AllowedProjects<'_> {
    /// 인용할 때는 잠긴 이름도 포함해 가장 긴 이름의 주인을 먼저 가린다.
    /// 하나라도 볼 수 없으면 어느 이름이었는지 돌려주지 않는다. 이름이 없는 물음은 빈 목록이다.
    pub fn answer_projects(&self, projects: &[Project], query: &str) -> Option<Vec<String>> {
        named_projects(projects.iter(), &query.to_lowercase(), NameUse::Evidence)
            .into_iter()
            .map(|id| self.contains(id).then(|| id.to_owned()))
            .collect()
    }

    /// 장부와 색인의 검색 조건이다. 계산한 결과가 비어 있으면 아무것도 찾지 않는다.
    pub fn ids(&self) -> Vec<String> {
        self.projects.keys().map(|id| (*id).to_owned()).collect()
    }

    pub fn contains(&self, project_id: &str) -> bool {
        self.projects.contains_key(project_id)
    }

    /// 조각의 프로젝트와, 그 글을 쓴 봇이 본 프로젝트를 모두 볼 수 있다. 잊었거나 알 수 없는 것이 하나라도 있으면 거짓이다.
    pub fn shows(&self, project_id: &str, piece_id: &str) -> bool {
        self.contains(project_id)
            && seen_by_writer(piece_id).all(|seen| {
                let mut denied = self.denied.iter();
                self.projects.keys().any(|id| is_project(seen, id))
                    && !denied.any(|id| is_project(seen, id))
            })
    }
}

/// 조각의 id 는 불투명한 주소이다. 글을 쓴 봇이 다른 프로젝트도 보았을 때만 그 프로젝트를 id 의 끝에 적는다. 적는 것은
/// `mark_seen`, 읽는 것은 `seen_by_writer`, 떼는 것은 `unmarked` 뿐이다. 다른 곳은 id 를 풀지 않는다. 봇에게는 뗀 id 를 준다:
/// 본 프로젝트만큼 길어지고, 봇이 옮겨 적다가 틀릴 수 있다.
///
/// 칸이나 표를 더하지 않는 까닭이 있다. 앞 판의 Akra 는 모르는 칸이나 표가 있는 장부를 전혀 읽지 못한다. 또 id 는 조각을 빌린 봇의
/// 기록에도 남으므로, 그 봇이 무엇을 보았는지까지 이어진다.
const SEEN: &str = "/saw/";

/// 앞의 표시를 `seen` 으로 바꾼 id 이다. 조각의 프로젝트는 적지 않는다.
pub fn mark_seen<'a>(
    piece_id: &str,
    project_id: &str,
    seen: impl IntoIterator<Item = &'a str>,
) -> String {
    let id = unmarked(piece_id);
    let seen = seen.into_iter().filter(|it| !is_project(it, project_id));
    let seen: BTreeSet<_> = seen.map(short_id).collect();
    if seen.is_empty() {
        return id.to_owned();
    }
    format!("{id}{SEEN}{}", Vec::from_iter(seen).join(","))
}

pub fn unmarked(piece_id: &str) -> &str {
    piece_id.rsplit_once(SEEN).map_or(piece_id, |it| it.0)
}

/// 조각의 글을 쓴 봇이 본 다른 프로젝트이다. 줄인 id 이므로 `is_project` 로 견준다.
pub fn seen_by_writer(piece_id: &str) -> impl Iterator<Item = &str> {
    let seen = piece_id.rsplit_once(SEEN).map(|it| it.1);
    seen.into_iter().flat_map(|it| it.split(','))
}

/// 프로젝트의 id 는 해시이고 길다. 시도와 조각의 id 에는 끝의 여덟 자만 적는다.
pub fn short_id(project_id: &str) -> &str {
    let start = project_id.len().saturating_sub(8);
    project_id.get(start..).unwrap_or(project_id)
}

pub fn is_project(seen: &str, project_id: &str) -> bool {
    seen == project_id || seen == short_id(project_id)
}

/// 모르는 프로젝트이면 거짓이다. 줄인 id 가 둘을 가리키면 둘 다 풀려 있어야 한다.
pub fn is_open<'a>(known: impl IntoIterator<Item = &'a Project>, seen: &str) -> bool {
    let mut named = known
        .into_iter()
        .filter(|it| is_project(seen, &it.id))
        .peekable();
    named.peek().is_some() && named.all(|it| !it.locked)
}

/// 글이 나온 프로젝트가 모두 열려 있다. 이번만 보내기로 허락한 것 (`granted`, 긴 id) 은 잠겨 있어도 되지만 목록에는 있어야 한다:
/// 잊은 것은 허락보다 뒤의 뜻이다.
pub fn may_send(known: &[Project], seen: &[String], granted: &[String]) -> bool {
    let listed = |id: &String| known.iter().any(|it| it.id == *id);
    seen.iter().all(|it| is_open(known, it)) && granted.iter().all(listed)
}

/// 자리가 바로 그 폴더이고 그런 프로젝트가 하나뿐일 때만 그 폴더의 프로젝트이다. 지금 프로젝트는 잠겨 있어도 보이므로 상위
/// 폴더로 짐작하거나 여럿 가운데 고르지 않는다. 글자로 견주지 않는다: Windows 에서 git 은 `C:/a` 를, 목록은 `C:\a` 를 준다.
pub fn project_at<'a>(
    projects: impl IntoIterator<Item = &'a Project>,
    folders: &[impl AsRef<Path>],
) -> Option<&'a Project> {
    let here = |place: &ProjectPlace| {
        let (ProjectPlace::Repository {
            workspace: path, ..
        }
        | ProjectPlace::Folder { path }) = place;
        let mut folders = folders.iter().map(|folder| folder.as_ref());
        !path.is_empty() && folders.any(|folder| folder == Path::new(path))
    };
    let mut projects = projects
        .into_iter()
        .filter(|project| project.places.iter().any(here));
    let project = projects.next()?;
    projects.next().is_none().then_some(project)
}

pub(super) fn is_denied(project: &Project, current: Option<&str>, granted: &[String]) -> bool {
    project.locked && Some(project.id.as_str()) != current && !granted.contains(&project.id)
}

/// `granted`는 이번에 추가로 허락한 ID다. 비어도 잠기지 않은 프로젝트는 포함한다.
/// 외부 조사처럼 같은 프로젝트에도 허락이 필요하면 `current`에 None을 준다.
pub fn may_lend<'a>(
    projects: &'a [Project],
    current: Option<&str>,
    granted: &[String],
) -> AllowedProjects<'a> {
    // 같은 ID의 잠금 값이 엇갈려도 열린 쪽을 통해 그 ID의 글이 나오지 않게 한다.
    let denied: BTreeSet<_> = projects
        .iter()
        .filter(|project| is_denied(project, current, granted))
        .map(|project| project.id.as_str())
        .collect();
    let locked_names = LockedNames::new(projects, current, granted);
    let projects: BTreeMap<_, _> = projects
        .iter()
        .filter(|project| !denied.contains(project.id.as_str()))
        .map(|project| (project.id.as_str(), project))
        .collect();
    let current = current
        .and_then(|id| projects.get(id))
        .map(|p| p.id.as_str());
    AllowedProjects {
        projects,
        current,
        has_locked: !denied.is_empty(),
        denied,
        locked_names,
    }
}

/// 후보를 만드는 길은 허용 목록을 받는 `rank` 하나다.
#[derive(Debug, PartialEq, Eq)]
pub struct RankedProjects(Vec<ProjectCandidate>);

impl RankedProjects {
    pub fn candidates(&self) -> &[ProjectCandidate] {
        &self.0
    }

    pub fn into_candidates(self) -> Vec<ProjectCandidate> {
        self.0
    }

    pub fn contains(&self, project_id: &str) -> bool {
        self.0
            .iter()
            .any(|candidate| candidate.project_id == project_id)
    }
}

/// 말에 직접 나온 이름과 별명이 있으면 그 프로젝트만 언급 순서로 고른다.
/// 없으면 현재 프로젝트와 색인 점수가 높은 두 곳이다. 같은 프로젝트의 여러
/// 검색 결과 중 가장 높은 유한 점수를 쓰며, 동점은 ID 순으로 고정한다.
pub fn rank(allowed: &AllowedProjects<'_>, query: &str, scores: &[(&str, f64)]) -> RankedProjects {
    let mut ids = named_projects(
        allowed.projects.values().copied(),
        &query.to_lowercase(),
        NameUse::Search,
    );
    if ids.is_empty() {
        ids = by_score(allowed, scores);
    }
    RankedProjects(
        ids.into_iter()
            .map(|id| {
                let project = allowed.projects[id];
                ProjectCandidate {
                    project_id: project.id.clone(),
                    name: project.name.clone(),
                }
            })
            .collect(),
    )
}

#[derive(Clone, Copy)]
enum NameUse {
    Search,
    Evidence,
}

fn named_projects<'a>(
    projects: impl Iterator<Item = &'a Project>,
    query: &str,
    purpose: NameUse,
) -> Vec<&'a str> {
    let mut mentions = Vec::new();
    for project in projects {
        for name in std::iter::once(&project.name).chain(&project.aliases) {
            let name = name.trim().to_lowercase();
            if name.is_empty() {
                continue;
            }
            for (start, end) in name_positions(query, &name, purpose) {
                mentions.push((start, Reverse(end), project.id.as_str()));
            }
        }
    }

    // 앞에서부터 같은 자리의 가장 긴 이름만 쓴다. 그 안의 짧은 이름은
    // 뒤에 따로 언급되면 후보가 된다. 구간이 완전히 같으면 ID 순이다.
    mentions.sort_unstable();
    let mut span = 0..0;
    let mut ids = Vec::new();
    for (start, Reverse(end), id) in mentions {
        if start >= span.end {
            span = start..end;
        }
        if span == (start..end) && !ids.contains(&id) {
            ids.push(id);
            if matches!(purpose, NameUse::Search) && ids.len() == MAX_PROJECTS {
                break;
            }
        }
    }
    ids
}

/// 앱 이름도 프로젝트 이름과 같은 낱말 경계와 조사 규칙으로 확인한다.
pub fn mentions_name(text: &str, name: &str) -> bool {
    name_positions(
        &text.to_lowercase(),
        &name.trim().to_lowercase(),
        NameUse::Evidence,
    )
    .next()
    .is_some()
}

fn name_positions<'a>(
    text: &'a str,
    name: &'a str,
    purpose: NameUse,
) -> impl Iterator<Item = (usize, usize)> + 'a {
    text.match_indices(name)
        .filter_map(move |(start, matched)| {
            let end = start + matched.len();
            (!matched.is_empty() && is_mention(&text[..start], matched, &text[end..], purpose))
                .then_some((start, end))
        })
}

const PARTICLES: &[&str] = &[
    "은",
    "는",
    "이",
    "가",
    "을",
    "를",
    "의",
    "에",
    "에서",
    "에는",
    "에서는",
    "로",
    "으로",
    "와",
    "과",
    "랑",
    "이랑",
    "도",
    "만",
    "부터",
    "까지",
    "보다",
    "처럼",
];

/// 다른 낱말 안에 든 이름은 건너뛴다. 이름 바로 뒤에 붙은 조사는
/// 그 뒤에서 낱말이 끝날 때만 인정한다.
fn is_mention(before: &str, name: &str, after: &str, purpose: NameUse) -> bool {
    let word = |c: char| c.is_alphanumeric() || matches!(c, '_' | '-');
    if name.starts_with(word) && before.ends_with(word) {
        return false;
    }
    if !name.ends_with(word) || !after.starts_with(word) {
        return true;
    }
    after.split(|c| !word(c)).next().is_some_and(|suffix| {
        PARTICLES.contains(&suffix)
            // 검색 후보와 순위는 바꾸지 않는다. 인용 검증에서는 줄인 조사와 구어체의 ‘요’도 인정한다.
            || (matches!(purpose, NameUse::Evidence)
                && (matches!(suffix, "에선" | "엔" | "에선요" | "엔요")
                    || suffix.strip_suffix('요').is_some_and(|it| PARTICLES.contains(&it))))
    })
}

fn by_score<'a>(allowed: &AllowedProjects<'a>, scores: &[(&str, f64)]) -> Vec<&'a str> {
    let mut best = BTreeMap::new();
    for &(id, score) in scores {
        let Some(project) = allowed.projects.get(id) else {
            continue;
        };
        if score.is_finite() && Some(id) != allowed.current {
            let entry = best.entry(project.id.as_str()).or_insert(score);
            *entry = entry.max(score);
        }
    }
    let mut matches: Vec<_> = best.into_iter().collect();
    matches.sort_by(|(a, x), (b, y)| y.total_cmp(x).then_with(|| a.cmp(b)));
    allowed
        .current
        .into_iter()
        .chain(matches.into_iter().take(2).map(|(id, _)| id))
        .collect()
}

/// 후보의 현재 조각만 남긴다. 고정, 최근 상태, 나머지 순이다.
/// 같은 우선순위에서는 호출자가 준 검색 순서를 보존한다. 개수 제한은 뺀 수를 셀 때 적용한다.
pub fn rank_pieces<'a>(projects: &RankedProjects, pieces: &'a [Piece]) -> Vec<&'a Piece> {
    let mut current: Vec<_> = pieces
        .iter()
        .filter(|piece| projects.contains(&piece.project_id) && piece.covered_by.is_none())
        .collect();
    current.sort_by_key(|piece| {
        let state = piece.kind == PieceKind::State;
        let at = piece.said_at.unwrap_or(piece.seen_at);
        (!piece.pinned, !state, Reverse(if state { at } else { 0 }))
    });
    current
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InvalidPiece {
    MissingSource,
    EmptyText,
    TextTooLong,
    MissingQuestion,
    UnexpectedQuestion,
}

/// 쓰기 전 값의 모양만 검사한다. 실제 원본과 인용의 대조는 M7이 맡는다.
pub fn validate_piece(piece: &Piece) -> Result<(), InvalidPiece> {
    if piece.source_ref.trim().is_empty() {
        return Err(InvalidPiece::MissingSource);
    }
    if piece.text.trim().is_empty() {
        return Err(InvalidPiece::EmptyText);
    }
    if piece.text.chars().count() > MAX_PIECE_CHARS {
        return Err(InvalidPiece::TextTooLong);
    }
    if piece.kind == PieceKind::Decision {
        if piece.ask.as_deref().is_none_or(|ask| ask.trim().is_empty()) {
            return Err(InvalidPiece::MissingQuestion);
        }
    } else if piece.ask.is_some() {
        return Err(InvalidPiece::UnexpectedQuestion);
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Strength {
    Suggested,
    Verified,
    Decided,
    Pinned,
}

fn strength(piece: &Piece) -> Strength {
    if piece.pinned {
        return Strength::Pinned;
    }
    match piece.author {
        PieceAuthor::Person {} => Strength::Decided,
        PieceAuthor::Akra {} => Strength::Verified,
        PieceAuthor::Bot { .. } => Strength::Suggested,
    }
}

/// 글이 같은 조각이 이미 있을 때 그 자리에 둘 조각이다. 새 글을 쓴 봇이 더 본 프로젝트를 표시에 더한다. 바꿀 것이 없으면 없다.
/// 표시가 없는 사람의 글, 사람이 고정한 글, 대화의 인용은 누가 되풀이해도 그대로 보인다.
pub fn seen_together(current: &Piece, proposed: &Piece) -> Option<Piece> {
    let seen = |piece: &Piece| -> BTreeSet<String> {
        seen_by_writer(&piece.id).map(str::to_owned).collect()
    };
    let stays = |piece: &Piece| {
        let person = piece.pinned || matches!(piece.author, PieceAuthor::Person {});
        (person || piece.source_kind == SourceKind::Talk) && seen(piece).is_empty()
    };
    if stays(current) {
        return None;
    }
    let (from, after) = if stays(proposed) {
        (proposed, BTreeSet::new())
    } else {
        let after = seen(current).union(&seen(proposed)).cloned().collect();
        (current, after)
    };
    let after = after.iter().map(String::as_str);
    let marked = Piece {
        id: mark_seen(&proposed.id, &current.project_id, after),
        pinned: current.pinned,
        ..from.clone()
    };
    (seen(&marked) != seen(current)).then_some(marked)
}

/// 같은 프로젝트에서 종류, 물음, 글이 모두 같으면 같은 조각이다. 결정은 물음과 답을 나누어 적으므로 글만 견주면 답이 "네" 인
/// 다른 결정을 버린다.
pub fn same_piece(one: &Piece, other: &Piece) -> bool {
    one.project_id == other.project_id
        && one.kind == other.kind
        && one.ask == other.ask
        && one.text == other.text
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cover {
    Duplicate,
    Keep,
    Replace,
    /// 둘을 함께 보여 주고 사람이 정하기 전까지 덮지 않는다.
    Ask,
}

/// 덮기 대상으로 제안된 두 조각만 견준다. 비슷하다는 이유로 자동 병합하지 않는다.
pub fn cover(current: &Piece, proposed: &Piece) -> Cover {
    if current.project_id != proposed.project_id
        || current.covered_by.is_some()
        || proposed.covered_by.is_some()
    {
        return Cover::Keep;
    }
    if same_piece(current, proposed) {
        return Cover::Duplicate;
    }
    let old = strength(current);
    let new = strength(proposed);
    if new < old || (new == Strength::Pinned && old == Strength::Pinned) {
        return Cover::Ask;
    }
    // 앞뒤는 말한 때로 가린다. 한쪽이라도 모르면 둘 다 읽은 때로 견준다: 말한 때와 읽은 때는 견줄 수 없다.
    let later = match (current.said_at, proposed.said_at) {
        (Some(then), Some(now)) => now > then,
        _ => proposed.seen_at > current.seen_at,
    };
    if new > old || later {
        Cover::Replace
    } else {
        Cover::Keep
    }
}

/// 버전은 불투명하다. 어느 한쪽이라도 알 수 없을 때만 7일을 적용한다.
/// 출처가 사라진 경우와 아직 확인하지 않은 경우는 호출자가 따로 표시한다.
pub fn freshness(piece: &Piece, version: Option<&str>, now_ms: i64) -> PieceStatus {
    if piece.kind != PieceKind::State {
        return PieceStatus::Current;
    }
    let known = |value: &&str| !value.trim().is_empty();
    let changed = match (
        piece.source_version.as_deref().filter(known),
        version.filter(known),
    ) {
        (Some(then), Some(now)) => then != now,
        _ => now_ms.saturating_sub(piece.seen_at) >= WEEK_MS,
    };
    if changed {
        PieceStatus::NeedsReview
    } else {
        PieceStatus::Current
    }
}

/// 프로젝트마다 한 장이다. 이름 등 카드에 보일 글 전체를 text로 받는다.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ProjectCard<'a> {
    pub project_id: &'a str,
    pub text: &'a str,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct LimitedContext<'a> {
    pub cards: Vec<ProjectCard<'a>>,
    pub pieces: Vec<&'a Piece>,
    pub excerpts: Vec<&'a TalkExcerpt>,
    pub omitted: u64,
}

/// 카드 → 조각 → 토막을 한 줄씩 이은 글을 기준으로 센다. 결정의 물음도 한 줄이다.
/// 종류별 개수를 먼저 제한하고, 6,000자를 넘기면 더 짧은 뒤 항목도 되살리지 않는다.
pub fn limit_context<'a>(
    projects: &RankedProjects,
    cards: &[ProjectCard<'a>],
    pieces: &'a [Piece],
    excerpts: &'a [TalkExcerpt],
) -> LimitedContext<'a> {
    let mut result = LimitedContext::default();
    let mut budget = Budget::default();
    for candidate in projects.candidates() {
        if let Some(card) = cards
            .iter()
            .find(|card| card.project_id == candidate.project_id)
            && budget.accept(card.text.chars().count())
        {
            result.cards.push(*card);
        }
    }
    for piece in rank_pieces(projects, pieces) {
        if result.pieces.len() == MAX_PIECES {
            budget.omitted += 1;
            continue;
        }
        let question = piece
            .ask
            .as_deref()
            .map_or(0, |ask| ask.chars().count() + 1);
        if budget.accept(question + piece.text.chars().count()) {
            result.pieces.push(piece);
        }
    }
    for excerpt in excerpts
        .iter()
        .filter(|item| projects.contains(&item.project_id))
    {
        if result.excerpts.len() == MAX_EXCERPTS {
            budget.omitted += 1;
        } else if budget.accept(excerpt.text.chars().count()) {
            result.excerpts.push(excerpt);
        }
    }
    result.omitted = budget.omitted;
    result
}

#[derive(Default)]
struct Budget {
    used: Option<usize>,
    full: bool,
    omitted: u64,
}

impl Budget {
    fn accept(&mut self, chars: usize) -> bool {
        let next = self.used.map_or(0, |used| used + 1) + chars;
        if self.full || next > MAX_CONTEXT_CHARS {
            self.full = true;
            self.omitted += 1;
            return false;
        }
        self.used = Some(next);
        true
    }
}

/// 인용한 글이 온전한 문장으로 나오는가. '계약이 체결되면 …'에서 조건을
/// 자르거나 '3만원이 아니다'에서 부정을 자른 것을 사실로 보여 주면 안 된다.
/// 검색 창 안팎의 경계가 다를 수 있어 원문에서도 같은 검사를 한다.
pub fn contains_statement(source: &str, quote: &str) -> bool {
    if quote.trim().is_empty() {
        return false;
    }
    source.match_indices(quote).any(|(start, _)| {
        let before = &source[..start];
        let after = &source[start + quote.len()..];
        starts_sentence(before, quote) && ends_sentence(quote, after)
    })
}

fn starts_sentence(before: &str, text: &str) -> bool {
    let prefix = before.trim_end_matches([' ', '\t']);
    if prefix.is_empty() || prefix.ends_with(['\n', '\r', '!', '?', '。', '！', '？']) {
        return true;
    }
    prefix.ends_with('.') && prefix.len() < before.len() && !text.starts_with('.')
}

fn ends_sentence(text: &str, after: &str) -> bool {
    if text.ends_with('.') {
        return after.is_empty() || after.starts_with(char::is_whitespace);
    }
    let rest = after.trim_start_matches([' ', '\t']);
    rest.is_empty()
        || text.ends_with(['!', '?', '。', '！', '？'])
        || rest.starts_with(['\n', '\r', '!', '?', '。', '！', '？'])
        || rest
            .strip_prefix('.')
            .is_some_and(|s| s.is_empty() || s.starts_with(char::is_whitespace))
}

#[cfg(test)]
mod tests;
