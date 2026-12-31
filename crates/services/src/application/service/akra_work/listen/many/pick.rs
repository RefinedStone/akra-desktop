//! 사람이 본 조각의 판과 앞 일의 revision은 서로 다른 확인이다. 이름으로 일을 옮기지 않는다.
use super::*;
use crate::application::port::inbound::akra_work_host_port::{SayRequest, SayResponse};
use crate::domain::akra_work::share::{Execution, stop_change};

type Assigned = (SayResponse, Vec<Attempt>);

pub(in crate::application::service::akra_work) fn assign(
    ledger: &dyn AkraWorkStorePort,
    env: &ManyContext<'_>,
    request: &SayRequest,
) -> Result<Assigned> {
    let pick = request
        .assignment
        .as_ref()
        .context("akra_assignment_missing")?;
    ensure!(
        request.project_id.is_none() && request.question_number.is_none(),
        "akra_assignment_mixed"
    );
    let store = ledger.many().context("akra_many_projects_not_connected")?;
    let locks = env.projects.lock_changes();
    let snapshot = store.snapshot(0)?;
    let next = pick.version.checked_add(1).context("akra_work_changed")?;
    let id = pick.part_id.work_id(next);
    let replay = |view: &WorkSnapshot| {
        let answered = view.said.iter().find(|s| {
            s.who == Speaker::Me
                && s.work_id.as_ref() == Some(&id)
                && s.question_number == Some(pick.part_id.number)
                && s.project_id.as_ref() == Some(&pick.project.id)
                && s.text == request.text
                && s.workspace == request.workspace
        })?;
        let _owner = view
            .works
            .iter()
            .find(|w| w.id == id && w.project_id.as_ref() == Some(&pick.project))?;
        if let Some(stop) = &pick.previous {
            view.works.iter().find(|w| {
                w.id == stop.work_id && w.revision == stop.revision && w.stage == WorkStage::Stopped
            })?;
        }
        Some((
            SayResponse {
                number: answered.number,
            },
            vec![],
        ))
    };
    if let Some(answer) = replay(&snapshot) {
        return Ok(answer);
    }
    let known = env.context.known()?;
    let project = known
        .iter()
        .find(|p| key(p) == pick.project)
        .context("akra_project_changed")?;
    let mut part = snapshot
        .parts
        .iter()
        .find(|p| p.id == pick.part_id && p.version == pick.version)
        .context("akra_work_changed")?
        .clone();
    let mut batch = WorkBatch::default();
    let mut line = format!("{}에 맡겼습니다.", label(project));
    if let Some(stop) = &pick.previous {
        ensure!(
            part.state == PartState::Assigned
                && part.work_id.as_ref() == Some(&stop.work_id)
                && part.project.as_ref() != Some(&pick.project),
            "akra_work_changed"
        );
        let mut old = snapshot
            .works
            .iter()
            .find(|w| {
                w.id == stop.work_id
                    && w.project_id == part.project
                    && w.revision == stop.revision
                    && !card::closed(w)
            })
            .context("akra_work_changed")?
            .clone();
        let before = old.project_id.as_ref().context("akra_project_changed")?;
        ensure!(
            known.iter().any(|p| key(p) == *before),
            "akra_project_changed"
        );
        // PR과 합쳐진 조각은 앞 일의 역사다. 새 저장소로 옮기지 않는다.
        old.stage = WorkStage::Stopped;
        old.questions.clear();
        for chunk in &mut old.chunks {
            if !matches!(chunk.state, ChunkState::Merged | ChunkState::Dropped) {
                chunk.state = ChunkState::Dropped;
                chunk.attempt_id = None;
                chunk.note = Some("다른 프로젝트에 다시 맡겼습니다.".into());
            }
        }
        batch.attempts = snapshot
            .attempts
            .iter()
            .filter(|a| a.work_id == old.id)
            .filter_map(|a| stop_change(a, Execution::Unknown))
            .collect();
        batch.works.push(old);
        line.push_str(" 앞 일은 멈췄습니다. 이미 연 PR과 합친 내용은 앞 일에 남습니다.");
    } else {
        ensure!(
            pick.matches_pick(&part, &key(project)),
            "akra_project_changed"
        );
    }
    part.version = next;
    let goal = apply::goal(&part, snapshot.parts.iter());
    let work = apply::start(env, &mut part, project, goal)?;
    let mut choice = apply::reply(vec![], request.text.clone(), env.now);
    choice.who = Speaker::Me;
    choice.workspace = request.workspace.clone();
    choice.project_id = Some(project.id.clone());
    choice.question_number = Some(part.id.number);
    choice.work_id = Some(work.id.clone());
    let mut answer = apply::reply(vec![part.id.number], line, env.now);
    answer.work_id = Some(work.id.clone());
    batch.works.push(work);
    batch.parts.push(part);
    batch.said = vec![choice, answer];
    ensure!(env.current(locks), "akra_project_changed");
    match store.commit(&batch, Default::default()) {
        Ok(saved) => Ok((
            SayResponse {
                number: saved.numbers[0],
            },
            batch.attempts,
        )),
        Err(AkraWorkStoreError::Stale) => replay(&store.snapshot(0)?).context("akra_work_changed"),
        Err(error) => Err(error.into()),
    }
}
