//! 바로 앞의 한 물음에 대한 확인이다. 혼합 발화 전체나 다른 절의 답을 되살리지 않는다.
use super::*;
use crate::domain::project_context::rules::{is_open, is_project};
use std::sync::PoisonError;

#[derive(Clone)]
pub(in super::super) struct Question {
    number: u64,
    last_asked: u64,
    original: SpeechPart,
    pub(super) owner: ProjectKey,
    speech: String,
    answer: String,
    proposed: bool,
    saw: Projects,
    generations: BTreeSet<ProjectKey>,
}

impl Question {
    fn visible(&self, known: &[Project]) -> bool {
        self.saw.iter().all(|id| is_open(known, id))
            && self
                .generations
                .iter()
                .all(|k| known.iter().any(|p| key(p) == *k))
    }

    /// 다른 창에서 먼저 골랐으면 옛 물음에 이어지지 않는다.
    pub(super) fn precedes(
        &self,
        snapshot: &WorkSnapshot,
        known: &[Project],
        current: &Said,
    ) -> bool {
        before::previous(snapshot.said.iter(), current).is_some_and(|reply| {
            reply.number == self.number && reply.answers.contains(&self.last_asked)
        }) && snapshot
            .said
            .iter()
            .any(|s| s.number == self.original.id.number && s.workspace == current.workspace)
            && snapshot.parts.contains(&self.original)
            && self.visible(known)
    }

    pub(super) fn before(&self, hearing: &Hearing<'_>, clauses: &[&Clause]) -> Option<Before> {
        let first = clauses[0];
        if first.part.id.number != hearing.numbers[0]
            || first.part.id.order != 1
            || first.locked.is_some()
            || !first.named.is_empty()
        {
            return None;
        }
        let names = hearing.env.context.locked_names().ok()?;
        if names.mask(&self.speech) != self.speech {
            return None;
        }
        Before::new(
            self.speech.clone(),
            &self.answer,
            Some((self.saw.clone(), names)),
        )
    }

    pub(super) fn may_send(&self, before: &Before, port: &dyn ProjectContextPort) -> bool {
        port.known().is_ok_and(|known| {
            self.visible(&known)
                && crate::domain::project_context::locked_names::LockedNames::new(&known, None, &[])
                    .mask(&self.speech)
                    == self.speech
        }) && before.may_send(Some(port))
    }

    fn offers_change(&self) -> bool {
        let original = &self.original.text;
        !clauses::asks_status(&original.to_lowercase())
            && (clauses::request(original) || !original.trim_end().ends_with(['?', '？']))
            && self.proposed
    }

    pub(super) fn accepts(&self, turn: &Turn, input: &Input) -> bool {
        turn.continues
            && input.before.is_some()
            && self.owner.id == turn.project
            && input.includes(&turn.project)
            && self.offers_change()
            && confirmation(&turn.text)
    }

    /// 묻던 조각의 판을 올려 맡긴다. 새로 들었다고 적는 번호는 확인한 말의 번호뿐이다.
    pub(super) fn plan(
        &self,
        env: &ManyContext<'_>,
        project: &Project,
        part: &mut SpeechPart,
        conditions: &[SpeechPart],
        batch: &mut WorkBatch,
    ) -> Result<String> {
        let mut original = self.original.clone();
        original.version = original
            .version
            .checked_add(1)
            .context("akra_work_changed")?;
        let goal = before::join(&self.speech, &apply::goal(part, conditions.iter()));
        match apply::start(env, &mut original, project, goal) {
            Ok(work) => {
                part.project = Some(self.owner.clone());
                part.state = PartState::Answered;
                part.work_id = Some(work.id.clone());
                batch.works.push(work);
                batch.parts.push(original);
                Ok(format!(
                    "{}에 맡겼습니다. {}",
                    label(project),
                    cut(&self.speech, 100)
                ))
            }
            Err(issue) => {
                part.state = PartState::Unheard;
                Ok(format!("{} · {}", label(project), issue.guidance()))
            }
        }
    }
}

/// 짧은 동의로 시작할 수 있는 것은 실제로 물은 변경 하나뿐이다.
/// "기획을 시작하기 전에 기록을 검색할까요?"에서 앞부분은 동의할 대상이 아니다.
pub(super) fn proposal(question: &str, owner: &Project) -> bool {
    let text = without_subject(question.trim(), owner).to_lowercase();
    let Some(action) = text.strip_suffix(['?', '？']).map(str::trim_end) else {
        return false;
    };
    if action.contains(['?', '？'])
        || clauses::negative(action)
        || clauses::conditional(action)
        || action
            .split_whitespace()
            .any(|word| matches!(word, "or" | "instead"))
    {
        return false;
    }
    if let Some(stem) = action
        .strip_suffix("까요")
        .or_else(|| action.strip_suffix("까"))
    {
        return korean_proposal(stem);
    }
    let last = action
        .rsplit(['.', '。', '!', '！'])
        .next()
        .unwrap_or_default()
        .trim();
    [
        "shall i plan ",
        "should i plan ",
        "would you like me to plan ",
        "do you want me to plan ",
    ]
    .iter()
    .any(|opening| last.starts_with(opening))
}

// 앞에 나온 대상의 이름과 조사만 걷어 낸다. "언제나파랑에 언제"에서 둘째 "언제"는 남는다.
fn without_subject<'a>(text: &'a str, owner: &Project) -> &'a str {
    std::iter::once(&owner.name)
        .chain(&owner.aliases)
        .map(|name| name.trim())
        .filter(|name| !name.is_empty())
        .filter_map(|name| text.strip_prefix(name))
        .filter_map(|rest| {
            ["에 ", "에는 ", "에서 ", "의 ", "은 ", "는 "]
                .iter()
                .find_map(|particle| rest.strip_prefix(particle))
        })
        .min_by_key(|s| s.len())
        .unwrap_or(text)
}

// "찾아볼까요, 기획할까요?"처럼 둘 중에 고르거나 내용을 더 물으면 "네"만으로는 부족하다.
fn korean_proposal(stem: &str) -> bool {
    if stem
        .split(|c: char| !c.is_alphanumeric())
        .any(|word| word.ends_with('까') || word.ends_with("까요"))
        || [
            "아니면",
            "또는",
            "혹은",
            "어떤",
            "어느",
            "어떻게",
            "어디",
            "언제",
            "무엇",
            "뭘",
            "몇 ",
        ]
        .iter()
        .any(|marker| stem.contains(marker))
    {
        return false;
    }
    [
        "기획할",
        "기획해 드릴",
        "기획해드릴",
        "기획해도 될",
        "기획을 진행할",
        "기획해 볼",
        "기획해볼",
        "기획을 시작할",
        "기획을 시작해도 될",
        "넣을",
        "추가할",
        "만들",
        "바꿀",
        "고칠",
        "구현할",
    ]
    .iter()
    .any(|ending| stem.ends_with(ending))
}

// 확인에 새 부탁이나 부정이 섞이면 모델의 continues만으로 앞의 일을 시작하지 않는다.
pub(super) fn confirmation(text: &str) -> bool {
    let lower = text
        .trim()
        .trim_end_matches(['.', '!', '。', '！'])
        .to_lowercase();
    let yes = [
        "네",
        "예",
        "응",
        "좋아요",
        "이대로",
        "그렇게 해요",
        "맞아요",
        "그래",
        "그래요",
        "yes",
        "ok",
        "okay",
    ];
    if yes.contains(&lower.as_str()) {
        return true;
    }
    let rest = yes
        .iter()
        .find_map(|word| {
            lower
                .strip_prefix(word)
                .filter(|tail| tail.starts_with([',', ' ']))
        })
        .map(|s| s.trim_start_matches([',', ' ']))
        .unwrap_or(&lower);
    let rest = rest
        .strip_prefix("이대로 ")
        .or_else(|| rest.strip_prefix("그렇게 "))
        .unwrap_or(rest);
    matches!(
        rest,
        "기획해 줘"
            | "기획해줘"
            | "기획해 주세요"
            | "기획해주세요"
            | "기획해줘요"
            | "해 줘"
            | "해줘"
            | "해 주세요"
            | "해주세요"
            | "진행해 줘"
            | "진행해 주세요"
            | "진행해주세요"
            | "go ahead"
            | "please do"
    )
}

/// 확인할 말 앞뒤의 보류나 조건을 잘라 내지 않는다. 공통 조건은 goal에 들어가고,
/// 다른 프로젝트를 명확히 지목한 절만 별개의 부탁으로 남길 수 있다.
fn separate(clauses: &[Clause], part: &SpeechPart, owner: &str) -> bool {
    clauses
        .iter()
        .filter(|c| c.part.id.number == part.id.number && c.part.id != part.id)
        .all(|c| {
            !c.protected
                && (clauses::shared(&c.part.text)
                    || matches!(c.named.as_slice(), [id] if id != owner))
        })
}

impl Hearing<'_> {
    /// 직전 물음 뒤의 첫 발화가 쉼표로 나뉘어도 같은 답이다. 다른 카드에 답하려면
    /// 해당 절에서 프로젝트를 지목해야 한다. 화면에서 직접 고른 답은 이 경로를 거치지 않는다.
    pub(super) fn ambiguous_decision(&self, clause: &Clause, turn: &Turn) -> bool {
        turn.continues
            || (self.question.is_some()
                && clause.part.id.number == self.numbers[0]
                && clause.named.is_empty())
    }

    pub(super) fn valid_plan(
        &self,
        clauses: &[Clause],
        part: &SpeechPart,
        turn: &Turn,
        input: &Input,
    ) -> bool {
        if !turn.work_id.is_empty() || !turn.answers.is_empty() || !turn.cites.is_empty() {
            return false;
        }
        if !turn.continues {
            return clauses::request(&part.text);
        }
        part.id.number == self.numbers[0]
            && part.id.order == 1
            && separate(clauses, part, &turn.project)
            && self
                .question
                .as_ref()
                .is_some_and(|q| q.accepts(turn, input))
    }

    /// 다른 창이 같은 조각을 먼저 같은 프로젝트에 맡겼다. 이때는 확인한 말만 받아 적는다.
    /// 묶음의 다른 부탁을 버리거나 이미 시작한 일을 덮어쓰지 않는다.
    pub(super) fn acknowledge_choice(&self, batch: &mut WorkBatch) -> Result<bool> {
        let Some(question) = &self.question else {
            return Ok(false);
        };
        let [original, yes] = batch.parts.as_slice() else {
            return Ok(false);
        };
        if original.id != question.original.id
            || original.state != PartState::Assigned
            || yes.state != PartState::Answered
            || yes.work_id != original.work_id
            || !self.store.snapshot(0)?.parts.contains(original)
            || !self.env.current(self.locks)
        {
            return Ok(false);
        }
        batch.works.clear();
        batch.parts.remove(0);
        batch.said[0].text = "이미 같은 프로젝트에 맡겼습니다.".into();
        Ok(true)
    }

    pub(super) fn remember(
        &self,
        listener: &ListenService,
        clauses: &[Clause],
        replies: &[Heard],
        batch: &WorkBatch,
        number: u64,
    ) {
        let question = self.question_for(clauses, replies, batch, number);
        *listener
            .question
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = question;
    }

    // 한 번 더 되물었다면 앞서 확인한 주인을 잇는다. 후보가 하나 남았다는 것만으로는 부족하다.
    fn question_target(
        &self,
        clause: &Clause,
        turn: &Turn,
        input: &Input,
        part: &SpeechPart,
    ) -> Option<(&Project, Option<&Question>)> {
        // 처음에 고르는 단추를 보인 경우(Asking)도 앞의 부탁으로 남긴다.
        // 단추를 먼저 누른 경우에는 precedes에서 조각의 판이 달라져 이미 제외됐다.
        let (id, prior) = if turn.continues {
            let prior = self.question.as_ref()?;
            if input.before.is_none()
                || part.id.number != self.numbers[0]
                || part.id.order != 1
                || part.state != PartState::Answered
                || turn.action != Action::Talk
                || clauses::request(&part.text)
                || clauses::local(&part.text)
                || clauses::points(&part.text)
            {
                return None;
            }
            (&prior.owner.id, Some(prior))
        } else {
            let id = match clause.named.as_slice() {
                [id] => id,
                [] if clauses::local(&turn.text)
                    && self
                        .snapshot
                        .said
                        .iter()
                        .any(|s| s.number == turn.number && s.text.trim() == turn.text) =>
                {
                    clause.current.as_ref()?
                }
                [] if clauses::points(&turn.text) => clause.previous.as_ref()?,
                _ => return None,
            };
            (id, None)
        };
        if (!turn.project.is_empty() && turn.project != *id) || !input.includes(id) {
            return None;
        }
        let owner = self.known.iter().find(|p| p.id == *id && !p.locked)?;
        Some((owner, prior))
    }

    fn question_for(
        &self,
        clauses: &[Clause],
        replies: &[Heard],
        batch: &WorkBatch,
        number: u64,
    ) -> Option<Question> {
        let mut asked = clauses.iter().filter_map(|c| {
            let heard = replies.iter().find(|h| h.turns.contains_key(&c.part.id))?;
            let t = &heard.turns[&c.part.id];
            (t.action == Action::Ask
                || (t.action == Action::Talk && t.reply.trim_end().ends_with(['?', '？'])))
            .then_some((c, t, heard))
        });
        let (clause, turn, heard) = asked.next()?;
        if asked.next().is_some()
            || clause.locked.is_some()
            || clauses::negative(&turn.text)
            || clauses::quoted(&turn.text)
            || clauses::conditional(&turn.text)
            || clauses::shared(&turn.text)
        {
            return None;
        }
        let original = batch.parts.iter().find(|p| p.id == clause.part.id)?;
        if original.work_id.is_some()
            || !matches!(original.state, PartState::Asking | PartState::Answered)
        {
            return None;
        }
        if batch
            .parts
            .iter()
            .any(|p| p.state == PartState::Asking && p.id != original.id)
        {
            return None;
        }
        let (owner, prior) = self.question_target(clause, turn, &heard.input, original)?;
        if !separate(clauses, original, &owner.id) {
            return None;
        }
        let answer = asked_text(original, clause, turn, owner)?;
        // Asking에서 남기는 물음은 confirm의 고정 문구다. 프로젝트 이름은 해석하지 않는다.
        let proposed = original.state == PartState::Asking || proposal(&answer, owner);
        let mut saw = heard.input.shown();
        saw.insert(owner.id.clone());
        for c in clauses
            .iter()
            .filter(|c| heard.turns.contains_key(&c.part.id))
        {
            saw.extend(c.named.iter().cloned());
        }
        let mut generations: BTreeSet<_> = self
            .known
            .iter()
            .filter(|p| heard.input.includes(&p.id) || saw.iter().any(|s| is_project(s, &p.id)))
            .map(key)
            .collect();
        let mut speech = apply::goal(original, batch.parts.iter());
        if let Some(p) = prior {
            generations.extend(p.generations.iter().cloned());
            speech = before::join(&p.speech, &speech);
        }
        Some(Question {
            number,
            last_asked: original.id.number,
            original: prior.map_or(original, |p| &p.original).clone(),
            owner: key(owner),
            speech,
            answer,
            proposed,
            saw,
            generations,
        })
    }
}

/// 실제로 보여 준 물음만 잇는다. 화면에서 잘린 문장이나 일반 프로젝트 선택은 쓰지 않는다.
fn asked_text(part: &SpeechPart, clause: &Clause, turn: &Turn, owner: &Project) -> Option<String> {
    if turn.action == Action::Ask
        && clause.named.len() == 1
        && part.candidates.len() == 1
        && clauses::request(&turn.text)
    {
        return Some(confirm(owner));
    }
    (part.state == PartState::Answered
        && turn.reply.chars().count() <= 300
        && turn.reply.trim_end().ends_with(['?', '？']))
    .then(|| turn.reply.clone())
}

pub(super) fn confirm(p: &Project) -> String {
    format!("{}에 이 변경을 기획할까요?", label(p))
}
