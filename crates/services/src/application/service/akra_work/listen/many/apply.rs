//! 한 조각에 담을 수 있는 원문은 자기 절과 확인한 공통 조건뿐이다.
use super::*;
use crate::application::port::inbound::project_context_port::PutPieceRequest;
use crate::domain::project_context::{
    Piece, PieceAuthor, PieceKind, SourceKind, rules::validate_piece,
};

pub(super) fn reply(answers: Vec<u64>, text: String, at: i64) -> Said {
    Said {
        number: 0,
        who: Speaker::Akra,
        text,
        at,
        work_id: None,
        workspace: None,
        answers,
        read_pieces: vec![],
        project_candidates: vec![],
        project_id: None,
        question_number: None,
    }
}

pub(super) fn start(
    env: &ManyContext<'_>,
    part: &mut SpeechPart,
    project: &Project,
    goal: String,
) -> Result<Work, RepositoryIssue> {
    let owner = key(project);
    let (name, repository) = env.projects.resolve(&owner, None)?;
    let id = part.id.work_id(part.version);
    part.state = PartState::Assigned;
    part.project = Some(owner.clone());
    part.work_id = Some(id.clone());
    part.candidates.clear();
    Ok(Work {
        id,
        version: 0,
        project: name,
        project_id: Some(owner),
        repository: Some(repository),
        goal,
        check: None,
        revision: 1,
        stage: WorkStage::Deciding,
        decisions: vec![],
        chunks: vec![],
        questions: vec![],
        sheet: vec![],
        budget: env.budget.clone(),
    })
}

pub(super) fn goal<'a>(part: &SpeechPart, others: impl Iterator<Item = &'a SpeechPart>) -> String {
    let shared = others.filter(|p| {
        p.id.number == part.id.number
            && p.id != part.id
            && p.state == PartState::Answered
            && clauses::shared(&p.text)
    });
    std::iter::once(part.text.as_str())
        .chain(shared.map(|p| p.text.as_str()))
        .collect::<Vec<_>>()
        .join("\n")
}

/// 결정으로 보관할 때에도 모델이 줄이거나 바꾼 글, 다른 절의 글은 보관하지 않는다.
fn reservation(
    project: &Project,
    part: &SpeechPart,
    said_at: i64,
    at: i64,
) -> Option<PendingPiece> {
    let id = format!(
        "said-{}-{}/decision/{}",
        part.id.number, part.id.order, part.version
    );
    let piece = Piece {
        id: id.clone(),
        project_id: project.id.clone(),
        kind: PieceKind::Decision,
        ask: Some(format!(
            "사람이 한 말 (말 {}-{})",
            part.id.number, part.id.order
        )),
        text: part.text.clone(),
        source_kind: SourceKind::Said,
        source_ref: part.id.number.to_string(),
        source_version: None,
        seen_at: at,
        said_at: Some(said_at),
        author: PieceAuthor::Person {},
        covered_by: None,
        pinned: false,
    };
    validate_piece(&piece).ok()?;
    Some(PendingPiece {
        id,
        request: PutPieceRequest {
            piece,
            covers: None,
            current_project: Some(project.id.clone()),
            expected_generation: project.generation,
        },
    })
}

impl Hearing<'_> {
    pub(super) fn unheard(&self, clauses: &[Clause]) -> WorkBatch {
        WorkBatch {
            parts: clauses.iter().map(|c| c.part.clone()).collect(),
            said: vec![reply(
                self.numbers.clone(),
                "프로젝트 상태가 바뀌어 아직 듣지 못했습니다. 다시 말씀해 주세요.".into(),
                self.env.now,
            )],
            ..Default::default()
        }
    }

    fn ask(&self, part: &mut SpeechPart, clause: &Clause, input: &Input) -> String {
        part.state = PartState::Asking;
        part.project = None;
        part.candidates = self
            .known
            .iter()
            .filter(|p| {
                input.includes(&p.id)
                    && if !clause.named.is_empty() {
                        clause.named.contains(&p.id)
                    } else {
                        !clauses::points(&part.text) || clause.previous.as_ref() == Some(&p.id)
                    }
            })
            .map(|p| PartCandidate {
                project: key(p),
                name: (!p.locked).then(|| p.name.clone()),
            })
            .collect();
        if part.candidates.is_empty() {
            "어느 프로젝트인가요? 프로젝트 이름을 함께 말씀해 주세요.".into()
        } else if !clauses::request(&part.text) {
            "어느 프로젝트의 기록을 볼까요?".into()
        } else {
            "어느 프로젝트에 맡길까요?".into()
        }
    }

    /// 모델의 선택만으로는 저장소를 열지 않는다. 모호한 이름에 앞선 프로젝트나 폴더를 대입하지 않는다.
    fn target(&self, clause: &Clause, input: &Input, turn: &Turn) -> Option<&Project> {
        let id = turn.project.as_str();
        // 정정 안내에는 확정된 프로젝트가 없다. 다음 듣기에서 이 대상을 물려받지 않는다.
        if turn.action == Action::Correct || !input.includes(id) {
            return None;
        }
        let grounded = match clause.named.as_slice() {
            [only] => only == id,
            [] => {
                let question = input
                    .works
                    .iter()
                    .find(|w| w.card.id == turn.work_id && w.project == id);
                let pointing = clauses::points(&turn.text);
                let alone = self
                    .snapshot
                    .said
                    .iter()
                    .find(|s| s.number == turn.number)
                    .is_some_and(|s| s.text.trim() == turn.text);
                ((turn.action == Action::Decide || turn.action == Action::Reply)
                    && question.is_some())
                    || (pointing && clause.previous.as_deref() == Some(id))
                    || (alone
                        && !pointing
                        && clause.current.as_deref() == Some(id)
                        && clauses::local(&turn.text))
            }
            _ => false,
        };
        self.known.iter().find(|p| grounded && p.id == id)
    }

    pub(super) fn apply(
        &self,
        listener: &ListenService,
        clauses: &[Clause],
        replies: &[Heard],
    ) -> Result<WorkBatch> {
        let mut batch = WorkBatch::default();
        let mut lines = Vec::new();
        let mut spoken = reply(self.numbers.clone(), String::new(), self.env.now);
        let heard = |part: &SpeechPart| {
            replies
                .iter()
                .find_map(|h| h.turns.get(&part.id).map(|t| (t, &h.input)))
        };
        let mut reject = BTreeSet::new();
        // 원문 전체에서 금지나 조건을 빼면 남은 부탁의 뜻이 달라질 수 있다.
        for c in clauses {
            let text = &c.part.text;
            let Some((t, input)) = heard(&c.part) else {
                if c.protected
                    || clauses::negative(text)
                    || clauses::conditional(text)
                    || clauses::shared(text)
                    || clauses::quoted(text)
                {
                    reject.insert(c.part.id.number);
                }
                continue;
            };
            // 다른 절에서 "승인을 받은 뒤에만", "배포하지 마"를 제외하거나 되묻는 동안
            // 나머지를 먼저 맡기지 않는다. 별도 프로젝트에만 내린 금지는 그 프로젝트에 한정한다.
            let restricts = (clauses::negative(text) || clauses::conditional(text))
                && !matches!(t.action, Action::Common | Action::Plan | Action::Decide)
                && clauses
                    .iter()
                    .filter(|other| other.part.id.number == t.number && other.part.id != c.part.id)
                    .any(|other| {
                        let changes = heard(&other.part).is_some_and(|(turn, _)| {
                            matches!(turn.action, Action::Plan | Action::Decide)
                                || (turn.action == Action::Ask
                                    && clauses::request(&other.part.text))
                        });
                        changes
                            && (c.named.len() != 1
                                || other.named.len() != 1
                                || c.named == other.named)
                    });
            if restricts
                || (matches!(t.action, Action::Plan | Action::Decide)
                    && (clauses::negative(text) || clauses::quoted(text)))
                || (clauses::shared(text) != (t.action == Action::Common))
                || (t.action == Action::Common && (!c.named.is_empty() || clauses::quoted(text)))
                || (t.action == Action::Skip && !clauses::negative(text) && !clauses::quoted(text))
                || (t.action == Action::Decide && self.ambiguous_decision(c, t))
                || (t.action == Action::Plan && !self.valid_plan(clauses, &c.part, t, input))
            {
                reject.insert(t.number);
            }
        }
        let conditions: Vec<_> = clauses
            .iter()
            .filter_map(|c| {
                let (t, _) = heard(&c.part)?;
                if t.action != Action::Common {
                    return None;
                }
                let mut part = c.part.clone();
                part.state = PartState::Answered;
                Some(part)
            })
            .collect();
        for shared in &conditions {
            let (common, input) = heard(shared).unwrap();
            let needed: BTreeSet<_> = clauses
                .iter()
                .filter_map(|c| heard(&c.part))
                .filter(|(t, _)| {
                    t.number == common.number
                        && t.action == Action::Plan
                        && input.includes(&t.project)
                })
                .map(|(t, _)| &t.project)
                .collect();
            if needed != common.applies_to.iter().collect() {
                reject.insert(common.number);
            }
        }
        let mut updates = BTreeMap::<String, Vec<Choice>>::new();
        let mut corrected = BTreeSet::new();
        for c in clauses {
            let mut part = c.part.clone();
            let number = part.id.number;
            let answer = heard(&part).filter(|_| !reject.contains(&number));
            let correction = answer.is_some_and(|(t, _)| t.action == Action::Correct);
            let message = match answer {
                None => "아직 듣지 못함. 이 부분을 따로 말씀해 주세요.".into(),
                Some((turn, input)) => self.apply_one(
                    &mut updates,
                    c,
                    &mut part,
                    turn,
                    input,
                    &conditions,
                    &mut batch,
                    &mut spoken,
                )?,
            };
            // 안내는 원래 말마다 한 번만 한다. 정정 절의 번호와 원문은 모두 장부에 남긴다.
            if !correction || corrected.insert(number) {
                lines.push(message);
            }
            batch.parts.push(part);
        }
        // 같은 일의 서로 다른 물음에 답한 절도 한 판으로 바꾼다.
        for (id, choices) in updates {
            let mut work = self
                .snapshot
                .works
                .iter()
                .find(|w| w.id == id)
                .context("akra_work_missing")?
                .clone();
            batch.attempts.extend(change_decisions(
                &mut work,
                &choices,
                listener.ledger.as_ref(),
            )?);
            let same: Vec<_> = choices
                .iter()
                .filter(|choice| {
                    batch.parts.iter().any(|p| {
                        p.work_id.as_ref() == Some(&id) && is_said(&p.text, &choice.answer)
                    })
                })
                .map(|a| &a.decision_id)
                .collect();
            let attempts = self
                .snapshot
                .attempts
                .iter()
                .filter(|a| a.work_id == id)
                .cloned()
                .collect();
            batch.attempts.extend(said_again(attempts, &same));
            batch.works.push(work);
        }
        spoken.text = lines.join("\n");
        if !spoken.read_pieces.is_empty() {
            let shown = replies
                .iter()
                .flat_map(|heard| heard.input.shown())
                .collect();
            batch.source_projects = input::source_projects(&self.known, &spoken, shown);
        }
        batch.said.push(spoken);
        Ok(batch)
    }

    #[allow(clippy::too_many_arguments)]
    fn apply_one(
        &self,
        updates: &mut BTreeMap<String, Vec<Choice>>,
        clause: &Clause,
        part: &mut SpeechPart,
        turn: &Turn,
        input: &Input,
        conditions: &[SpeechPart],
        batch: &mut WorkBatch,
        spoken: &mut Said,
    ) -> Result<String> {
        if turn.action == Action::Plan && turn.continues {
            let question = self.question.as_ref().context("akra_work_changed")?;
            let owner = self
                .known
                .iter()
                .find(|p| key(p) == question.owner)
                .context("akra_project_changed")?;
            return question.plan(self.env, owner, part, conditions, batch);
        }
        let project = self.target(clause, input, turn);
        let name = project.map(label).unwrap_or("프로젝트");
        part.project = project.map(key);
        if matches!(turn.action, Action::Ask | Action::Talk)
            && let [id] = clause.named.as_slice()
            && (turn.project.is_empty() || turn.project == *id)
            && let Some(owner) = self
                .known
                .iter()
                .find(|p| !p.locked && p.id == *id && input.includes(id))
        {
            if turn.action == Action::Ask && clauses::request(&part.text) {
                self.ask(part, clause, input);
                return Ok(follow_up::confirm(owner));
            }
            // 프로젝트를 아는 상태에서 변경할지 물은 경우에는 기록을 고르는 단추를 만들지 않는다.
            if follow_up::proposal(&turn.reply, owner)
                && !clauses::negative(&part.text)
                && !clauses::quoted(&part.text)
            {
                part.project = Some(key(owner));
                part.state = PartState::Answered;
                return Ok(cut(&turn.reply, 300));
            }
        }
        if matches!(turn.action, Action::Ask | Action::Plan) && project.is_none() {
            return Ok(self.ask(part, clause, input));
        }
        part.state = PartState::Answered;
        let message = match turn.action {
            Action::Plan => {
                let project = project.unwrap();
                let text = goal(part, conditions.iter());
                match start(self.env, part, project, text) {
                    Ok(work) => {
                        batch.works.push(work);
                        format!("{name}에 맡겼습니다. {}", cut(&part.text, 100))
                    }
                    Err(issue) => {
                        self.ask(part, clause, input);
                        format!("{name} · {}", issue.guidance())
                    }
                }
            }
            Action::Ask => self.ask(part, clause, input),
            Action::Decide => {
                let Some(p) = project else {
                    part.state = PartState::Unheard;
                    return Ok("어느 일의 물음에 답하셨는지 말씀해 주세요.".into());
                };
                if self.decide(p, turn, input, updates) {
                    part.work_id = Some(turn.work_id.clone());
                    format!("{name}의 결정에 반영했습니다.")
                } else {
                    part.state = PartState::Unheard;
                    "어느 물음의 답인지 확인하지 못했습니다. 물음에서 답해 주세요.".into()
                }
            }
            Action::Reply => {
                let mut evidence = vec![];
                let cited = !turn.cites.is_empty()
                    && turn.cites.iter().all(|id| {
                        if let Some(record) = input
                            .records
                            .iter()
                            .find(|r| r.id == *id && r.project == turn.project)
                        {
                            evidence.push(record.piece.clone());
                            true
                        } else {
                            input
                                .works
                                .iter()
                                .any(|w| w.project == turn.project && w.card.id == *id)
                        }
                    });
                if !cited || project.is_none() || turn.reply.trim().is_empty() {
                    "출처 없음. 기록에서 확인하지 못했습니다. 어느 프로젝트인지 말씀해 주세요."
                        .into()
                } else {
                    spoken.read_pieces.extend(evidence);
                    format!("{name} · {}", cut(&turn.reply, 500))
                }
            }
            Action::Skip => "제외한 부분은 맡기지 않았습니다.".into(),
            Action::Common => format!("함께 지킬 조건 · {}", part.text),
            Action::Correct => "옮길 일을 골라 ‘고쳐 맡기기’에서 프로젝트를 선택해 주세요.".into(),
            Action::Talk if clauses::request(&part.text) => {
                part.state = PartState::Unheard;
                "부탁하신 변경을 확인하지 못했습니다. 프로젝트와 내용을 따로 말씀해 주세요.".into()
            }
            Action::Talk => {
                if turn.reply.trim().is_empty() {
                    "조금 더 말씀해 주세요.".into()
                } else {
                    cut(&turn.reply, 300)
                }
            }
        };
        if let Some(p) = project
            && turn.keep == part.text
            && part.state == PartState::Answered
            && matches!(turn.action, Action::Decide | Action::Talk)
            && !clauses::quoted(&part.text)
            && let Some(piece) = reservation(p, part, clause.said_at, self.env.now)
        {
            batch.pieces.push(piece);
        }
        Ok(message)
    }

    fn decide(
        &self,
        p: &Project,
        turn: &Turn,
        input: &Input,
        updates: &mut BTreeMap<String, Vec<Choice>>,
    ) -> bool {
        let Some(info) = input
            .works
            .iter()
            .find(|w| w.card.id == turn.work_id && w.project == p.id)
        else {
            return false;
        };
        let Some(before) = self.snapshot.works.iter().find(|w| {
            w.id == turn.work_id
                && w.project_id == Some(key(p))
                && !card::closed(w)
                && w.revision == info.card.revision
        }) else {
            return false;
        };
        let mut seen = HashSet::new();
        if turn.answers.is_empty()
            || turn.answers.iter().any(|a| {
                !seen.insert(&a.decision_id)
                    || updates
                        .get(&before.id)
                        .is_some_and(|prior| prior.iter().any(|c| c.decision_id == a.decision_id))
                    || a.answer.trim().is_empty()
                    || !turn.text.contains(a.answer.trim())
                    || !info
                        .card
                        .decisions
                        .iter()
                        .any(|(id, _, _)| *id == a.decision_id)
            })
            || !decisions::complete(before, &info.card, &turn.text, &seen)
        {
            return false;
        }
        let mut choices = turn.answers.clone();
        if decisions::as_said(before, &mut choices, &turn.text).is_none() {
            return false;
        }
        updates
            .entry(before.id.clone())
            .or_default()
            .extend(choices);
        true
    }
}
