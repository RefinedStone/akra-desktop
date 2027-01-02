//! Compact, local-only summaries of the selected project's durable ledger.
//! A connected PR is ledger evidence, never a live remote observation.
use super::{Entry, Query, same_checkout, work_checkout};
use crate::application::port::inbound::akra_work_host_port::{WaitReason, WorkView};
use crate::application::port::outbound::akra_work_project_port::AkraWorkProjectPort;
use crate::domain::akra_work::{
    Chunk, ChunkState, Work, WorkStage,
    attempt::{Attempt, AttemptState, PullRef, Role},
    speech::ProjectKey,
};
use crate::domain::git_graph::is_git_commit_id;
use std::collections::{BTreeMap, BTreeSet};

pub(super) const MAX_ROWS: usize = 6;
const MAX_CHECKOUTS: usize = 6;
const MAX_PULLS: usize = 3;

/// The progress route has no authority to borrow another project's text or
/// to infer a source's generation. Even a readable cross-project origin is
/// withheld here instead of adding its contents to a newly committed reply.
pub(super) fn provenance_visible(view: &WorkView, key: &ProjectKey) -> bool {
    view.work.project_id.as_ref() == Some(key)
        && view.work.decisions.iter().all(|d| !d.locked)
        && view
            .past_projects
            .values()
            .flatten()
            .all(|id| key.generation == 0 && id == &key.id)
}

fn id(w: &Work) -> String {
    // Work IDs are ledger references, not generated goal text. Constrain
    // the display in case a legacy row has an unexpected ID.
    if w.id.len() <= 128
        && !w.id.is_empty()
        && w.id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_/.".contains(&b))
    {
        w.id.clone()
    } else {
        "ID 미확인".into()
    }
}

pub(super) fn unavailable(w: &Work, repo: &str) -> String {
    format!("{repo} · 작업 {} · 장부의 현재 세부 상태 미확인", id(w))
}

fn connected<'a>(w: &Work, chunk: &'a Chunk, attempts: &[Attempt]) -> Option<&'a PullRef> {
    if chunk.state == ChunkState::Dropped {
        return None;
    }
    let repository = w.repository.as_ref()?;
    let pull = chunk.pull.as_ref()?;
    let mut matching = attempts
        .iter()
        .filter(|a| Some(&a.id) == chunk.attempt_id.as_ref());
    let builder = matching.next()?;
    (matching.next().is_none()
        && pull.number > 0
        && is_git_commit_id(&pull.head_sha)
        && pull.repository_id == repository.id.0
        && builder.work_id == w.id
        && builder.chunk_id.as_ref() == Some(&chunk.id)
        && builder.role == Role::Build
        && builder.revision == chunk.revision
        && !builder.state.is_closed()
        && builder
            .linked
            .as_ref()
            .is_some_and(|linked| &linked.pull == pull))
    .then_some(pull)
}

fn active_review(w: &Work, chunk: &Chunk, attempts: &[Attempt]) -> bool {
    attempts.iter().any(|a| {
        a.work_id == w.id
            && a.chunk_id.as_ref() == Some(&chunk.id)
            && a.revision == chunk.revision
            && a.role == Role::Review
            && matches!(
                a.state,
                AttemptState::Thrown
                    | AttemptState::Looking
                    | AttemptState::Again
                    | AttemptState::Quiet
            )
    })
}

fn blockage(
    w: &Work,
    count: usize,
    technical: usize,
    reason: Option<WaitReason>,
    attempts: &[Attempt],
) -> Option<&'static str> {
    match reason {
        Some(WaitReason::Budget) => Some("예산 소진 또는 만료"),
        Some(WaitReason::CycleOff) => Some("자동 순환 꺼짐"),
        Some(WaitReason::Place) => Some("실행 자리 대기"),
        Some(WaitReason::Repository) => Some("저장소 확인 필요"),
        Some(WaitReason::NotStarted) => Some("미시작"),
        Some(WaitReason::Unreadable) => Some("근거 미확인"),
        Some(WaitReason::Answer) if count > 0 => Some("사용자 결정 대기"),
        Some(WaitReason::Answer) if technical > 0 => {
            let mut sending = false;
            for a in attempts.iter().filter(|a| {
                a.work_id == w.id
                    && a.chunk_id.is_none()
                    && a.revision == w.revision
                    && matches!(a.role, Role::Explore | Role::Research | Role::Read)
            }) {
                match a.state {
                    AttemptState::Thrown
                    | AttemptState::Looking
                    | AttemptState::Again
                    | AttemptState::Quiet => return Some("기술 확인 중"),
                    AttemptState::Sending => sending = true,
                    _ => {}
                }
            }
            Some(if sending {
                "기술 요청 접수 미확인"
            } else {
                "기술 확인 보류"
            })
        }
        Some(WaitReason::Answer) => Some("답변 대기"),
        None => {
            if w.stage != WorkStage::Doing {
                return None;
            }
            let mut checking = w
                .chunks
                .iter()
                .filter(|c| c.state == ChunkState::Checking && connected(w, c, attempts).is_some())
                .peekable();
            checking.peek()?;
            Some(if checking.all(|c| active_review(w, c, attempts)) {
                "독립 검토 시도 진행 기록"
            } else {
                "연결 PR 검토·병합 결과 대기"
            })
        }
    }
}

pub(super) fn questions(w: &Work) -> (usize, usize) {
    let technical = super::super::super::technical::pending(w);
    let count = w
        .questions
        .iter()
        .filter(|q| !technical.contains(&q.id))
        .count();
    (count, technical.len())
}

pub(super) fn row(
    w: &Work,
    repo: &str,
    count: usize,
    technical: usize,
    reason: Option<WaitReason>,
    attempts: &[Attempt],
) -> Option<String> {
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
        WorkStage::Stopped => return None,
    };
    let mut text = format!(
        "{repo} · 작업 {} · 개정 {} · 장부판 {} · {stage} · 병합 {merged}/{total} · 내 결정이 필요한 질문 {count}개 · 기술 확인 {technical}개",
        id(w),
        w.revision,
        w.version,
    );
    if let Some(why) = blockage(w, count, technical, reason, attempts) {
        text.push_str(&format!(" · {why}"));
    }
    // Never show candidate PRs. Conflicting stored heads for one number are
    // ambiguous, not evidence of which revision is connected.
    let mut pulls: BTreeMap<u64, Option<&str>> = BTreeMap::new();
    for p in w.chunks.iter().filter_map(|c| connected(w, c, attempts)) {
        let head = pulls.entry(p.number).or_insert(Some(&p.head_sha));
        if *head != Some(p.head_sha.as_str()) {
            *head = None;
        }
    }
    let pulls: Vec<_> = pulls
        .into_iter()
        .filter_map(|(n, head)| Some((n, head?)))
        .collect();
    if !pulls.is_empty() {
        let names: Vec<_> = pulls
            .iter()
            .take(MAX_PULLS)
            .map(|(n, sha)| format!("PR #{n} @ {sha}"))
            .collect();
        text.push_str(&format!(" · 장부 연결 {} (원격 미확인)", names.join(", ")));
        if pulls.len() > MAX_PULLS {
            text.push_str(&format!(" 외 {}건", pulls.len() - MAX_PULLS));
        }
    }
    Some(text)
}

pub(super) struct Rows {
    pub rows: Vec<String>,
    pub omitted: usize,
    pub unverified: bool,
    pub projects: BTreeSet<ProjectKey>,
}

/// Entries have already passed the selected-project and lock/generation
/// fence. Only the first six eligible rows may request attempt details,
/// and no more than six distinct checkouts may be checked. After filling the
/// detail limit, count only already validated checkouts; never do fresh Git
/// subprocess probes just to count omitted rows.
pub(super) fn collect(
    works: &[Work],
    entries: &BTreeMap<ProjectKey, Entry>,
    projects: &dyn AkraWorkProjectPort,
    query: &Query,
    mut describe: impl FnMut(&Work, &Entry, &ProjectKey, usize, usize) -> String,
) -> Rows {
    let mut found = Rows {
        rows: Vec::new(),
        omitted: 0,
        unverified: false,
        projects: BTreeSet::new(),
    };
    let mut checked = BTreeMap::new();
    for w in works.iter().rev() {
        let Some(key) = &w.project_id else { continue };
        let Some(e) = entries.get(key) else { continue };
        if w.repository
            .as_ref()
            .is_none_or(|r| !work_checkout(e, r, &w.project))
            || w.stage == WorkStage::Stopped
        {
            continue;
        }
        let (person, technical) = questions(w);
        if query == &Query::Decisions && person == 0 {
            continue;
        }
        let available = if let Some(validated) = checked.get(key) {
            *validated
        } else {
            if found.rows.len() == MAX_ROWS || checked.len() == MAX_CHECKOUTS {
                // An unprobed checkout is not a verified omitted work. Do
                // not reveal its ID/count or ask a slower project to finish
                // before returning rows we've already prepared.
                found.unverified = true;
                continue;
            }
            let current = same_checkout(projects, key, e);
            checked.insert(key.clone(), current);
            current
        };
        if !available {
            continue;
        }
        found.projects.insert(key.clone());
        if found.rows.len() == MAX_ROWS {
            // Other matching ledger rows are counted, not queried for their
            // attempt details or presented as observed current state.
            found.omitted += 1;
        } else {
            found.rows.push(describe(w, e, key, person, technical));
        }
    }
    found
}

pub(super) fn summary(
    rows: &[String],
    omitted: usize,
    unverified: bool,
    now: i64,
) -> anyhow::Result<String> {
    anyhow::ensure!(rows.len() <= MAX_ROWS, "too many displayed works");
    let unchecked = if unverified {
        "\n추가 장부 범위는 확인 한도에 도달하여 세부 상태와 개수를 확인하지 않았습니다."
    } else {
        ""
    };
    if rows.is_empty() {
        return Ok(format!(
            "현재 확인한 프로젝트에서 해당 작업 기록을 찾지 못했습니다.{unchecked}"
        ));
    }
    let date = chrono::DateTime::from_timestamp_millis(now)
        .ok_or_else(|| anyhow::anyhow!("invalid clock"))?
        .format("%Y-%m-%d %H:%M:%S UTC");
    let more = if omitted > 0 {
        format!("\n이미 확인한 프로젝트의 미표시 장부 작업 {omitted}건 (세부 상태 미확인)")
    } else {
        String::new()
    };
    Ok(format!(
        "{}{more}{unchecked}\n저장된 작업 장부 기록 · 확인 시각 {date}. 현재 GitHub 저장소 ID와 실행 중인 앱 반영 여부는 재확인하지 않았습니다.",
        rows.join("\n")
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::akra_work::{Budget, WorkRepository, speech::ProjectKey};

    fn work() -> Work {
        Work {
            id: "said-11".into(),
            version: 8,
            project: "owner/sample".into(),
            project_id: Some(ProjectKey {
                id: "p1".into(),
                generation: 1,
            }),
            repository: Some(WorkRepository {
                id: "R_1".into(),
                workspace: "fixture".into(),
                base_branch: "dev".into(),
            }),
            goal: "private-goal".into(),
            check: Some("private-check".into()),
            revision: 3,
            stage: WorkStage::Doing,
            decisions: vec![],
            questions: vec![],
            chunks: vec![],
            sheet: vec![],
            budget: Budget {
                sends_left: 0,
                until: 1001,
            },
        }
    }

    #[test]
    fn progress_reports_actual_budget_blockage_and_ledger_version() {
        let found = row(&work(), "owner/sample", 0, 0, Some(WaitReason::Budget), &[]).unwrap();
        assert!(found.contains("예산 소진"), "{found}");
        assert!(found.contains("개정 3") && found.contains("장부판 8"));
        assert!(!found.contains("private"));
    }

    #[test]
    fn known_wait_reasons_are_not_guessed_from_the_stage() {
        for (reason, label) in [
            (WaitReason::CycleOff, "자동 순환 꺼짐"),
            (WaitReason::Place, "실행 자리 대기"),
            (WaitReason::Repository, "저장소 확인 필요"),
            (WaitReason::NotStarted, "미시작"),
            (WaitReason::Answer, "사용자 결정 대기"),
            (WaitReason::Unreadable, "근거 미확인"),
        ] {
            let text = row(&work(), "owner/sample", 1, 0, Some(reason), &[]).unwrap();
            assert!(text.contains(label), "{text}");
        }
        assert!(
            !row(&work(), "owner/sample", 0, 0, None, &[])
                .unwrap()
                .contains("사용자 결정 대기")
        );
    }

    #[test]
    fn ten_technical_lookups_and_one_person_question_remain_distinct() {
        use crate::domain::akra_work::{DecidedBy, Decision, Question};
        let mut w = work();
        w.stage = WorkStage::Deciding;
        for i in 0..10 {
            let id = format!("d{i}");
            let ask = "Where is read_config defined?".to_owned();
            w.decisions.push(Decision {
                id: id.clone(),
                ask: ask.clone(),
                research_ask: None,
                borrowed: None,
                answer: None,
                by: DecidedBy::Research,
                source: None,
                check: None,
                revision: w.revision,
                locked: false,
            });
            w.questions.push(Question {
                id: format!("q{i}"),
                decision_id: Some(id),
                text: ask,
                options: vec![],
            });
        }
        w.questions.push(Question {
            id: "person".into(),
            decision_id: None,
            text: "private person decision".into(),
            options: vec![],
        });
        let (person, technical) = questions(&w);
        assert_eq!((person, technical), (1, 10));
        let text = row(
            &w,
            &w.project,
            person,
            technical,
            Some(WaitReason::Answer),
            &[],
        )
        .unwrap();
        assert!(text.contains("내 결정이 필요한 질문 1개"));
        assert!(text.contains("기술 확인 10개") && text.contains("사용자 결정 대기"));
        assert!(!text.contains("read_config") && !text.contains("private"));
        w.questions.pop();
        let (person, technical) = questions(&w);
        assert_eq!((person, technical), (0, 10));
        let text = row(
            &w,
            &w.project,
            person,
            technical,
            Some(WaitReason::Answer),
            &[],
        )
        .unwrap();
        assert!(text.contains("기술 확인 보류"));
        assert!(!text.contains("사용자 결정 대기"));
    }

    fn connected_fixture() -> (Work, Attempt) {
        use crate::domain::akra_work::{
            attempt::{Candidate, LinkedBy, LinkedPull},
            engine::Engine,
        };
        let mut w = work();
        let pull = PullRef {
            repository_id: "R_1".into(),
            number: 12,
            head_sha: "1".repeat(40),
        };
        w.chunks.push(Chunk {
            id: "chunk".into(),
            title: "private title".into(),
            task: "private task".into(),
            needs: vec![],
            keeps: vec![],
            expected_lines: 1,
            model: None,
            revision: w.revision,
            state: ChunkState::Checking,
            note: Some("private note".into()),
            attempt_id: Some("builder".into()),
            pull: Some(pull.clone()),
        });
        let attempt = Attempt {
            id: "builder".into(),
            work_id: w.id.clone(),
            chunk_id: Some("chunk".into()),
            role: Role::Build,
            engine: Engine::Dot,
            model: None,
            revision: w.revision,
            started_at: 100,
            state: AttemptState::Passed,
            throw: None,
            candidates: vec![Candidate {
                pull: PullRef {
                    repository_id: "R_1".into(),
                    number: 99,
                    head_sha: "2".repeat(40),
                },
                base_branch: "dev".into(),
                from_fork: false,
                opened_at: 99,
                seen_at: 100,
            }],
            linked: Some(LinkedPull {
                pull,
                linked_by: LinkedBy::Reply,
            }),
            findings: vec![],
            observation: None,
            granted_projects: None,
        };
        (w, attempt)
    }

    #[test]
    fn only_current_exact_connected_attempt_is_reported_never_candidate() {
        let (w, a) = connected_fixture();
        let text = row(&w, &w.project, 0, 0, None, &[a.clone()]).unwrap();
        assert!(text.contains(&format!("PR #12 @ {}", "1".repeat(40))));
        assert!(text.contains("원격 미확인") && text.contains("연결 PR 검토·병합 결과 대기"));
        assert!(!text.contains("#99") && !text.contains("private"));

        let mut unlinked = a.clone();
        unlinked.linked = None;
        let mut wrong_repo = a.clone();
        wrong_repo.linked.as_mut().unwrap().pull.repository_id = "R_other".into();
        let mut wrong_sha = a.clone();
        wrong_sha.linked.as_mut().unwrap().pull.head_sha = "3".repeat(40);
        let mut old = a.clone();
        old.revision -= 1;
        let mut wrong_work = a.clone();
        wrong_work.work_id = "other".into();
        let mut closed = a.clone();
        closed.state = AttemptState::Failed;
        for attempts in [
            vec![],
            vec![unlinked],
            vec![wrong_repo],
            vec![wrong_sha],
            vec![old],
            vec![wrong_work],
            vec![closed],
            vec![a.clone(), a.clone()],
        ] {
            let text = row(&w, &w.project, 0, 0, None, &attempts).unwrap();
            assert!(!text.contains("PR #"), "{text}");
            assert!(!text.contains("연결 PR 검토"), "{text}");
        }
        let mut changed_repo = w.clone();
        changed_repo.repository.as_mut().unwrap().id = "R_other".into();
        assert!(
            !row(&changed_repo, &w.project, 0, 0, None, &[a])
                .unwrap()
                .contains("PR #")
        );
    }

    #[test]
    fn reservation_or_stale_review_is_not_confirmed_execution() {
        let (w, builder) = connected_fixture();
        let mut review = builder.clone();
        review.id = "review".into();
        review.role = Role::Review;
        review.linked = None;
        review.candidates.clear();
        review.state = AttemptState::Sending;
        let describe =
            |a: &Attempt| row(&w, &w.project, 0, 0, None, &[builder.clone(), a.clone()]).unwrap();
        assert!(describe(&review).contains("연결 PR 검토·병합 결과 대기"));
        review.state = AttemptState::Looking;
        assert!(describe(&review).contains("독립 검토 시도 진행 기록"));
        review.revision -= 1;
        assert!(describe(&review).contains("연결 PR 검토·병합 결과 대기"));

        let mut research = review;
        research.role = Role::Research;
        research.chunk_id = None;
        research.revision = w.revision;
        research.state = AttemptState::Sending;
        let describe = |a: &Attempt| {
            row(
                &w,
                &w.project,
                0,
                10,
                Some(WaitReason::Answer),
                &[a.clone()],
            )
            .unwrap()
        };
        assert!(describe(&research).contains("기술 요청 접수 미확인"));
        research.state = AttemptState::Thrown;
        assert!(describe(&research).contains("기술 확인 중"));
        research.revision -= 1;
        assert!(describe(&research).contains("기술 확인 보류"));
    }

    #[test]
    fn stopped_and_derived_scope_do_not_expose_details() {
        let mut w = work();
        w.stage = WorkStage::Stopped;
        assert!(row(&w, &w.project, 0, 0, None, &[]).is_none());
        let key = w.project_id.clone().unwrap();
        let mut view = WorkView {
            work: w,
            technical_question_ids: vec![],
            dot_room: None,
            not_started: false,
            bots: vec![],
            past_projects: BTreeMap::new(),
        };
        assert!(provenance_visible(&view, &key));
        let mut old = key.clone();
        old.generation -= 1;
        assert!(!provenance_visible(&view, &old));
        view.past_projects
            .insert("chunk".into(), vec!["foreign".into()]);
        assert!(!provenance_visible(&view, &key));
        view.past_projects
            .insert("chunk".into(), vec![key.id.clone()]);
        // Old unversioned origins cannot be promoted to a later generation.
        assert!(!provenance_visible(&view, &key));
        assert!(!unavailable(&view.work, &view.work.project).contains("private"));
    }

    #[test]
    fn limit_and_omitted_count_are_explicit_without_claiming_remote_state() {
        let rows = vec!["row".to_owned(); MAX_ROWS];
        let text = summary(&rows, 3, false, 1000).unwrap();
        assert!(text.contains("미표시 장부 작업 3건"));
        assert!(text.contains("1970-01-01 00:00:01 UTC") && text.contains("재확인하지 않았습니다"));
        assert_eq!(text.lines().filter(|line| *line == "row").count(), 6);
        assert!(summary(&vec!["row".to_owned(); MAX_ROWS + 1], 0, false, 1000).is_err());
    }
}
