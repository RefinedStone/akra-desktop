//! 끝난 일에서 정한 것과 봇이 알려 준 사실을 프로젝트의 기록으로 돌려준다 (plan 65-D1 §6, M19 #4588). 모델을 부르지 않는다.
//! 실패해도 끝난 일은 끝난 일이다. 다 돌려준 일에는 표시를 남기고, 표시가 없는 일은 다음에 다시 한다.
use std::collections::BTreeSet;

use anyhow::Result;

use super::cycle::{self, Now};
use super::dot_throw::{contains_text, past_piece, protected_text};
use super::listen::DELEGATED;
use crate::application::port::inbound::project_context_port::{
    ListResponse, ProjectContextError, ProjectContextPort, PutPieceRequest,
};
use crate::application::port::outbound::akra_work_store_port::{AkraWorkStorePort, WorkChange};
use crate::domain::akra_work::attempt::{Attempt, AttemptState, Finding, Role};
use crate::domain::akra_work::engine::Engine;
use crate::domain::akra_work::{DecidedBy, Decision, Said, Speaker, Work, WorkStage};
use crate::domain::git_graph::is_git_commit_id;
use crate::domain::project_context::{
    Lend, Piece, PieceAuthor, PieceKind, Project, ProjectPlace, SourceKind,
};
use crate::domain::work_context::{external_resource_recognizers, extract_external_resources};

/// 열 수 없는 출처를 기다리는 시간이다. 합친 커밋은 사람이 받아 온 뒤에야 이 컴퓨터에 있다.
const WAIT_MS: i64 = 7 * 24 * 60 * 60_000;

/// 이 일의 dot 이 한 말에서 사실을 뽑은 시도이다. 일마다 하나이다.
pub(super) fn read_id(work_id: &str) -> String {
    format!("{work_id}/read")
}

/// 다 돌려주었다는 표시이다. 부른 봇은 없다. 표시가 없으면 사람이 지운 조각이 다시 생긴다.
fn given_id(work_id: &str) -> String {
    format!("{work_id}/given")
}

pub struct GiveBackService<'a> {
    pub ledger: &'a dyn AkraWorkStorePort,
    pub context: &'a dyn ProjectContextPort,
    pub now: i64,
}

/// 조각 하나와, 그것을 확인할 수 있는 출처들이다. 앞의 것부터 열어 보고 처음 열린 것을 적는다.
struct Found {
    piece: Piece,
    sources: Vec<(SourceKind, String)>,
}

impl GiveBackService<'_> {
    /// 끝났지만 다 돌려주지 않은 일이다. V2 전에 끝난 일도 여기에 있다.
    pub fn waiting(&self) -> Result<Vec<String>> {
        let attempts = self.ledger.attempts(None)?;
        let known: BTreeSet<&str> = attempts.iter().map(|it| it.id.as_str()).collect();
        let works = self.ledger.works()?.into_iter();
        let left = works.filter(|work| {
            work.stage == WorkStage::Done && !known.contains(given_id(&work.id).as_str())
        });
        Ok(left.map(|work| work.id).collect())
    }

    /// 꺼져 있으면 아무것도 하지 않는다. 한 일의 실패가 다른 일을 막지 않는다.
    pub fn give(&self, work_ids: &[String]) -> Result<()> {
        if work_ids.is_empty() || !self.context.status()?.enabled {
            return Ok(());
        }
        let listed = self.context.list()?;
        let said = self.ledger.said(0)?;
        for work_id in work_ids {
            if let Err(error) = self.give_one(work_id, &listed, &said) {
                // 오류의 글에는 기록의 글이 있을 수 있다.
                let kind = match error.downcast_ref::<ProjectContextError>() {
                    Some(ProjectContextError::Storage(_)) => "storage",
                    Some(_) => "changed",
                    None => "ledger",
                };
                tracing::warn!(kind, work = %work_id, "a finished work is given back later");
            }
        }
        Ok(())
    }

    fn give_one(&self, work_id: &str, listed: &ListResponse, said: &[Said]) -> Result<()> {
        let now = cycle::read(self.ledger, work_id)?;
        let given = given_id(work_id);
        if now.work.stage != WorkStage::Done || now.attempts.iter().any(|it| it.id == given) {
            return Ok(());
        }
        let Some(project) = project_of(&now.work, listed) else {
            return Ok(());
        };
        let mut found = self.decisions(&now, project, said);
        found.extend(self.facts(&now, project)?);
        let mut missing = false;
        for found in found {
            missing |= !self.put(found, project.generation)?;
        }
        let last = now.attempts.iter().map(|it| it.started_at).max();
        if missing && last.is_some_and(|at| self.now - at < WAIT_MS) {
            return Ok(());
        }
        let attempt = Attempt {
            state: AttemptState::Passed,
            ..reader(&now.work, given, self.now)
        };
        let change = WorkChange {
            attempts: &[attempt],
            ..WorkChange::default()
        };
        // 그 사이에 바뀌었으면 다음에 다시 한다. 조각의 id 가 같으므로 늘지 않는다.
        cycle::save(self.ledger, &mut now.work.clone(), change)?;
        Ok(())
    }

    /// 열리는 출처가 없으면 거짓이다. 앞 조각을 덮으라고 하지 않는다: 서로 다르면 사람이 정한다 (D1 §6).
    fn put(&self, found: Found, generation: u64) -> Result<bool> {
        for (source_kind, source_ref) in found.sources {
            let piece = Piece {
                source_kind,
                source_ref,
                ..found.piece.clone()
            };
            let put = self.context.put_piece(PutPieceRequest {
                piece,
                covers: None,
                expected_generation: generation,
            });
            match put {
                Err(ProjectContextError::Refused(why)) if why == "source_missing" => {}
                // 사람이 고쳤거나 (같은 id), 너무 길거나, 비밀이 있다. 다시 해도 같다.
                Ok(_) | Err(ProjectContextError::Refused(_)) => return Ok(true),
                Err(error) => return Err(error.into()),
            }
        }
        Ok(false)
    }

    /// 마지막 답만 있다. 빌린 답 그대로인 것, 잠긴 프로젝트에서 온 것, 봇에게 맡긴 것은 이 일에서 정한 것이 아니다. 잠긴 답의
    /// 글이 섞였으면 사람이 고른 답이어도 옮기지 않는다.
    fn decisions(&self, now: &Now, project: &Project, said: &[Said]) -> Vec<Found> {
        let work = &now.work;
        let spoken = Spoken::new(now, said);
        let own = work.decisions.iter().filter(|it| {
            !it.locked && past_piece(it).is_none() && it.answer.as_deref() != Some(DELEGATED)
        });
        let found = own.filter_map(|decision| {
            let answer = decision.answer.as_ref()?;
            if protected_text(&format!("{}\n{answer}", decision.ask), &work.decisions) {
                return None;
            }
            let (author, sources, seen_at) = match decision.by {
                // 어느 조각을 빌렸는지 모른다.
                DecidedBy::Past => return None,
                DecidedBy::Person => {
                    let said = spoken.of(decision)?;
                    let source = (SourceKind::Said, said.number.to_string());
                    (PieceAuthor::Person {}, vec![source], said.at)
                }
                DecidedBy::Research => {
                    let branch = &work.repository.as_ref()?.base_branch;
                    let paths = decision.source.iter().flat_map(|it| it.split(", "));
                    let files = paths.map(|it| (SourceKind::File, format!("origin/{branch}:{it}")));
                    (bot(work), files.collect(), self.now)
                }
            };
            let piece = Piece {
                kind: PieceKind::Decision,
                ask: Some(decision.ask.clone()),
                seen_at,
                author,
                ..blank(work, project, &decision.id, answer)
            };
            Some(Found { piece, sources })
        });
        found.collect()
    }

    /// 뽑은 봇의 말이다. 만든 봇이 빌려 간 글을 되돌려준 것은 새 사실이 아니다.
    fn facts(&self, now: &Now, project: &Project) -> Result<Vec<Found>> {
        let work = &now.work;
        let read = now.attempts.iter().find(|it| {
            it.id == read_id(&work.id)
                && it.state == AttemptState::Passed
                && it.revision == work.revision
        });
        let findings = read.map_or(&[][..], |it| &it.findings);
        if findings.is_empty() {
            return Ok(Vec::new());
        }
        let builders = now.attempts.iter().filter(|it| it.role == Role::Build);
        let builders: Vec<String> = builders.map(|it| it.id.clone()).collect();
        let lends = self.context.lends(&builders)?.lends;
        let merged = now.merged_sha().unwrap_or_default();
        let new = |it: &&Finding| {
            !lends.iter().any(|lend| is_lent(&it.text, lend))
                && !protected_text(&it.text, &work.decisions)
        };
        let found = findings.iter().filter(new).filter_map(|it| {
            Some(Found {
                sources: vec![source_of(&it.source, merged)?],
                piece: Piece {
                    kind: PieceKind::Fact,
                    seen_at: self.now,
                    author: bot(work),
                    ..blank(work, project, &it.id, &it.text)
                },
            })
        });
        Ok(found.collect())
    }
}

fn blank(work: &Work, project: &Project, id: &str, text: &str) -> Piece {
    Piece {
        // 다시 해도 같은 id 이다. 사람이 고치거나 덮은 뒤에 앞의 글로 돌아가지 않는다.
        id: format!("{}/given/{id}", work.id),
        project_id: project.id.clone(),
        kind: PieceKind::Fact,
        ask: None,
        text: text.trim().to_owned(),
        source_kind: SourceKind::File,
        source_ref: String::new(),
        source_version: None,
        seen_at: 0,
        author: PieceAuthor::Akra {},
        covered_by: None,
        pinned: false,
    }
}

fn bot(work: &Work) -> PieceAuthor {
    PieceAuthor::Bot {
        work_id: work.id.clone(),
    }
}

/// 빌려준 글이거나 그 일부이다.
fn is_lent(text: &str, lend: &Lend) -> bool {
    let lent = &lend.piece.text;
    text.trim() == lent.trim() || contains_text(text, lent) || contains_text(lent, text)
}

/// 봇이 적은 주소를 조각의 출처로 바꾼다. 줄은 합친 커밋의 줄이다. 웹과 모르는 주소는 없다.
fn source_of(source: &str, merged: &str) -> Option<(SourceKind, String)> {
    if !source.starts_with("https://") && !source.starts_with("http://") {
        let file = !merged.is_empty() && !source.contains("://");
        return file.then(|| (SourceKind::File, format!("{merged}:{source}")));
    }
    let commit = source.strip_prefix("https://github.com/");
    if let Some((_, sha)) = commit.and_then(|it| it.split_once("/commit/")) {
        let sha = sha.to_ascii_lowercase();
        return is_git_commit_id(&sha).then_some((SourceKind::Commit, sha));
    }
    let found = extract_external_resources(source, &external_resource_recognizers());
    let document = found.into_iter().next()?;
    Some(
        if document.kind == "github" && document.url.contains("/pull/") {
            (SourceKind::PullRequest, document.key)
        } else {
            let address = format!("{}:{}", document.kind, document.key);
            (SourceKind::Document, address)
        },
    )
}

/// 부르기 전의 읽기 시도이다.
pub(super) fn reader(work: &Work, id: String, at: i64) -> Attempt {
    Attempt {
        id,
        work_id: work.id.clone(),
        chunk_id: None,
        role: Role::Read,
        engine: Engine::Codex,
        model: None,
        revision: work.revision,
        started_at: at,
        state: AttemptState::Sending,
        throw: None,
        candidates: Vec::new(),
        granted_projects: None,
        linked: None,
        findings: Vec::new(),
        observation: None,
    }
}

/// 자리가 바로 그 폴더이고 그런 프로젝트가 하나뿐일 때만이다. 듣기와 던지기의 규칙과 같다.
pub(super) fn project_of<'a>(work: &Work, listed: &'a ListResponse) -> Option<&'a Project> {
    let root = &work.repository.as_ref()?.workspace;
    let mut here = listed.projects.iter().map(|it| &it.project).filter(|it| {
        it.places.iter().any(|place| match place {
            ProjectPlace::Repository { workspace, .. } => workspace == root,
            ProjectPlace::Folder { path } => path == root,
        })
    });
    let project = here.next()?;
    (!root.is_empty() && here.next().is_none()).then_some(project)
}

/// 사람의 답을 정한 말을 찾는다. 장부는 둘을 잇지 않는다. 답이 바뀔 때마다 기획의 버전이 오르고, 같은 거래에 말이 남는다.
struct Spoken<'a> {
    /// 이 일의 답을 바꾼 말들이다. 한 번에 여러 말을 들었으면 함께 있다.
    heard: Vec<Vec<&'a Said>>,
    /// 사람이 정한 답이 남은 버전이다.
    revisions: BTreeSet<u64>,
}

impl<'a> Spoken<'a> {
    fn new(now: &Now, said: &'a [Said]) -> Self {
        let work = &now.work;
        let mine = |number: &u64| {
            said.iter()
                .find(|it| it.number == *number && it.who == Speaker::Me)
        };
        // 문장을 더한 말은 기획을 부른다. 답이 아니다.
        let plans = |it: &Said| {
            let first = it.answers.first().map(|number| format!("plan-{number}"));
            now.attempts
                .iter()
                .any(|attempt| Some(&attempt.id) == first.as_ref())
        };
        let of_work = said
            .iter()
            .filter(|it| it.work_id.as_ref() == Some(&work.id));
        let heard = of_work.filter_map(|it| match it.who {
            Speaker::Me => Some(vec![it]),
            Speaker::Akra if it.answers.is_empty() || plans(it) => None,
            Speaker::Akra => Some(it.answers.iter().filter_map(mine).collect()),
        });
        let person = work.decisions.iter();
        let person = person.filter(|it| it.by == DecidedBy::Person && it.answer.is_some());
        Self {
            heard: heard.collect(),
            revisions: person.map(|it| it.revision).collect(),
        }
    }

    /// 어느 말인지 모르면 없다. 틀린 출처를 적지 않는다.
    fn of(&self, decision: &Decision) -> Option<&'a Said> {
        let answer = decision.answer.as_deref()?.trim();
        let says = |it: &&&Said| {
            let text = it.text.trim();
            text == answer || (answer.chars().count() > 1 && text.contains(answer))
        };
        // 남은 버전마다 말이 하나씩 있다. 수가 같으면 순서대로 짝이다.
        if self.heard.len() == self.revisions.len() {
            let at = self
                .revisions
                .iter()
                .position(|it| *it == decision.revision)?;
            let heard = &self.heard[at];
            let only = heard.first().filter(|_| heard.len() == 1);
            return heard.iter().rfind(says).or(only).copied();
        }
        self.heard.iter().flatten().rfind(says).copied()
    }
}

#[cfg(test)]
mod tests;
