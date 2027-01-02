#[cfg(any(test, feature = "test-support"))]
use std::collections::BTreeMap;
use std::collections::BTreeSet;
#[cfg(any(test, feature = "test-support"))]
use std::sync::{Mutex, OnceLock};

use anyhow::{Result, anyhow};
use serde::{Deserialize, Serialize};

use crate::domain::planning::{
    DirectionCatalogDocument, PriorityQueueProjection, TaskAuthorityDocument, TaskDefinition,
    TaskMutationProvenance, TaskStatus,
};

#[derive(Debug, Clone, PartialEq, Eq)]
/*
 * task authority snapshot은 planning task 저장소의 읽기 모델이다.
 * `TaskAuthorityDocument`는 원본 authority 문서이고 `PriorityQueueProjection`은 실행/선택 흐름에서
 * 바로 쓰기 쉬운 큐 관점 투영이다. 둘을 같은 revision으로 묶어야 문서와 큐가 서로 어긋나지 않는다.
 */
pub struct PlanningTaskAuthoritySnapshot {
    // optimistic commit에서 기준점으로 삼는 단조 증가 revision이다.
    pub planning_revision: i64,
    // task authority의 canonical 문서이다. task 상태, 메타데이터, 정책 판단의 원천이다.
    pub task_authority: TaskAuthorityDocument,
    // scheduler/runtime이 우선순위를 계산할 때 다시 파싱하지 않도록 함께 저장한 투영이다.
    pub queue_projection: PriorityQueueProjection,
}

#[derive(Debug, Clone, PartialEq, Eq)]
/*
 * direction authority snapshot은 작업 지시 카탈로그의 저장소 읽기 모델이다.
 * task authority와 같은 revision 체계를 쓰기 때문에 bootstrap, repair, authoring 서비스가
 * "내가 읽은 지시 문서를 기준으로 아직 최신인가"를 같은 방식으로 확인할 수 있다.
 */
pub struct PlanningDirectionAuthoritySnapshot {
    // direction catalog 저장 흐름의 optimistic 기준 revision이다.
    pub planning_revision: i64,
    // 실제 지시 카탈로그 문서이다. authoring/doctor 흐름이 이 내용을 기준으로 draft를 만든다.
    pub directions: DirectionCatalogDocument,
}

#[derive(Debug, Clone, Copy)]
/*
 * task authority commit 요청은 소유권을 가져오지 않고 문서 참조만 빌린다.
 * application service가 이미 만든 문서/큐 투영을 저장소 경계에 넘기는 얇은 명령 객체이며,
 * `observed_planning_revision`으로 lost update를 막는 비교 후 저장 계약을 표현한다.
 */
pub struct PlanningTaskAuthorityCommit<'a> {
    // 호출자가 마지막으로 본 revision이다. `None`이면 현재값과 무관하게 새 snapshot을 쓴다.
    pub observed_planning_revision: Option<i64>,
    // 저장할 task authority 문서 참조이다. 포트 구현체는 필요할 때 복제하거나 직렬화한다.
    pub task_authority: &'a TaskAuthorityDocument,
    // 같은 revision으로 저장할 우선순위 큐 투영이다.
    pub queue_projection: &'a PriorityQueueProjection,
}

#[derive(Debug, Clone, Copy)]
pub struct PlanningTaskAuthorityMutationAudit<'a> {
    pub task_ids: &'a [String],
    pub legacy_source_turn_id: Option<&'a str>,
    pub provenance: &'a TaskMutationProvenance,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlanningTaskAuthorityMutationKind {
    Created,
    Updated,
    Removed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanningTaskAuthorityMutationRecord {
    pub planning_revision: i64,
    pub task_id: String,
    pub task_title: String,
    pub mutation_kind: PlanningTaskAuthorityMutationKind,
    pub before_status: Option<TaskStatus>,
    pub before_updated_at: Option<String>,
    pub after_status: Option<TaskStatus>,
    pub after_updated_at: Option<String>,
    pub after_task: Option<TaskDefinition>,
    pub legacy_source_turn_id: Option<String>,
    pub provenance: TaskMutationProvenance,
}

pub fn task_authority_mutation_records(
    previous: Option<&TaskAuthorityDocument>,
    next: &TaskAuthorityDocument,
    planning_revision: i64,
    audit: Option<PlanningTaskAuthorityMutationAudit<'_>>,
) -> Vec<PlanningTaskAuthorityMutationRecord> {
    let previous_tasks = previous
        .map(|document| &document.tasks[..])
        .unwrap_or_default();
    let mut seen = std::collections::BTreeSet::new();
    let mut records = next
        .tasks
        .iter()
        .filter_map(|after| {
            let task_id = after.id.trim();
            if task_id.is_empty() || !seen.insert(task_id.to_string()) {
                return None;
            }
            let before = previous_tasks.iter().find(|task| task.id.trim() == task_id);
            if before == Some(after) {
                return None;
            }
            let (legacy_source_turn_id, provenance) = mutation_record_attribution(audit, task_id);
            Some(PlanningTaskAuthorityMutationRecord {
                planning_revision,
                task_id: after.id.clone(),
                task_title: after.title.clone(),
                mutation_kind: if before.is_some() {
                    PlanningTaskAuthorityMutationKind::Updated
                } else {
                    PlanningTaskAuthorityMutationKind::Created
                },
                before_status: before.map(|task| task.status),
                before_updated_at: before.map(|task| task.updated_at.clone()),
                after_status: Some(after.status),
                after_updated_at: Some(after.updated_at.clone()),
                after_task: Some(after.clone()),
                legacy_source_turn_id,
                provenance,
            })
        })
        .collect::<Vec<_>>();
    records.extend(previous_tasks.iter().filter_map(|before| {
        let task_id = before.id.trim();
        if task_id.is_empty()
            || next.tasks.iter().any(|task| task.id.trim() == task_id)
            || !seen.insert(task_id.to_string())
        {
            return None;
        }
        let (legacy_source_turn_id, provenance) = mutation_record_attribution(audit, task_id);
        Some(PlanningTaskAuthorityMutationRecord {
            planning_revision,
            task_id: before.id.clone(),
            task_title: before.title.clone(),
            mutation_kind: PlanningTaskAuthorityMutationKind::Removed,
            before_status: Some(before.status),
            before_updated_at: Some(before.updated_at.clone()),
            after_status: None,
            after_updated_at: None,
            after_task: None,
            legacy_source_turn_id,
            provenance,
        })
    }));
    records
}

fn mutation_record_attribution(
    audit: Option<PlanningTaskAuthorityMutationAudit<'_>>,
    task_id: &str,
) -> (Option<String>, TaskMutationProvenance) {
    let Some(audit) = audit.filter(|audit| {
        audit
            .task_ids
            .iter()
            .any(|audited_task_id| audited_task_id.trim() == task_id)
    }) else {
        return (
            None,
            TaskMutationProvenance::new(crate::domain::planning::OriginSessionKind::System),
        );
    };
    (
        audit
            .legacy_source_turn_id
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string),
        audit.provenance.clone(),
    )
}

#[derive(Debug, Clone, Copy)]
/*
 * direction authority commit은 task commit과 같은 revision 충돌 모델을 공유한다.
 * 별도 타입으로 분리해 task 문서와 direction 카탈로그가 섞여 저장되는 실수를 타입 수준에서 막는다.
 */
pub struct PlanningDirectionAuthorityCommit<'a> {
    // 호출자가 읽었던 direction authority revision이다.
    pub observed_planning_revision: Option<i64>,
    // 저장할 direction catalog 문서 참조이다.
    pub directions: &'a DirectionCatalogDocument,
    // Workspace-wide direction maintenance may hold an exclusive authority
    // mutation claim. Concrete stores validate this token in the same commit
    // transaction instead of treating a preflight check as sufficient.
    pub authority_mutation_owner_token: Option<&'a str>,
}

#[derive(Debug, Clone, Copy)]
/*
 * direction/task authority를 같은 planning revision으로 함께 저장해야 하는 callsite를 위한 묶음 commit 명령이다.
 * admin 문서 commit처럼 여러 문서를 한 편집 세션에서 동시에 반영할 때, concrete adapter는 이 값을 한 transaction으로
 * 처리해 반쪽 authority를 남기지 않을 수 있다.
 */
pub struct PlanningAuthoritySnapshotCommit<'a> {
    // 호출자가 마지막으로 본 planning revision이다.
    pub observed_planning_revision: Option<i64>,
    // 저장할 direction catalog 문서 참조이다.
    pub directions: &'a DirectionCatalogDocument,
    // 저장할 task authority 문서 참조이다.
    pub task_authority: &'a TaskAuthorityDocument,
    // task authority와 같은 revision으로 저장할 우선순위 큐 투영이다.
    pub queue_projection: &'a PriorityQueueProjection,
}

#[derive(Debug, Clone, PartialEq, Eq)]
/*
 * commit 결과는 단순 성공/실패가 아니라 충돌 정보를 값으로 돌려준다.
 * 이 덕분에 service는 저장소 오류와 동시 수정 충돌을 구분하고, 필요하면 최신 snapshot을 다시 읽어
 * merge, retry, 사용자 안내 같은 후속 정책을 선택할 수 있다.
 */
pub enum PlanningTaskAuthorityCommitResult {
    Committed {
        // 성공적으로 저장된 최신 revision이다. 호출자는 이후 commit의 observed 값으로 사용할 수 있다.
        planning_revision: i64,
        // 실제 저장소 상태가 바뀌었는지 나타낸다. false면 현재 snapshot이 이미 요청과 같아 no-op이었다는 뜻이다.
        changed: bool,
    },
    Conflict {
        // 호출자가 기준으로 삼았던 오래된 revision이다.
        observed_planning_revision: i64,
        // 저장소에 이미 존재하는 최신 revision이다.
        current_planning_revision: i64,
    },
}

/*
 * `PlanningTaskRepositoryPort`는 planning authority 문서를 저장하는 outbound 경계이다.
 * application 계층은 파일, SQLite, 테스트 double 중 무엇이 뒤에 있는지 모르고 snapshot 단위로 읽고 쓴다.
 * 메서드는 direction authority와 task authority를 같은 패턴으로 나눠, 서로 다른 문서의 생명주기를
 * 독립적으로 관리하면서도 revision 충돌 처리 방식은 동일하게 유지한다.
 */
pub trait PlanningTaskRepositoryPort: Send + Sync {
    // workspace에 저장된 direction authority snapshot을 읽는다. 아직 없으면 `Ok(None)`이다.
    fn load_direction_authority_snapshot(
        &self,
        // snapshot을 namespace로 분리하는 workspace 기준 경로/식별자이다.
        workspace_dir: &str,
    ) -> Result<Option<PlanningDirectionAuthoritySnapshot>>;

    // direction authority snapshot을 revision 조건부로 저장한다.
    fn commit_direction_authority_snapshot(
        &self,
        // 저장 대상 workspace namespace이다.
        workspace_dir: &str,
        // 저장할 direction catalog와 관측 revision을 담은 명령이다.
        commit: PlanningDirectionAuthorityCommit<'_>,
    ) -> Result<PlanningTaskAuthorityCommitResult>;

    // workspace의 direction authority snapshot을 제거해 bootstrap/seed가 다시 만들 수 있게 한다.
    fn clear_direction_authority_snapshot(&self, workspace_dir: &str) -> Result<()>;

    // workspace에 저장된 task authority와 큐 투영을 같은 revision으로 읽는다.
    fn load_task_authority_snapshot(
        &self,
        // snapshot을 찾을 workspace namespace이다.
        workspace_dir: &str,
    ) -> Result<Option<PlanningTaskAuthoritySnapshot>>;

    /// Akra 가 맡긴 일 (`akra_work`) 의 작업들이다. 그 글에는 다른 프로젝트에서 빌린 것이 있을 수 있으므로, 그 일을 맡은
    /// 작업자가 아닌 대화와 봇에게는 주지 않는다 (#4713). 읽지 못한 오류를 빈 것으로 바꾸지 않는다.
    fn handed_task_ids(&self, _workspace_dir: &str) -> Result<BTreeSet<String>> {
        Err(anyhow!("this repository cannot tell handed work"))
    }

    // task authority와 queue projection을 한 revision으로 조건부 저장한다.
    fn commit_task_authority_snapshot(
        &self,
        // 저장 대상 workspace namespace이다.
        workspace_dir: &str,
        // 저장할 task authority, queue projection, observed revision을 담은 명령이다.
        commit: PlanningTaskAuthorityCommit<'_>,
    ) -> Result<PlanningTaskAuthorityCommitResult>;

    fn commit_task_authority_mutation_snapshot(
        &self,
        workspace_dir: &str,
        commit: PlanningTaskAuthorityCommit<'_>,
        _audit: PlanningTaskAuthorityMutationAudit<'_>,
    ) -> Result<PlanningTaskAuthorityCommitResult> {
        self.commit_task_authority_snapshot(workspace_dir, commit)
    }

    fn load_task_authority_mutations(
        &self,
        _workspace_dir: &str,
        _after_planning_revision: i64,
        _through_planning_revision: i64,
    ) -> Result<Vec<PlanningTaskAuthorityMutationRecord>> {
        Ok(Vec::new())
    }

    /*
     * direction/task authority를 한 편집 세션 단위로 함께 저장한다.
     * 기본 구현은 두 commit을 순차 호출하는 fallback이며, shared transaction을 지원하는 concrete adapter는
     * 이 메서드를 override해 반쪽 authority commit을 막아야 한다.
     */
    fn commit_planning_authority_snapshot(
        &self,
        workspace_dir: &str,
        commit: PlanningAuthoritySnapshotCommit<'_>,
    ) -> Result<PlanningTaskAuthorityCommitResult> {
        let direction_result = self.commit_direction_authority_snapshot(
            workspace_dir,
            PlanningDirectionAuthorityCommit {
                observed_planning_revision: commit.observed_planning_revision,
                directions: commit.directions,
                authority_mutation_owner_token: None,
            },
        )?;
        let (planning_revision, direction_changed) = match direction_result {
            PlanningTaskAuthorityCommitResult::Committed {
                planning_revision,
                changed,
            } => (planning_revision, changed),
            PlanningTaskAuthorityCommitResult::Conflict {
                observed_planning_revision,
                current_planning_revision,
            } => {
                return Ok(PlanningTaskAuthorityCommitResult::Conflict {
                    observed_planning_revision,
                    current_planning_revision,
                });
            }
        };
        let task_result = self.commit_task_authority_snapshot(
            workspace_dir,
            PlanningTaskAuthorityCommit {
                observed_planning_revision: Some(planning_revision),
                task_authority: commit.task_authority,
                queue_projection: commit.queue_projection,
            },
        )?;
        Ok(match task_result {
            PlanningTaskAuthorityCommitResult::Committed {
                planning_revision,
                changed,
            } => PlanningTaskAuthorityCommitResult::Committed {
                planning_revision,
                changed: direction_changed || changed,
            },
            PlanningTaskAuthorityCommitResult::Conflict {
                observed_planning_revision,
                current_planning_revision,
            } => PlanningTaskAuthorityCommitResult::Conflict {
                observed_planning_revision,
                current_planning_revision,
            },
        })
    }

    // workspace의 task authority snapshot을 제거한다. direction snapshot과 별도로 초기화할 수 있다.
    fn clear_task_authority_snapshot(&self, workspace_dir: &str) -> Result<()>;
}

const CONSISTENT_AUTHORITY_SNAPSHOT_LOAD_ATTEMPTS: usize = 3;

pub fn load_consistent_planning_authority_snapshots(
    repository: &dyn PlanningTaskRepositoryPort,
    workspace_dir: &str,
) -> Result<(
    Option<PlanningDirectionAuthoritySnapshot>,
    Option<PlanningTaskAuthoritySnapshot>,
)> {
    let mut last_direction_snapshot = None;
    let mut last_task_snapshot = None;

    for _ in 0..CONSISTENT_AUTHORITY_SNAPSHOT_LOAD_ATTEMPTS {
        let direction_snapshot = repository.load_direction_authority_snapshot(workspace_dir)?;
        let task_snapshot = repository.load_task_authority_snapshot(workspace_dir)?;
        match (direction_snapshot.as_ref(), task_snapshot.as_ref()) {
            (Some(direction_snapshot), Some(task_snapshot))
                if direction_snapshot.planning_revision == task_snapshot.planning_revision =>
            {
                return Ok((
                    Some(direction_snapshot.clone()),
                    Some(task_snapshot.clone()),
                ));
            }
            (None, _) | (_, None) => return Ok((direction_snapshot, task_snapshot)),
            _ => {}
        }
        last_direction_snapshot = direction_snapshot;
        last_task_snapshot = task_snapshot;
    }

    let direction_revision = last_direction_snapshot
        .as_ref()
        .map(|snapshot| snapshot.planning_revision);
    let task_revision = last_task_snapshot
        .as_ref()
        .map(|snapshot| snapshot.planning_revision);
    Err(anyhow!(
        "planning authority changed while loading direction/task snapshots (direction revision {direction_revision:?}, task revision {task_revision:?}); reload and retry"
    ))
}

#[derive(Debug, Default)]
/*
 * `NoopPlanningTaskRepositoryPort`는 tests가 DB adapter 없이 authority revision 흐름을 연습하기 위한
 * in-memory fake다. Production composition은 실제 repository boundary를 명시적으로 주입한다.
 */
#[cfg(any(test, feature = "test-support"))]
pub struct NoopPlanningTaskRepositoryPort;

#[cfg(any(test, feature = "test-support"))]
impl NoopPlanningTaskRepositoryPort {
    /// `None` 이면 맡긴 일인지 읽지 못한다.
    pub fn set_handed_task_ids(&self, workspace_dir: &str, task_ids: Option<&[&str]>) {
        let task_ids = task_ids.map(|ids| ids.iter().map(ToString::to_string).collect());
        noop_handed_task_store()
            .lock()
            .unwrap()
            .insert(workspace_dir.to_string(), task_ids);
    }

    /// 지금부터 `reads` 번째로 작업을 읽은 바로 뒤에 `change` 를 한 번 부른다. 읽기와 쓰기 사이에 낀 변경을 만든다.
    pub fn after_task_read(
        &self,
        workspace_dir: &str,
        reads: usize,
        change: impl FnOnce() + Send + 'static,
    ) {
        let change = (reads, Box::new(change) as NoopChange);
        let mut store = noop_change_store().lock().unwrap();
        store.insert(workspace_dir.to_string(), change);
    }
}

#[cfg(any(test, feature = "test-support"))]
impl PlanningTaskRepositoryPort for NoopPlanningTaskRepositoryPort {
    fn handed_task_ids(&self, workspace_dir: &str) -> Result<BTreeSet<String>> {
        let store = noop_handed_task_store().lock().unwrap();
        let task_ids = store.get(workspace_dir).cloned();
        task_ids
            .unwrap_or_else(|| Some(BTreeSet::new()))
            .ok_or_else(|| anyhow!("the handed tasks are unavailable"))
    }

    // direction snapshot 전역 map에서 workspace별 값을 복제해 반환한다.
    fn load_direction_authority_snapshot(
        &self,
        // map key로 쓰이는 workspace namespace이다.
        workspace_dir: &str,
    ) -> Result<Option<PlanningDirectionAuthoritySnapshot>> {
        // Mutex를 잠근 동안만 map을 보고, 밖으로는 owned snapshot을 돌려 잠금 수명을 짧게 유지한다.
        Ok(noop_direction_authority_store()
            .lock()
            .expect("noop direction authority store should not be poisoned")
            .get(workspace_dir)
            .cloned())
    }

    // direction snapshot을 optimistic revision 규칙으로 갱신한다.
    fn commit_direction_authority_snapshot(
        &self,
        // 저장할 workspace namespace이다.
        workspace_dir: &str,
        // 저장할 문서 참조와 호출자가 관측한 revision이다.
        commit: PlanningDirectionAuthorityCommit<'_>,
    ) -> Result<PlanningTaskAuthorityCommitResult> {
        // 현재 revision 확인과 새 snapshot 삽입을 같은 lock 범위에서 수행해 테스트 환경의 lost update를 막는다.
        let mut revision_store = noop_planning_revision_store()
            .lock()
            .expect("noop planning revision store should not be poisoned");
        let mut direction_store = noop_direction_authority_store()
            .lock()
            .expect("noop direction authority store should not be poisoned");
        let mut task_store = noop_task_authority_store()
            .lock()
            .expect("noop task authority store should not be poisoned");
        // direction/task snapshot은 같은 planning revision을 공유하므로 공용 revision을 기준으로 충돌을 검사한다.
        let current_revision = revision_store.get(workspace_dir).copied().unwrap_or(0);
        // 호출자가 읽은 revision과 현재 revision이 다르면 저장하지 않고 충돌 정보를 돌려준다.
        if let Some(observed_revision) = commit.observed_planning_revision
            && observed_revision != current_revision
        {
            return Ok(PlanningTaskAuthorityCommitResult::Conflict {
                observed_planning_revision: observed_revision,
                current_planning_revision: current_revision,
            });
        }
        // 현재 snapshot이 이미 요청과 같으면 no-op으로 보고 revision을 올리지 않는다.
        if let Some(existing_snapshot) = direction_store.get(workspace_dir)
            && existing_snapshot.directions == *commit.directions
        {
            return Ok(PlanningTaskAuthorityCommitResult::Committed {
                planning_revision: current_revision,
                changed: false,
            });
        }
        // 성공 commit은 revision을 하나 올려 후속 읽기/쓰기의 기준점을 바꾼다.
        let planning_revision = current_revision + 1;
        revision_store.insert(workspace_dir.to_string(), planning_revision);
        direction_store.insert(
            workspace_dir.to_string(),
            PlanningDirectionAuthoritySnapshot {
                planning_revision,
                // commit 객체는 참조만 들고 있으므로 in-memory store에는 owned document로 복제한다.
                directions: commit.directions.clone(),
            },
        );
        if let Some(task_snapshot) = task_store.get_mut(workspace_dir) {
            task_snapshot.planning_revision = planning_revision;
        }
        Ok(PlanningTaskAuthorityCommitResult::Committed {
            planning_revision,
            changed: true,
        })
    }

    fn commit_planning_authority_snapshot(
        &self,
        workspace_dir: &str,
        commit: PlanningAuthoritySnapshotCommit<'_>,
    ) -> Result<PlanningTaskAuthorityCommitResult> {
        let mut revision_store = noop_planning_revision_store()
            .lock()
            .expect("noop planning revision store should not be poisoned");
        let mut direction_store = noop_direction_authority_store()
            .lock()
            .expect("noop direction authority store should not be poisoned");
        let mut task_store = noop_task_authority_store()
            .lock()
            .expect("noop task authority store should not be poisoned");
        let current_revision = revision_store.get(workspace_dir).copied().unwrap_or(0);
        if let Some(observed_revision) = commit.observed_planning_revision
            && observed_revision != current_revision
        {
            return Ok(PlanningTaskAuthorityCommitResult::Conflict {
                observed_planning_revision: observed_revision,
                current_planning_revision: current_revision,
            });
        }
        let direction_unchanged = direction_store
            .get(workspace_dir)
            .is_some_and(|snapshot| snapshot.directions == *commit.directions);
        let task_unchanged = task_store.get(workspace_dir).is_some_and(|snapshot| {
            snapshot.task_authority == *commit.task_authority
                && snapshot.queue_projection == *commit.queue_projection
        });
        if direction_unchanged && task_unchanged {
            return Ok(PlanningTaskAuthorityCommitResult::Committed {
                planning_revision: current_revision,
                changed: false,
            });
        }
        let planning_revision = current_revision + 1;
        revision_store.insert(workspace_dir.to_string(), planning_revision);
        direction_store.insert(
            workspace_dir.to_string(),
            PlanningDirectionAuthoritySnapshot {
                planning_revision,
                directions: commit.directions.clone(),
            },
        );
        task_store.insert(
            workspace_dir.to_string(),
            PlanningTaskAuthoritySnapshot {
                planning_revision,
                task_authority: commit.task_authority.clone(),
                queue_projection: commit.queue_projection.clone(),
            },
        );
        Ok(PlanningTaskAuthorityCommitResult::Committed {
            planning_revision,
            changed: true,
        })
    }

    // direction snapshot을 workspace 단위로 제거한다.
    fn clear_direction_authority_snapshot(&self, workspace_dir: &str) -> Result<()> {
        let mut revision_store = noop_planning_revision_store()
            .lock()
            .expect("noop planning revision store should not be poisoned");
        let mut direction_store = noop_direction_authority_store()
            .lock()
            .expect("noop direction authority store should not be poisoned");
        let mut task_store = noop_task_authority_store()
            .lock()
            .expect("noop task authority store should not be poisoned");
        let removed = direction_store.remove(workspace_dir);
        if removed.is_some() {
            let planning_revision = revision_store.get(workspace_dir).copied().unwrap_or(0) + 1;
            revision_store.insert(workspace_dir.to_string(), planning_revision);
            if let Some(task_snapshot) = task_store.get_mut(workspace_dir) {
                task_snapshot.planning_revision = planning_revision;
            }
        }
        Ok(())
    }

    // task authority snapshot 전역 map에서 workspace별 값을 복제해 반환한다.
    fn load_task_authority_snapshot(
        &self,
        // map key로 쓰이는 workspace namespace이다.
        workspace_dir: &str,
    ) -> Result<Option<PlanningTaskAuthoritySnapshot>> {
        // snapshot은 clone되어 반환되므로 caller가 값을 수정해도 store 내부 상태는 바뀌지 않는다.
        let snapshot = noop_task_authority_store()
            .lock()
            .expect("noop task authority store should not be poisoned")
            .get(workspace_dir)
            .cloned();
        let due = {
            let mut store = noop_change_store().lock().unwrap();
            if let Some((reads, _)) = store.get_mut(workspace_dir) {
                *reads -= 1;
            }
            let now = matches!(store.get(workspace_dir), Some((0, _)));
            now.then(|| store.remove(workspace_dir)).flatten()
        };
        if let Some((_, change)) = due {
            change();
        }
        Ok(snapshot)
    }

    // task authority 문서와 큐 투영을 같은 revision으로 저장한다.
    fn commit_task_authority_snapshot(
        &self,
        // 저장할 workspace namespace이다.
        workspace_dir: &str,
        // 저장할 task authority, queue projection, observed revision이다.
        commit: PlanningTaskAuthorityCommit<'_>,
    ) -> Result<PlanningTaskAuthorityCommitResult> {
        // 현재 revision 검사와 새 snapshot 삽입을 같은 Mutex guard 안에서 처리한다.
        let mut revision_store = noop_planning_revision_store()
            .lock()
            .expect("noop planning revision store should not be poisoned");
        let mut direction_store = noop_direction_authority_store()
            .lock()
            .expect("noop direction authority store should not be poisoned");
        let mut task_store = noop_task_authority_store()
            .lock()
            .expect("noop task authority store should not be poisoned");
        // direction/task snapshot은 같은 planning revision을 공유하므로 공용 revision을 기준으로 충돌을 검사한다.
        let current_revision = revision_store.get(workspace_dir).copied().unwrap_or(0);
        // observed revision이 현재와 다르면 task 문서와 queue projection 모두 저장하지 않는다.
        if let Some(observed_revision) = commit.observed_planning_revision
            && observed_revision != current_revision
        {
            return Ok(PlanningTaskAuthorityCommitResult::Conflict {
                observed_planning_revision: observed_revision,
                current_planning_revision: current_revision,
            });
        }
        if let Some(existing_snapshot) = task_store.get(workspace_dir)
            && existing_snapshot.task_authority == *commit.task_authority
            && existing_snapshot.queue_projection == *commit.queue_projection
        {
            return Ok(PlanningTaskAuthorityCommitResult::Committed {
                planning_revision: current_revision,
                changed: false,
            });
        }
        let previous = task_store.get(workspace_dir).cloned();
        // 성공하면 두 문서가 같은 새 revision을 공유한다.
        let planning_revision = current_revision + 1;
        revision_store.insert(workspace_dir.to_string(), planning_revision);
        task_store.insert(
            workspace_dir.to_string(),
            PlanningTaskAuthoritySnapshot {
                planning_revision,
                // 참조로 받은 task authority를 store가 소유하도록 복제한다.
                task_authority: commit.task_authority.clone(),
                // task authority와 동시에 산출된 큐 투영도 같은 snapshot에 넣는다.
                queue_projection: commit.queue_projection.clone(),
            },
        );
        if let Some(direction_snapshot) = direction_store.get_mut(workspace_dir) {
            direction_snapshot.planning_revision = planning_revision;
        }
        let records = task_authority_mutation_records(
            previous.as_ref().map(|snapshot| &snapshot.task_authority),
            commit.task_authority,
            planning_revision,
            None,
        );
        noop_task_authority_mutation_store()
            .lock()
            .expect("noop task mutation store should not be poisoned")
            .entry(workspace_dir.to_string())
            .or_default()
            .extend(records);
        Ok(PlanningTaskAuthorityCommitResult::Committed {
            planning_revision,
            changed: true,
        })
    }

    fn commit_task_authority_mutation_snapshot(
        &self,
        workspace_dir: &str,
        commit: PlanningTaskAuthorityCommit<'_>,
        audit: PlanningTaskAuthorityMutationAudit<'_>,
    ) -> Result<PlanningTaskAuthorityCommitResult> {
        let previous = self.load_task_authority_snapshot(workspace_dir)?;
        let result = self.commit_task_authority_snapshot(workspace_dir, commit)?;
        if let PlanningTaskAuthorityCommitResult::Committed {
            planning_revision,
            changed: true,
        } = result
        {
            let records = task_authority_mutation_records(
                previous.as_ref().map(|snapshot| &snapshot.task_authority),
                commit.task_authority,
                planning_revision,
                Some(audit),
            );
            let mut mutation_store = noop_task_authority_mutation_store()
                .lock()
                .expect("noop task mutation store should not be poisoned");
            let workspace_records = mutation_store.entry(workspace_dir.to_string()).or_default();
            workspace_records.retain(|record| record.planning_revision != planning_revision);
            workspace_records.extend(records);
        }
        Ok(result)
    }

    fn load_task_authority_mutations(
        &self,
        workspace_dir: &str,
        after_planning_revision: i64,
        through_planning_revision: i64,
    ) -> Result<Vec<PlanningTaskAuthorityMutationRecord>> {
        Ok(noop_task_authority_mutation_store()
            .lock()
            .expect("noop task mutation store should not be poisoned")
            .get(workspace_dir)
            .into_iter()
            .flatten()
            .filter(|record| {
                record.planning_revision > after_planning_revision
                    && record.planning_revision <= through_planning_revision
            })
            .cloned()
            .collect())
    }

    // task authority snapshot을 workspace 단위로 제거한다.
    fn clear_task_authority_snapshot(&self, workspace_dir: &str) -> Result<()> {
        let mut revision_store = noop_planning_revision_store()
            .lock()
            .expect("noop planning revision store should not be poisoned");
        let mut direction_store = noop_direction_authority_store()
            .lock()
            .expect("noop direction authority store should not be poisoned");
        let mut task_store = noop_task_authority_store()
            .lock()
            .expect("noop task authority store should not be poisoned");
        let removed = task_store.remove(workspace_dir);
        if removed.is_some() {
            let planning_revision = revision_store.get(workspace_dir).copied().unwrap_or(0) + 1;
            revision_store.insert(workspace_dir.to_string(), planning_revision);
            if let Some(direction_snapshot) = direction_store.get_mut(workspace_dir) {
                direction_snapshot.planning_revision = planning_revision;
            }
        }
        noop_task_authority_mutation_store()
            .lock()
            .expect("noop task mutation store should not be poisoned")
            .remove(workspace_dir);
        Ok(())
    }
}

/*
 * task authority용 전역 in-memory store이다.
 * `OnceLock`은 첫 호출 때만 `Mutex<BTreeMap<...>>`을 만들고 이후에는 같은 인스턴스를 공유한다.
 * 실제 adapter가 없는 경로에서도 여러 service 인스턴스가 같은 process 안에서 snapshot을 다시 읽을 수 있다.
 */
#[cfg(any(test, feature = "test-support"))]
fn noop_task_authority_store() -> &'static Mutex<BTreeMap<String, PlanningTaskAuthoritySnapshot>> {
    static STORE: OnceLock<Mutex<BTreeMap<String, PlanningTaskAuthoritySnapshot>>> =
        OnceLock::new();
    STORE.get_or_init(|| Mutex::new(BTreeMap::new()))
}

/*
 * direction authority용 전역 in-memory store이다.
 * task authority와 저장소를 분리해 clear/commit이 서로 간섭하지 않도록 만들고,
 * 두 문서가 독립적인 revision 흐름을 갖는다는 포트 계약도 테스트 double에서 그대로 보존한다.
 */
#[cfg(any(test, feature = "test-support"))]
fn noop_direction_authority_store()
-> &'static Mutex<BTreeMap<String, PlanningDirectionAuthoritySnapshot>> {
    static STORE: OnceLock<Mutex<BTreeMap<String, PlanningDirectionAuthoritySnapshot>>> =
        OnceLock::new();
    STORE.get_or_init(|| Mutex::new(BTreeMap::new()))
}

#[cfg(any(test, feature = "test-support"))]
fn noop_handed_task_store() -> &'static Mutex<BTreeMap<String, Option<BTreeSet<String>>>> {
    static STORE: OnceLock<Mutex<BTreeMap<String, Option<BTreeSet<String>>>>> = OnceLock::new();
    STORE.get_or_init(|| Mutex::new(BTreeMap::new()))
}

#[cfg(any(test, feature = "test-support"))]
type NoopChange = Box<dyn FnOnce() + Send>;

#[cfg(any(test, feature = "test-support"))]
fn noop_change_store() -> &'static Mutex<BTreeMap<String, (usize, NoopChange)>> {
    static STORE: OnceLock<Mutex<BTreeMap<String, (usize, NoopChange)>>> = OnceLock::new();
    STORE.get_or_init(|| Mutex::new(BTreeMap::new()))
}

#[cfg(any(test, feature = "test-support"))]
fn noop_planning_revision_store() -> &'static Mutex<BTreeMap<String, i64>> {
    static STORE: OnceLock<Mutex<BTreeMap<String, i64>>> = OnceLock::new();
    STORE.get_or_init(|| Mutex::new(BTreeMap::new()))
}

#[cfg(any(test, feature = "test-support"))]
fn noop_task_authority_mutation_store()
-> &'static Mutex<BTreeMap<String, Vec<PlanningTaskAuthorityMutationRecord>>> {
    static STORE: OnceLock<Mutex<BTreeMap<String, Vec<PlanningTaskAuthorityMutationRecord>>>> =
        OnceLock::new();
    STORE.get_or_init(|| Mutex::new(BTreeMap::new()))
}
