//! Local conversation entry points. Recording speech never waits for a model,
//! resolves a repository over the network, or grants an engine permission.
//! The listener reads the recorded speech on its own thread.
use std::sync::Arc;

use super::{AkraWorkHost, refused};
use crate::application::port::inbound::akra_work_host_port::{
    AkraWorkRequestError, AnswerRequest, CalledBot, DotRoom, ReadRequest, ReadResponse, SayRequest,
    SayResponse, StopRequest, StopResponse, WorkView,
};
use crate::application::port::outbound::akra_work_store_port::{AkraWorkStoreError, WorkChange};
use crate::application::service::akra_work::answer::plan::show_past;
use crate::application::service::akra_work::cycle::{MORE, dropped, thrown_by_person};
use crate::application::service::akra_work::dot_throw::FollowUp;
use crate::application::service::akra_work::listen::change_decision;
use crate::application::service::akra_work::unclean::Origins;
use crate::domain::akra_work::attempt::AttemptState;
use crate::domain::akra_work::engine::Engine;
use crate::domain::akra_work::{ChunkState, Said, Speaker, WorkStage};
use serde::de::DeserializeOwned;
use serde_json::Value;

/// 무엇이 잠겼는지 모르면 지난 기록으로 한 답을 보이지 않는다. 장부에는 그대로 있다.
const UNCHECKED: &str =
    "잠긴 프로젝트를 확인하지 못해 이 답을 보이지 않습니다. Akra 를 다시 열면 다시 확인합니다.";
/// Desktop cursors and acknowledgements are JavaScript safe integers.
const MAX_CURSOR: u64 = 9_007_199_254_740_991;

impl AkraWorkHost {
    pub(super) fn say(
        self: &Arc<Self>,
        request: SayRequest,
    ) -> Result<SayResponse, AkraWorkRequestError> {
        if request.text.trim().is_empty() {
            return Err(invalid("akra_speech_missing"));
        }
        if request
            .workspace
            .as_ref()
            .is_some_and(|workspace| workspace.trim().is_empty())
        {
            return Err(invalid("akra_workspace_missing"));
        }
        if request
            .project_id
            .as_ref()
            .is_some_and(|project| project.trim().is_empty())
        {
            return Err(invalid("akra_project_missing"));
        }
        if let Some(pick) = &request.assignment {
            use crate::application::service::akra_work::listen::many::{ManyContext, assign};
            let env = ManyContext {
                projects: self
                    .many_projects()
                    .ok_or_else(|| invalid("akra_assignment_unavailable"))?
                    .as_ref(),
                context: self
                    .project_context()
                    .ok_or_else(|| invalid("akra_project_unavailable"))?
                    .as_ref(),
                budget: self.work_budget(),
                now: (self.now)(),
            };
            let (saved, closed) =
                assign(self.store.as_ref(), &env, &request).map_err(decision_error)?;
            if let Some(prior) = &pick.previous {
                self.after_stop(&prior.work_id, closed);
            }
            self.changes.send_replace(());
            return Ok(saved);
        }
        // Keep the exact text and scope. C7 uses both as durable evidence when
        // a committed request loses its response; normalization breaks that.
        let said = Said {
            read_pieces: Vec::new(),
            project_candidates: Vec::new(),
            project_id: request.project_id,
            question_number: request.question_number,
            number: 0,
            who: Speaker::Me,
            text: request.text,
            at: (self.now)(),
            work_id: None,
            workspace: request.workspace,
            answers: Vec::new(),
        };
        let number = self.store.say(&said).map_err(store_error)?;
        self.changes.send_replace(());
        self.listen();
        Ok(SayResponse { number })
    }

    pub(super) fn answer(
        &self,
        request: AnswerRequest,
    ) -> Result<SayResponse, AkraWorkRequestError> {
        let mut work = self
            .store
            .work(&request.work_id)
            .map_err(store_error)?
            .ok_or_else(|| invalid("akra_work_missing"))?;
        if matches!(work.stage, WorkStage::Done | WorkStage::Stopped) {
            return Err(invalid("akra_work_closed"));
        }
        let question = work
            .questions
            .iter()
            .find(|question| question.id == request.question_id)
            .cloned()
            .ok_or_else(|| invalid("akra_question_missing"))?;
        let option = question
            .options
            .iter()
            .find(|option| option.id == request.option_id)
            .ok_or_else(|| invalid("akra_option_missing"))?;
        if option.label.trim().is_empty() {
            return Err(invalid("akra_option_missing"));
        }
        let said = Said {
            read_pieces: Vec::new(),
            project_candidates: Vec::new(),
            project_id: None,
            question_number: None,
            number: 0,
            who: Speaker::Me,
            text: option.label.clone(),
            at: (self.now)(),
            work_id: Some(work.id.clone()),
            workspace: work
                .repository
                .as_ref()
                .map(|repository| repository.workspace.0.clone()),
            answers: Vec::new(),
        };
        let attempts = match question.decision_id.as_deref() {
            Some(id) => change_decision(&mut work, id, &option.label, self.store.as_ref())
                .map_err(decision_error)?,
            None => Vec::new(),
        };
        // Only the person may extend a spent budget.
        if question.decision_id.is_none() && option.id == MORE {
            work.budget = self.work_budget();
        }
        // A new question must have a new ID. Removing this exact question and
        // appending the selected label share the same version-checked commit.
        // A stale/duplicate selection cannot consume a later question.
        work.questions
            .retain(|question| question.id != request.question_id);
        let number = self
            .store
            .save_and_say(&mut work, &attempts, &said)
            .map_err(store_error)?;
        self.throws.remember_choice(&work, &question, &option.id);
        self.changes.send_replace(());
        Ok(SayResponse { number })
    }

    /// Stop the named revision and release its attempts in one versioned
    /// write. Retain merged chunks and PR links as history. A lost reply can
    /// be retried without notifying a remote builder twice.
    pub(super) fn stop_work(
        self: &Arc<Self>,
        request: StopRequest,
    ) -> Result<StopResponse, AkraWorkRequestError> {
        let mut work = self
            .store
            .work(&request.work_id)
            .map_err(store_error)?
            .ok_or_else(|| invalid("akra_work_missing"))?;
        if work.revision != request.revision || work.stage == WorkStage::Done {
            return Err(invalid("akra_work_changed"));
        }
        let response = StopResponse {
            work_id: work.id.clone(),
        };
        if work.stage == WorkStage::Stopped {
            return Ok(response);
        }
        let attempts = self.store.attempts(Some(&work.id)).map_err(store_error)?;
        let closed = if work.project_id.is_some() {
            use crate::domain::akra_work::share::{Execution, stop_change};
            attempts
                .iter()
                .filter(|a| a.state != AttemptState::Passed)
                .filter_map(|a| stop_change(a, Execution::Unknown))
                .collect()
        } else {
            dropped(&attempts)
        };
        work.stage = WorkStage::Stopped;
        work.questions.clear();
        for chunk in &mut work.chunks {
            if !matches!(chunk.state, ChunkState::Merged | ChunkState::Dropped) {
                chunk.state = ChunkState::Dropped;
                chunk.attempt_id = None;
                chunk.note = Some("이 일을 그만두었습니다.".into());
            }
        }
        self.store
            .save(
                &mut work,
                WorkChange {
                    attempts: &closed,
                    ..Default::default()
                },
            )
            .map_err(store_error)?;
        self.after_stop(&work.id, closed);
        self.changes.send_replace(());
        Ok(response)
    }

    fn after_stop(self: &Arc<Self>, id: &str, closed: Vec<super::Attempt>) {
        self.throws.clear_choices(id);
        self.cycles.stop_work(id);
        if self.throws.projects.get().is_some() {
            self.start_cycle(id);
        }
        // The ledger is final even when a remote stop cannot be delivered.
        // Never wait for a network round trip before acknowledging the stop.
        for attempt in closed
            .into_iter()
            .filter(|a| a.engine == Engine::Dot && a.throw.is_some())
        {
            let host = self.clone();
            tokio::task::spawn_blocking(move || {
                if let Err(error) =
                    host.throws
                        .follow_up(&attempt.work_id, &attempt.id, FollowUp::Stop)
                {
                    tracing::warn!(%error, "could not notify the dot of a stopped work");
                }
            });
        }
    }

    /// Akra 의 말과 그 출처는 그때의 글이다. 그 뒤에 잠근 프로젝트의 이름을 가린다. 출처가 없는 말에도 이름이 있다: 찾은 기록의
    /// 이름들, 다른 폴더를 열라는 안내, 옛 대화만 인용한 답이다. 사람의 말은 바꾸지 않는다.
    fn hide_locked_names(&self, said: &mut [Said]) {
        let answers = said.iter_mut().filter(|it| it.who == Speaker::Akra);
        let mut answers = answers.peekable();
        let Some(port) = self.project_context().filter(|_| answers.peek().is_some()) else {
            return;
        };
        let Ok(names) = port.locked_names() else {
            tracing::warn!("the locked projects are not known; the sourced answers are left out");
            // 맥락의 장부가 상해도 다른 답은 읽을 수 있어야 한다.
            for said in answers {
                said.project_candidates.clear();
                if !said.read_pieces.is_empty() {
                    said.text = UNCHECKED.to_owned();
                    said.read_pieces.clear();
                }
            }
            return;
        };
        for said in answers {
            said.text = names.mask(&said.text);
            said.read_pieces.iter_mut().for_each(|it| names.hide(it));
            let candidates = said.project_candidates.iter_mut();
            candidates.for_each(|it| it.name = names.mask(&it.name));
        }
    }

    pub(super) fn read(&self, request: ReadRequest) -> Result<ReadResponse, AkraWorkRequestError> {
        if request.after > MAX_CURSOR {
            return Err(invalid("akra_cursor_invalid"));
        }
        let listening = self.listening();
        // Read speech first: a concurrent answer can leave a newer work in
        // this response, never newer speech paired with an older question.
        let mut said = self.store.said(request.after).map_err(store_error)?;
        self.hide_locked_names(&mut said);
        let works = self.store.works().map_err(store_error)?;
        let attempts = self.store.attempts(None).map_err(store_error)?;
        let works = works
            .into_iter()
            .map(|mut work| {
                show_past(&mut work);
                let dot_room = attempts
                    .iter()
                    .rev()
                    .filter(|attempt| attempt.work_id == work.id && attempt.engine == Engine::Dot)
                    .filter_map(|attempt| attempt.throw.as_ref())
                    .find(|throw| !throw.dot_id.is_empty() && !throw.room_id.is_empty())
                    .map(|throw| DotRoom {
                        dot_id: throw.dot_id.clone(),
                        room_id: throw.room_id.clone(),
                    });
                // 적었지만 아무도 부르지 않았다. "정하는 중" 이나 "하는 중" 이 아니다.
                let not_started = match work.stage {
                    WorkStage::Deciding => {
                        !attempts.iter().any(|attempt| attempt.work_id == work.id)
                    }
                    WorkStage::Doing => {
                        self.cycle.is_none()
                            && !thrown_by_person(&work)
                            && work.chunks.iter().all(|chunk| chunk.attempt_id.is_none())
                    }
                    _ => false,
                };
                let own: Vec<_> = attempts.iter().filter(|a| a.work_id == work.id).collect();
                let past_projects = Origins::of(&work, own.iter().copied()).of_texts(&work);
                let bots = own
                    .into_iter()
                    .filter(|a| !a.state.is_closed() && a.state != AttemptState::Passed)
                    .map(|a| CalledBot {
                        attempt_id: a.id.clone(),
                        chunk_id: a.chunk_id.clone(),
                        role: a.role,
                        engine: a.engine,
                        state: a.state,
                    })
                    .collect();
                WorkView {
                    work,
                    dot_room,
                    not_started,
                    bots,
                    past_projects,
                }
            })
            .collect();
        Ok(ReadResponse {
            delivery_proofs: Default::default(),
            projects: None,
            others: None,
            lock_changes: None,
            parts: None,
            answering: self.answering(),
            listening,
            old_codex: self.known_old_codex(),
            said,
            works,
        })
    }
}

pub(super) fn parse<T: DeserializeOwned>(params: Value) -> Result<T, AkraWorkRequestError> {
    serde_json::from_value(params).map_err(invalid)
}

fn invalid(reason: impl std::fmt::Display) -> AkraWorkRequestError {
    AkraWorkRequestError::InvalidParams(reason.to_string())
}

fn store_error(error: AkraWorkStoreError) -> AkraWorkRequestError {
    match error {
        AkraWorkStoreError::Storage(_) => refused(error),
        _ => invalid(error),
    }
}

fn decision_error(error: anyhow::Error) -> AkraWorkRequestError {
    match error.downcast::<AkraWorkStoreError>() {
        Ok(error) => store_error(error),
        Err(error) => invalid(error),
    }
}
