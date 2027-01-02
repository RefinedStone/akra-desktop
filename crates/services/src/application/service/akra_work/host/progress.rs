//! Read only the selected project's registered verdicts. A plan row is never a verdict.
//! The cache contains local snapshots, not prompts, and is discarded at a catalogue change.
use super::super::listen::ListenService;
use super::{AkraWorkHost, Value};
use crate::application::port::outbound::akra_work_store_port::WorkBatch;
use crate::domain::akra_work::{
    ChunkState, Said, Speaker, WorkStage,
    speech::{ProjectKey, legacy_part},
};
use crate::domain::project_context::{PieceKind, PieceStatus, ProjectPlace, ReadPiece, SourceKind};
use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use std::collections::BTreeMap;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Prepare {
    workspace: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Record {
    plan: u32,
    stage: String,
    issue: u32,
    document: String,
    line: usize,
}

#[derive(Default)]
pub(super) struct Prepared {
    locks: u64,
    by_project: BTreeMap<ProjectKey, Entry>,
}

#[derive(Clone)]
struct Entry {
    repo: String,
    root: String,
    branch: String,
    sha: String,
    at: i64,
    stages: Vec<(u32, String, ReadPiece)>,
}

const INDEX: &str = "docs/plan/progress.json";
const WEEK: i64 = 604_800_000;

fn same(a: &str, b: &str) -> bool {
    a.replace('\\', "/") == b.replace('\\', "/")
}

fn in_scope(request: Option<&str>, root: &str) -> bool {
    request.is_none_or(|workspace| same(workspace, root))
}

#[test]
fn limit_all_answers_to_the_selected_checkout() {
    assert!(in_scope(None, "C:/dev/a"));
    assert!(in_scope(Some(r"C:\dev\a"), "C:/dev/a"));
    assert!(!in_scope(Some(r"C:\dev\a"), "C:/dev/another"));
}

#[derive(Debug, PartialEq)]
enum Query {
    Stage(Option<u32>, String),
    Decisions,
    Progress,
}

fn question(text: &str) -> Option<Query> {
    let s = text
        .trim()
        .trim_end_matches(['?', '？', '.'])
        .to_lowercase()
        .replace(' ', "");
    if matches!(
        s.as_str(),
        "내결정이필요한질문"
            | "내가정할건"
            | "내가정할것"
            | "내가결정할건"
            | "내가결정할것"
            | "결정할일"
            | "내가정할게뭐야"
    ) {
        return Some(Query::Decisions);
    }
    let suffix = [
        "기획어느정도진행되었어",
        "어느정도진행되었어",
        "어느정도진행됐어",
        "어느정도진행되었나요",
        "어느정도진행됐나요",
        "어디까지진행되었어",
        "어디까지진행되었나요",
        "어디까지진행됐나요",
        "어디까지진행됐어",
        "어디까지됐어",
        "어디까지했어",
        "어디까지왔어",
        "어디까지야",
        "어디까지",
        "진행상황알려줘",
        "진행상황",
        "진행률",
        "진척도",
        "진행어떻게됐어",
        "얼마나진행됐어",
        "얼마나진행되었어",
        "얼마나진행되었나요",
        "얼마나진행됐나요",
        "진행됐어",
        "어디까지됐나요",
        "status",
        "progress",
    ]
    .into_iter()
    .find_map(|end| s.strip_suffix(end))?;
    let subject = suffix.trim_end_matches(['는', '은']);
    let name = subject
        .trim_end_matches("기획")
        .trim_end_matches(['는', '은']);
    if matches!(name, "" | "현재" | "지금" | "이작업" | "이번작업") {
        return Some(Query::Progress);
    }
    // A plan label is optional only for an explicit stage reference. Do not
    // strip arbitrary project names or turn a bare execution verb into a query.
    let name = ["계획", "plan"]
        .into_iter()
        .find_map(|label| subject.strip_suffix(label))
        .unwrap_or(name)
        .trim_end_matches(['는', '은']);
    let (plan, stage) = name.split_once('v')?;
    let plan = if plan.is_empty() {
        None
    } else {
        Some(plan.strip_prefix("계획")?.parse::<u32>().ok()?)
    };
    if stage.is_empty() || stage.len() > 4 || !stage.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    Some(Query::Stage(plan, format!("V{stage}")))
}

#[test]
fn natural_stage_status_questions_keep_the_registered_stage_identity() {
    for text in [
        "v3 기획 어느정도 진행되었어 ?",
        "V4 PLAN 진행 상황",
        "V4 계획 어디까지 진행됐어?",
        "V4 진행 상황 알려줘",
        "V4 얼마나 진행됐나요?",
        "V4 기획은 어느 정도 진행됐어?",
        "V4 계획 진행 상황 알려줘",
        "V4 plan 어디까지 진행됐나요?",
    ] {
        let stage = if text.starts_with("v3") { "V3" } else { "V4" };
        assert_eq!(
            question(text),
            Some(Query::Stage(None, stage.into())),
            "{text}"
        );
    }
    assert_eq!(
        question("계획 65 V4 PLAN 진행 상황"),
        Some(Query::Stage(Some(65), "V4".into()))
    );
}

#[test]
fn status_lookup_does_not_intercept_commands_or_unregistered_name_syntax() {
    for text in [
        "V4 PLAN 진행",
        "V4 구현 진행해줘",
        "V4 계획 진행해줘",
        "V4 진행 상황 알려주고 구현해줘",
        "키딸 V4 진행 상황",
        "키딸 진행 상황 알려줘",
        "V4 키딸 진행 상황",
        "V4 구현 진행 상황",
        "V4 PLAN PLAN 진행 상황",
        "계획 진행 상황",
        "PLAN 진행 상황",
        "V4 PLAN 기획 진행 상황",
        "V4x 진행 상황",
    ] {
        assert_eq!(question(text), None, "{text}");
    }
    assert_eq!(question("진행 상황 알려줘"), Some(Query::Progress));
    assert_eq!(question("내가 정할 것?"), Some(Query::Decisions));
    assert_eq!(question("내 결정이 필요한 질문"), Some(Query::Decisions));
}

impl AkraWorkHost {
    pub(super) fn prepare_progress(&self, request: Prepare) -> Result<Value> {
        let projects = self.many_projects().context("akra_many_projects_off")?;
        let locks = projects.lock_changes();
        let known = self
            .project_context()
            .context("akra_context_missing")?
            .known()?;
        let mut selected = known.iter().filter(|p| {
            !p.locked
                && p.places.iter().any(|place| match place {
                    ProjectPlace::Repository { workspace, .. } => {
                        same(workspace, &request.workspace)
                    }
                    ProjectPlace::Folder { path } => same(path, &request.workspace),
                })
        });
        let p = selected.next().context("akra_project_unavailable")?;
        ensure!(selected.next().is_none(), "akra_project_ambiguous");
        let key = ProjectKey {
            id: p.id.clone(),
            generation: p.generation,
        };
        let (repo, root, branch) = projects.local(&key)?;
        let code = &self.planner.get().context("akra_planner_missing")?.code;
        let head = format!("origin/{branch}");
        let now = (self.now)();
        let index = code.read_at(&root, &head, INDEX)?;
        let sha = index.as_ref().map(|i| i.commit.clone()).unwrap_or_default();
        {
            let cache = self
                .prepared
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if cache.locks == locks
                && projects.lock_changes() == locks
                && let Some(previous) = cache.by_project.get(&key)
                && previous.root == root
                && previous.repo == repo
                && previous.sha == sha
                && previous.branch == branch
                && now - previous.at < WEEK
            {
                return Ok(serde_json::json!({"prepared":previous.stages.len()}));
            }
        }
        let records = match index {
            Some(i) => serde_json::from_str::<Vec<Record>>(&i.text)?,
            None => vec![],
        };
        ensure!(records.len() <= 16, "akra_progress_too_many");
        let mut stages = Vec::new();
        for r in records {
            if r.line == 0
                || r.stage.len() > 12
                || !r.document.ends_with(".md")
                || !r
                    .document
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"-_.".contains(&c))
            {
                continue;
            }
            ensure!(projects.lock_changes() == locks, "akra_project_changed");
            let path = format!("docs/validation/{}", r.document);
            let Some(doc) = code.read_at(&root, &sha, &path)? else {
                continue;
            };
            if doc.commit != sha
                || (r.issue != 0
                    && !doc
                        .text
                        .contains(&format!("https://github.com/{repo}/issues/{})", r.issue)))
            {
                continue;
            }
            let Some(line) = doc
                .text
                .lines()
                .nth(r.line - 1)
                .filter(|l| !l.is_empty() && l.chars().count() <= 360)
            else {
                continue;
            };
            let piece = ReadPiece {
                kind: PieceKind::State,
                status: PieceStatus::Current,
                piece_id: format!("verdict/{}/{}", r.plan, r.stage),
                project_id: key.id.clone(),
                ask: None,
                text: line.replace("**", ""),
                source_kind: SourceKind::Document,
                source_ref: format!("https://github.com/{repo}/blob/{sha}/{path}#L{}", r.line),
                source_version: Some(sha.clone()),
                seen_at: now,
                said_at: None,
            };
            stages.push((r.plan, r.stage, piece));
        }
        let count = stages.len();
        let mut cache = self
            .prepared
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        ensure!(projects.lock_changes() == locks, "akra_project_changed");
        if cache.locks != locks {
            cache.by_project.clear();
            cache.locks = locks
        }
        cache.by_project.retain(|_, e| now - e.at < WEEK);
        cache.by_project.insert(
            key,
            Entry {
                repo,
                root,
                branch,
                sha,
                at: now,
                stages,
            },
        );
        Ok(serde_json::json!({"prepared":count}))
    }

    pub(super) fn answer_progress(&self, listener: &ListenService) -> Result<bool> {
        let Some(projects) = self.many_projects() else {
            return Ok(false);
        };
        let Some(ask) = listener.owed()?.into_iter().next() else {
            return Ok(false);
        };
        if ask.work_id.is_some() || ask.question_number.is_some() {
            return Ok(false);
        }
        let Some(query) = question(&ask.text) else {
            return Ok(false);
        };
        let locks = projects.lock_changes();
        let now = (self.now)();
        let mut entries = {
            let mut cache = self
                .prepared
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if cache.locks != locks {
                cache.by_project.clear()
            }
            cache.by_project.clone()
        };
        let mut evidence = Vec::new();
        let mut sources = std::collections::BTreeSet::new();
        entries.retain(|key, entry| {
            ask.project_id.as_ref().is_none_or(|id| id == &key.id)
                && in_scope(ask.workspace.as_deref(), &entry.root)
        });
        let text = if let Query::Stage(plan, stage) = query {
            let mut matches = Vec::new();
            for (key, entry) in &entries {
                for (number, label, piece) in &entry.stages {
                    if plan.is_none_or(|p| p == *number) && label == &stage {
                        matches.push((key, entry, number, piece))
                    }
                }
            }
            match matches.as_slice() {
                [] => format!(
                    "{stage}의 판정 기록을 확인하지 못했습니다. 프로젝트와 계획 번호를 알려 주세요."
                ),
                [(key, entry, number, piece)] => {
                    let mut piece = (*piece).clone();
                    let current = projects
                        .local(key)
                        .ok()
                        .is_some_and(|(name, root, branch)| {
                            name == entry.repo && root == entry.root && branch == entry.branch
                        })
                        && self
                            .planner
                            .get()
                            .and_then(|p| {
                                p.code
                                    .read_at(
                                        &entry.root,
                                        &format!("origin/{}", entry.branch),
                                        INDEX,
                                    )
                                    .ok()
                                    .flatten()
                            })
                            .is_some_and(|i| i.commit == entry.sha)
                        && (0..WEEK).contains(&(now - entry.at));
                    if !current {
                        piece.status = PieceStatus::NeedsReview
                    }
                    let date = chrono::DateTime::from_timestamp_millis(entry.at)
                        .context("invalid clock")?
                        .format("%Y-%m-%d %H:%M UTC");
                    let answer = format!(
                        "{} · 계획 {number} {stage}\n{}\n{} · {} @ {} · {date}\n실행 중인 앱 반영 여부는 미확인입니다.",
                        entry.repo,
                        piece.text,
                        if current {
                            "로컬 판정 기록"
                        } else {
                            "이전 기록 · 최신 상태 미확인"
                        },
                        entry.branch,
                        entry.sha.chars().take(9).collect::<String>()
                    );
                    sources.insert((*key).clone());
                    evidence.push(piece);
                    answer
                }
                _ => {
                    let mut choices = Vec::new();
                    for (key, e, n, _) in matches.iter().take(8) {
                        sources.insert((*key).clone());
                        choices.push(format!("{} 계획 {n}", e.repo))
                    }
                    format!("어느 {stage}를 보시겠어요? {}", choices.join(", "))
                }
            }
        } else {
            let works = self.store.works()?;
            let mut rows = Vec::new();
            for w in works.iter().rev() {
                let Some(key) = &w.project_id else { continue };
                let Some(e) = entries.get(key) else {
                    continue;
                };
                if w.repository
                    .as_ref()
                    .is_none_or(|r| !same(&e.root, &r.workspace.0))
                    || w.stage == WorkStage::Stopped
                {
                    continue;
                }
                let technical = super::super::technical::pending(w);
                let count = w
                    .questions
                    .iter()
                    .filter(|q| !technical.contains(&q.id))
                    .count();
                if query == Query::Decisions && count == 0 {
                    continue;
                }
                let merged = w
                    .chunks
                    .iter()
                    .filter(|c| c.state == ChunkState::Merged)
                    .count();
                let total = w
                    .chunks
                    .iter()
                    .filter(|c| c.state != ChunkState::Dropped)
                    .count();
                let stage = match w.stage {
                    WorkStage::Deciding => "계획 중",
                    WorkStage::Doing => "진행 중",
                    WorkStage::Checking => "검증 중",
                    WorkStage::Done => "완료",
                    WorkStage::Stopped => continue,
                };
                rows.push(format!("{} · 작업 {} · {stage} · 병합 {merged}/{total} · 내 결정이 필요한 질문 {count}개 · Akra가 맡은 질문 {}개",e.repo,w.id.chars().take(16).collect::<String>(),technical.len()));
                sources.insert(key.clone());
                if rows.len() == 6 {
                    break;
                }
            }
            if rows.is_empty() {
                "현재 확인한 프로젝트에서 해당 작업 기록을 찾지 못했습니다.".into()
            } else {
                rows.join("\n")
            }
        };
        ensure!(projects.lock_changes() == locks, "akra_project_changed");
        let reply = Said {
            number: 0,
            who: Speaker::Akra,
            text,
            at: now,
            work_id: None,
            answers: vec![ask.number],
            workspace: None,
            read_pieces: evidence,
            project_candidates: vec![],
            project_id: None,
            question_number: None,
        };
        let mut part = legacy_part(&ask, Some(&reply));
        if sources.len() == 1 {
            part.project = sources.first().cloned()
        }
        self.store
            .many()
            .context("akra_many_projects_off")?
            .commit(
                &WorkBatch {
                    parts: vec![part],
                    said: vec![reply],
                    source_projects: sources,
                    ..Default::default()
                },
                Default::default(),
            )?;
        Ok(true)
    }
}
