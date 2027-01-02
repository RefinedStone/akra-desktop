//! Read only the selected project's registered verdicts. A plan row is never a verdict.
//! The cache contains local snapshots, not prompts, and is discarded at a catalogue change.
use super::super::listen::ListenService;
use super::{AkraWorkHost, Value};
use crate::application::port::outbound::akra_work_code_port::AkraWorkCodePort;
use crate::application::port::outbound::akra_work_project_port::AkraWorkProjectPort;
use crate::application::port::outbound::akra_work_store_port::WorkBatch;
use crate::domain::akra_work::{
    ChunkState, Said, Speaker, WorkStage,
    speech::{ProjectKey, legacy_part},
};
use crate::domain::project_context::{
    PieceKind, PieceStatus, Project, ProjectPlace, ReadPiece, SourceKind,
};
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
    places: Vec<ProjectPlace>,
    complete_index: bool,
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

fn place_path(place: &ProjectPlace) -> &str {
    match place {
        ProjectPlace::Repository { workspace, .. } => workspace,
        ProjectPlace::Folder { path } => path,
    }
}

fn place_matches(place: &ProjectPlace, workspace: &str) -> bool {
    same(place_path(place), workspace)
}

fn unique_places(project: &Project, known: &[Project]) -> bool {
    // A second registered project must not lend the same checkout, even if
    // it has a different ID or names the git repository through another path.
    !known
        .iter()
        .filter(|other| other.id != project.id)
        .any(|other| {
            project.places.iter().any(|a| {
                other.places.iter().any(|b| {
                    same(place_path(a), place_path(b))
                        || matches!((a, b), (ProjectPlace::Repository { repository_id: x, .. },
                                     ProjectPlace::Repository { repository_id: y, .. }) if x == y)
                })
            })
        })
}

fn key(project: &Project) -> ProjectKey {
    ProjectKey {
        id: project.id.clone(),
        generation: project.generation,
    }
}

fn selected_projects<'a>(
    known: &'a [Project],
    id: Option<&str>,
    workspace: Option<&str>,
) -> Vec<&'a Project> {
    known
        .iter()
        .filter(|p| {
            id.is_none_or(|id| id == p.id)
                && workspace.is_none_or(|path| p.places.iter().any(|p| place_matches(p, path)))
        })
        .collect()
}

fn fresh(now: i64, at: i64) -> bool {
    now.checked_sub(at)
        .is_some_and(|age| (0..WEEK).contains(&age))
}

fn authorized(project: &Project, entry: &Entry, workspace: Option<&str>) -> bool {
    !project.locked && project.places == entry.places && in_scope(workspace, &entry.root)
}

fn same_checkout(projects: &dyn AkraWorkProjectPort, key: &ProjectKey, entry: &Entry) -> bool {
    projects
        .local(key)
        .ok()
        .is_some_and(|(name, root, branch)| {
            name == entry.repo && same(&root, &entry.root) && branch == entry.branch
        })
}

fn same_scope(before: &[&Project], after: &[&Project]) -> bool {
    before.len() == after.len() && before.iter().all(|project| after.contains(project))
}

fn retain_authorized(
    entries: &mut BTreeMap<ProjectKey, Entry>,
    selected: &[&Project],
    known: &[Project],
    workspace: Option<&str>,
) {
    let ambiguous_workspace = workspace.is_some() && selected.len() != 1;
    entries.retain(|k, entry| {
        !ambiguous_workspace
            && selected
                .iter()
                .any(|p| key(p) == *k && authorized(p, entry, workspace) && unique_places(p, known))
    });
}

fn complete_scope(selected: &[&Project], entries: &BTreeMap<ProjectKey, Entry>, now: i64) -> bool {
    selected.iter().filter(|p| !p.locked).all(|p| {
        entries
            .get(&key(p))
            .is_some_and(|e| e.complete_index && fresh(now, e.at))
    })
}

const MAX_SCOPE_CHECKS: usize = 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Verification {
    Unavailable,
    Historical,
    Current,
}

fn verify(
    projects: &dyn AkraWorkProjectPort,
    code: Option<&dyn AkraWorkCodePort>,
    key: &ProjectKey,
    entry: &Entry,
    now: i64,
) -> Verification {
    if !same_checkout(projects, key, entry) {
        return Verification::Unavailable;
    }
    if fresh(now, entry.at)
        && code
            .and_then(|code| {
                code.read_at(&entry.root, &format!("origin/{}", entry.branch), INDEX)
                    .ok()
                    .flatten()
            })
            .is_some_and(|file| file.commit == entry.sha)
    {
        Verification::Current
    } else {
        Verification::Historical
    }
}

fn verify_scope(
    projects: &dyn AkraWorkProjectPort,
    code: Option<&dyn AkraWorkCodePort>,
    entries: &BTreeMap<ProjectKey, Entry>,
    keys: &std::collections::BTreeSet<ProjectKey>,
    now: i64,
) -> BTreeMap<ProjectKey, Verification> {
    // Only already prepared, selected projects are checked, and only when
    // asked. Bound the local checks, running independent reads in parallel.
    std::thread::scope(|scope| {
        keys.iter()
            .take(MAX_SCOPE_CHECKS)
            .filter_map(|key| {
                let entry = entries.get(key)?;
                Some((
                    key,
                    scope.spawn(move || verify(projects, code, key, entry, now)),
                ))
            })
            .collect::<Vec<_>>()
            .into_iter()
            .map(|(key, task)| {
                (
                    key.clone(),
                    task.join().unwrap_or(Verification::Unavailable),
                )
            })
            .collect()
    })
}

fn current_scope(selected: &[&Project], verified: &BTreeMap<ProjectKey, Verification>) -> bool {
    selected
        .iter()
        .filter(|p| !p.locked)
        .all(|p| verified.get(&key(p)) == Some(&Verification::Current))
}

fn work_checkout(
    entry: &Entry,
    repo: &crate::domain::akra_work::WorkRepository,
    name: &str,
) -> bool {
    // Work.project contains the owner/name recorded by the GitHub resolver
    // (not the human project alias). This is only a local origin match; it
    // cannot establish the current remote node ID after a same-name recreation.
    entry.repo.eq_ignore_ascii_case(name)
        && same(&entry.root, &repo.workspace.0)
        && entry.branch == repo.base_branch.0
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
        let context = self.project_context().context("akra_context_missing")?;
        let known = context.known_for_display()?;
        let selected = selected_projects(&known, None, Some(&request.workspace));
        ensure!(selected.len() <= 1, "akra_project_ambiguous");
        let p = selected.first().context("akra_project_unavailable")?;
        ensure!(
            !p.locked && unique_places(p, &known),
            "akra_project_unavailable"
        );
        let key = key(p);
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
                && previous.places == p.places
                && fresh(now, previous.at)
            {
                return Ok(serde_json::json!({"prepared":previous.stages.len()}));
            }
        }
        let records = match index {
            Some(i) => serde_json::from_str::<Vec<Record>>(&i.text)?,
            None => vec![],
        };
        ensure!(records.len() <= 16, "akra_progress_too_many");
        let expected = records.len();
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
        let current = context.known_for_display()?;
        ensure!(
            same_scope(
                &selected,
                &selected_projects(&current, None, Some(&request.workspace))
            ) && unique_places(p, &current),
            "akra_project_changed"
        );
        let mut cache = self
            .prepared
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        ensure!(projects.lock_changes() == locks, "akra_project_changed");
        if cache.locks != locks {
            cache.by_project.clear();
            cache.locks = locks
        }
        cache.by_project.retain(|_, e| fresh(now, e.at));
        cache.by_project.insert(
            key,
            Entry {
                repo,
                root,
                branch,
                sha,
                at: now,
                places: p.places.clone(),
                complete_index: count == expected,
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
        let context = self.project_context().context("akra_context_missing")?;
        let known = context.known_for_display()?;
        let selected =
            selected_projects(&known, ask.project_id.as_deref(), ask.workspace.as_deref());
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
        retain_authorized(&mut entries, &selected, &known, ask.workspace.as_deref());
        // An unprepared registered project can contain the same stage. Do not
        // claim a global answer is unique merely because only one was cached.
        let complete = complete_scope(&selected, &entries, now);
        let single_scope = selected.len() == 1;
        let text = if let Query::Stage(plan, stage) = query {
            let mut matches = Vec::new();
            for (key, entry) in &entries {
                for (number, label, piece) in &entry.stages {
                    if plan.is_none_or(|p| p == *number) && label == &stage {
                        matches.push((key, entry, number, piece))
                    }
                }
            }
            let code = self.planner.get().map(|p| p.code.as_ref());
            let mut keys = matches
                .iter()
                .map(|(key, _, _, _)| (*key).clone())
                .collect::<std::collections::BTreeSet<_>>();
            // A fresh candidate isn't sufficient: a changed index in a
            // nonmatching project could now contain that exact same stage.
            if !single_scope && complete && !matches.is_empty() {
                keys.extend(entries.keys().cloned());
            }
            let verified = verify_scope(projects.as_ref(), code, &entries, &keys, now);
            let all_current =
                complete && keys.len() <= MAX_SCOPE_CHECKS && current_scope(&selected, &verified);
            matches.retain(|(key, _, _, _)| {
                verified
                    .get(key)
                    .is_some_and(|state| *state != Verification::Unavailable)
            });
            match matches.as_slice() {
                [] => format!(
                    "{stage}의 판정 기록을 확인하지 못했습니다. 프로젝트와 계획 번호를 알려 주세요."
                ),
                [_] if !single_scope && !all_current => format!(
                    "{stage}의 전체 범위를 확인하지 못했습니다. 프로젝트와 계획 번호를 알려 주세요."
                ),
                [(key, entry, number, piece)] => {
                    let mut piece = (*piece).clone();
                    let current = verified.get(key) == Some(&Verification::Current);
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
            let mut checked = BTreeMap::new();
            for w in works.iter().rev() {
                let Some(key) = &w.project_id else { continue };
                let Some(e) = entries.get(key) else {
                    continue;
                };
                if w.repository
                    .as_ref()
                    .is_none_or(|r| !work_checkout(e, r, &w.project))
                    || w.stage == WorkStage::Stopped
                {
                    continue;
                }
                if !*checked
                    .entry(key.clone())
                    .or_insert_with(|| same_checkout(projects.as_ref(), key, e))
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
                format!(
                    "{}\n저장된 작업 장부 기록입니다. 현재 GitHub 저장소 ID와 실행 중인 앱 반영 여부는 재확인하지 않았습니다.",
                    rows.join("\n")
                )
            }
        };
        let current = context.known_for_display()?;
        ensure!(
            same_scope(
                &selected,
                &selected_projects(
                    &current,
                    ask.project_id.as_deref(),
                    ask.workspace.as_deref()
                )
            ) && sources.iter().all(|source| current
                .iter()
                .any(|p| key(p) == *source && unique_places(p, &current)))
                && projects.lock_changes() == locks,
            "akra_project_changed"
        );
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

#[cfg(test)]
mod scope_tests;
