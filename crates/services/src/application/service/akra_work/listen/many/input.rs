//! 목록의 이름과 id에서만 후보를 고른다. PC의 폴더, 별도의 원격 조회, 다른 방의 대화는 입력에 없다.
use super::*;
use crate::application::port::inbound::project_context_port::FindRequest;
use crate::domain::project_context::{
    PieceKind, PieceStatus, SourceKind,
    locked_names::LockedNames,
    rules::{is_project, may_lend, seen_by_writer},
};

/// 답을 적는 시점에 알고 있던 세대를 연결한다. 이전 봇이 남긴 짧은 id가 여럿을 가리키면 모두 기억한다.
pub(super) fn source_projects(
    known: &[Project],
    answer: &Said,
    mut shown: Projects,
) -> BTreeSet<ProjectKey> {
    if answer.read_pieces.is_empty() {
        return BTreeSet::new();
    }
    for piece in &answer.read_pieces {
        shown.insert(piece.project_id.clone());
        shown.extend(seen_by_writer(&piece.piece_id).map(str::to_owned));
    }
    known
        .iter()
        .filter(|p| shown.iter().any(|id| is_project(id, &p.id)))
        .map(key)
        .collect()
}

/// 앞에서 빌린 글에는 그때의 프로젝트 세대가 없다. 일의 소속 자체는 장부가 세대를 보장한다.
/// 짧은 ID가 겹치면 모든 후보를 확인하고, 사라진 프로젝트는 허용하지 않는다.
fn traceable(known: &[Project], seen: &str, owner: Option<&ProjectKey>) -> bool {
    let mut matching = known.iter().filter(|p| is_project(seen, &p.id)).peekable();
    matching.peek().is_some()
        && matching.all(|p| {
            p.generation == 0 || owner.is_some_and(|k| k.id == p.id && k.generation == p.generation)
        })
}

pub(super) fn visible<'a>(
    known: &'a [Project],
    locked: Option<&'a str>,
) -> impl Fn(&ReadPiece) -> bool + 'a {
    let allowed = may_lend(known, locked, &[]);
    move |r| {
        allowed.shows(&r.project_id, &r.piece_id)
            // 출처 자체는 잊을 때 지워진다. 다른 프로젝트에 남은 옛 글의 짧은 표지에는
            // 그 글을 쓴 때의 세대가 없어, 다시 등록된 프로젝트와 이어서는 안 된다.
            && seen_by_writer(&r.piece_id).all(|seen| traceable(known, seen, None))
            && locked.is_none_or(|id| {
                r.project_id == id && seen_by_writer(&r.piece_id).all(|seen| is_project(seen, id))
            })
    }
}

#[derive(Serialize)]
struct Message {
    number: u64,
    text: String,
    occurrence: u32,
    current: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    previous: Option<String>,
}

#[derive(Serialize)]
pub(super) struct ProjectInfo {
    pub id: String,
    name: String,
    aliases: Vec<String>,
    card: String,
}

#[derive(Serialize)]
pub(super) struct WorkInfo {
    pub project: String,
    pub card: Card,
}

#[derive(Serialize)]
pub(super) struct Record {
    pub id: String,
    pub project: String,
    text: String,
    pub status: PieceStatus,
    #[serde(skip)]
    pub piece: ReadPiece,
}

#[derive(Serialize)]
pub(super) struct Input {
    messages: Vec<Message>,
    pub projects: Vec<ProjectInfo>,
    pub works: Vec<WorkInfo>,
    pub records: Vec<Record>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub before: Option<Before>,
}

impl Input {
    pub fn includes(&self, id: &str) -> bool {
        self.projects.iter().any(|p| p.id == id)
    }

    pub(super) fn instructions(&self) -> String {
        let mut text = INSTRUCTIONS.to_owned();
        if self.before.is_some() {
            text.push_str(before::RULE);
            text.push_str(
                " 첫 절이 앞의 물음에 답할 때만 이어진다. 다른 프로젝트로 옮기지 않는다.",
            );
        }
        text
    }

    /// 프로젝트 이름만 보여 준 경우에는 답에서 그 이름만 가린다. 본문을 보았다면 답 전체를 막는다.
    pub(super) fn shown(&self) -> Projects {
        let mut seen: Projects = self
            .projects
            .iter()
            .filter(|p| !p.card.is_empty())
            .map(|p| p.id.clone())
            .collect();
        for work in &self.works {
            seen.insert(work.project.clone());
            seen.extend(work.card.saw.iter().chain(&work.card.reviewed).cloned());
        }
        for record in &self.records {
            seen.insert(record.project.clone());
            seen.extend(seen_by_writer(&record.piece.piece_id).map(str::to_owned));
        }
        seen.extend(self.before.iter().flat_map(|b| b.saw.iter().cloned()));
        seen
    }

    fn fits(&self) -> Result<bool> {
        Ok(
            serde_json::to_string(self)?.chars().count() + self.instructions().chars().count()
                <= MAX_INPUT,
        )
    }
}

impl Hearing<'_> {
    pub(super) fn previous(&self) -> Option<String> {
        let last = self
            .snapshot
            .parts
            .iter()
            .rev()
            .find(|p| p.id.number < self.numbers[0])?
            .id
            .number;
        let mut parts = self.snapshot.parts.iter().filter(|p| p.id.number == last);
        let previous = parts.next()?.project.as_ref()?;
        (parts.all(|p| p.project.as_ref() == Some(previous))
            && self.known.iter().any(|p| key(p) == *previous))
        .then(|| previous.id.clone())
    }

    pub(super) fn input(
        &self,
        listener: &ListenService,
        clauses: &[&Clause],
        terms: &[String],
    ) -> Result<Option<Input>> {
        let locked = clauses[0].locked.as_deref();
        let hidden = LockedNames::new(&self.known, locked, &[]);
        let permitted = |p: &Project| match locked {
            Some(id) => p.id == id && p.locked,
            None => !p.locked,
        };
        let projects: BTreeMap<_, _> = self
            .known
            .iter()
            .filter(|p| permitted(p))
            .map(|p| (p.id.clone(), p))
            .collect();
        let mut ids = Vec::new();
        for id in clauses.iter().flat_map(|c| &c.named) {
            if projects.contains_key(id) && !ids.contains(id) {
                ids.push(id.clone());
            }
        }
        if ids.len() > 6 {
            return Ok(None);
        }
        let named = ids.len();
        let speech = clauses
            .iter()
            .map(|c| c.part.text.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        if speech.chars().count() > MAX_INPUT || hidden.mask(&speech) != speech {
            return Ok(None);
        }
        let current = clauses
            .iter()
            .find_map(|c| c.current.as_ref().filter(|id| projects.contains_key(*id)));
        let previous = clauses
            .iter()
            .filter_map(|c| c.previous.as_ref())
            .filter(|id| projects.contains_key(*id));
        let before = self.question.as_ref().and_then(|q| q.before(self, clauses));
        let mut extra = vec![];
        if let (Some(_), Some(q)) = (&before, &self.question) {
            extra.push(q.owner.id.clone());
        }
        if let Some(id) = locked {
            extra.push(id.to_owned());
        }
        extra.extend(previous.cloned());
        if let Some(id) = current {
            extra.push(id.clone());
        }
        // 이름 없는 절의 후보는 이름이 있는 다른 절에 밀리지 않게 그 말로만 찾는다.
        let unnamed = clauses
            .iter()
            .filter(|c| c.named.is_empty())
            .map(|c| c.part.text.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        let query = if unnamed.is_empty() {
            speech.clone()
        } else {
            unnamed
        };
        let request = FindRequest {
            query,
            terms: terms.to_vec(),
            current_project: locked.map(str::to_owned).or_else(|| current.cloned()),
            granted_projects: vec![],
        };
        let mut found = if terms.is_empty() {
            self.env.context.find(request)
        } else {
            self.env.context.find_more(request)
        }
        .unwrap_or_default();
        extra.extend(found.candidates.iter().map(|p| p.project_id.clone()));
        extra.extend(
            self.snapshot
                .works
                .iter()
                .rev()
                .filter(|w| !card::closed(w))
                .filter_map(|w| w.project_id.as_ref())
                .map(|k| k.id.clone()),
        );
        if projects.len() <= 3 {
            extra.extend(projects.keys().cloned());
        }
        for id in extra {
            if ids.len() == named + 3 {
                break;
            }
            if projects.contains_key(&id) && !ids.contains(&id) {
                ids.push(id);
            }
        }
        let mut input = Input {
            messages: clauses
                .iter()
                .map(|c| Message {
                    number: c.part.id.number,
                    text: c.part.text.clone(),
                    occurrence: c.part.occurrence,
                    current: c.current.clone().filter(|id| ids.contains(id)),
                    previous: c
                        .previous
                        .clone()
                        .filter(|id| clauses::points(&c.part.text) && ids.contains(id)),
                })
                .collect(),
            projects: vec![],
            works: vec![],
            records: vec![],
            before: None,
        };
        for id in &ids {
            let p = projects[id];
            let aliases = p
                .aliases
                .iter()
                .take(3)
                .map(|a| cut(&hidden.mask(a), 40))
                .collect();
            let text = found
                .cards
                .iter()
                .find(|c| c.project_id == *id)
                .map(|c| cut(&hidden.mask(&c.text), 120))
                .unwrap_or_default();
            input.projects.push(ProjectInfo {
                id: id.clone(),
                name: cut(&hidden.mask(&p.name), 80),
                aliases,
                card: text,
            });
        }
        if !input.fits()? {
            for p in &mut input.projects {
                p.card.clear();
                p.aliases.clear();
            }
            if !input.fits()? {
                return Ok(None);
            }
        }
        if let Some(previous) = before {
            input.before = Some(previous);
            if !input.fits()? {
                input.before = None;
            }
        }
        let locks = Locks::new(Some(self.env.context));
        let mut works: Vec<_> = self
            .snapshot
            .works
            .iter()
            .rev()
            .filter(|w| {
                w.project_id.as_ref().is_some_and(|k| {
                    projects.get(&k.id).is_some_and(|p| key(p) == *k) && ids.contains(&k.id)
                })
            })
            .collect();
        works.sort_by_key(|w| (card::closed(w), w.questions.is_empty()));
        for work in works.into_iter().take(10) {
            let Some(card) = listener.work_card(work, &locks, &speech)? else {
                continue;
            };
            let owner = work.project_id.as_ref().unwrap();
            // 옛 카드가 인용하거나 검토한 글을 현재 목록의 새 세대와 연결하지 않는다.
            if !card
                .saw
                .iter()
                .chain(&card.reviewed)
                .all(|seen| traceable(&self.known, seen, Some(owner)))
            {
                continue;
            }
            let project = owner.id.clone();
            // 잠금 뒤 읽지 못하는 문장이 든 카드는 통째로 빼고 짐작하지 않는다.
            let raw = serde_json::to_string(&card)?;
            if hidden.mask(&raw) != raw
                || locked.is_some_and(|id| {
                    card.saw
                        .iter()
                        .chain(&card.reviewed)
                        .any(|seen| !is_project(seen, id))
                })
            {
                continue;
            }
            input.works.push(WorkInfo { project, card });
            if !input.fits()? {
                input.works.pop();
                break;
            }
        }
        found.excerpts.append(&mut found.from_current);
        // 지난 대화의 원본 주소는 화면에서 출처를 열 때만 쓴다. 봇에는 이번 입력 안의 번호만 준다.
        let excerpts = found.excerpts.into_iter().map(|e| {
            let address = records::address(&e);
            ReadPiece {
                kind: PieceKind::Fact,
                status: PieceStatus::Unchecked,
                piece_id: format!("excerpt-{address}"),
                project_id: e.project_id,
                ask: None,
                text: e.text,
                source_kind: SourceKind::Talk,
                source_ref: address,
                source_version: e.source_version,
                seen_at: e.seen_at,
                said_at: e.said_at,
            }
        });
        let permit = visible(&self.known, locked);
        for mut piece in found.pieces.into_iter().chain(excerpts).filter(permit) {
            if !input.includes(&piece.project_id) {
                continue;
            }
            hidden.hide(&mut piece);
            piece.text = cut(&piece.text, 300);
            let id = format!("record-{}", input.records.len() + 1);
            input.records.push(Record {
                id,
                project: piece.project_id.clone(),
                text: piece.text.clone(),
                status: piece.status,
                piece,
            });
            if !input.fits()? {
                input.records.pop();
                break;
            }
        }
        Ok(Some(input))
    }
}
