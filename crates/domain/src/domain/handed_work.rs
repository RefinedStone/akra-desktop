//! Akra 가 저장소의 kernel 에 맡긴 일 조각이다 (plan 65 C5, #4450). kernel 과 Gateway 가 이 값을 함께 쓴다.
//! 시도 id 하나는 실행 하나이다: 실패한 시도는 다시 돌지 않는다. 다시 시키려면 새 시도 id 로 맡긴다.
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::parallel_mode::{ParallelModeAgentSessionDetailSnapshot, ParallelModeQueueItemState};
use super::planning::TaskStatus;

/// 이 일의 work order 출처이다. 시도 id 가 work order id 이다.
pub const HANDED_WORK_ORIGIN: &str = "akra_work";

/// 맡긴 일을 받은 작업자의 첫 글은 이것으로 시작한다. 그 대화에는 다른 프로젝트에서 빌린 글이 있을 수 있으므로, 대화를
/// 모으는 쪽은 이 표지가 있는 대화를 통째로 뺀다. 이미 만든 대화도 알아보아야 하므로 바꾸지 않는다.
pub const HANDED_WORK_MARK: &str = "[akra-handed-work cf4d978c-49d8-46f7-90e0-4e600a8963a0]";

/// 맡길 때 정해져 바뀌지 않는 것이다.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HandedWorkTerms {
    /// PR 을 열 브랜치이다. kernel 의 통합 브랜치와 같아야 한다.
    pub base_branch: String,
    /// 이어서 만들 커밋이다. 없으면 통합 브랜치의 끝에서 시작한다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_commit_sha: Option<String>,
    /// 할 일의 글을 쓴 봇이 본 프로젝트이다. 기다리는 사이에 하나라도 잠기면 시작하지 않는다 (#4704).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub seen_projects: Vec<String>,
    /// 잠겨 있어도 보내는 프로젝트이다: 사람이 이번만 허락했거나, 할 일에 그 글이 있는 이 저장소의 프로젝트이다. 기다리는 사이에
    /// 하나라도 잊으면 시작하지 않는다.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub granted_projects: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HandedWorkRequest {
    pub attempt_id: String,
    pub title: String,
    /// 만드는 봇이 읽을 할 일이다.
    pub task: String,
    pub terms: HandedWorkTerms,
}

/// kernel 의 장부에 있는 한 시도이다.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HandedWork {
    pub terms: HandedWorkTerms,
    /// 정해져 바뀌지 않는 끝이다: 봇이 시작하지 못한 까닭이나 열린 PR. 실패이면 다시 배정하지 않는다.
    pub outcome: Option<HandedWorkState>,
    /// 봇의 첫 실행이 기록되었다.
    pub started: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum HandedWorkFailure {
    /// The start commit cannot be fetched, or it has no single merge base with the base branch.
    StartCommitUnavailable,
    /// The integration branch of the repository changed before the work started.
    BaseBranchChanged,
    /// A project that the text of the work came from was locked or forgotten before the work started, or its lock
    /// could not be read.
    ProjectLocked,
    /// The worker did not start.
    StartupFailed,
    /// The worker or the completion of its result failed.
    RunFailed,
    /// The Akra process that ran the worker stopped.
    RunInterrupted,
    /// The result could not be pushed or its pull request could not be opened.
    DeliveryBlocked,
    /// The run ended without a pull request.
    NoPullRequest,
    /// A person cancelled, finished or removed the task.
    TaskClosed,
}

/// What became of one handed attempt. The kernel reads it from its records, so a restart does not change it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum HandedWorkState {
    /// The kernel has no record of this attempt.
    NotKnown,
    /// The work waits for a parallel slot. It also waits while parallel mode is off.
    Waiting,
    Running,
    /// The pull request is open. The kernel does not merge it.
    Pull {
        number: u64,
        head_sha: String,
    },
    Failed {
        reason: HandedWorkFailure,
    },
}

/// 한 시도의 작업에 대해 kernel 이 지금 가진 것이다. 다른 작업의 줄은 넣지 않는다.
#[derive(Clone, Copy, Debug)]
pub struct HandedWorkRecords<'a> {
    pub work: &'a HandedWork,
    /// 없으면 사람이 작업을 지웠다.
    pub task: Option<TaskStatus>,
    pub leased: bool,
    /// 가장 새 실행이다.
    pub session: Option<&'a ParallelModeAgentSessionDetailSnapshot>,
    pub delivery: Option<HandedWorkDelivery>,
}

/// 아직 PR 이 없는 배달이다.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HandedWorkDelivery {
    pub state: ParallelModeQueueItemState,
    /// 증거를 기다리거나 kernel 이 스스로 다시 시도한다. 끝난 것이 아니다.
    pub waits: bool,
}

impl HandedWorkState {
    pub fn from_records(records: HandedWorkRecords<'_>) -> Self {
        use HandedWorkFailure as Failure;
        let failed = |reason| Self::Failed { reason };
        if let Some(outcome) = &records.work.outcome {
            return outcome.clone();
        }
        if matches!(records.task, None | Some(TaskStatus::Cancelled)) {
            return failed(Failure::TaskClosed);
        }
        if let Some(delivery) = records.delivery {
            return match delivery.state {
                ParallelModeQueueItemState::Failed => failed(Failure::DeliveryBlocked),
                ParallelModeQueueItemState::Blocked if !delivery.waits => {
                    failed(Failure::DeliveryBlocked)
                }
                ParallelModeQueueItemState::Done => failed(Failure::NoPullRequest),
                _ => Self::Running,
            };
        }
        let session = records.session;
        if let Some(session) = session.filter(|session| session.state_label == "failed") {
            return failed(if session.official_completion_interrupted() {
                Failure::RunInterrupted
            } else {
                Failure::RunFailed
            });
        }
        if records.leased {
            return Self::Running;
        }
        if records.work.started {
            return failed(
                if session.is_some_and(|session| session.state_label == "cleaned") {
                    Failure::NoPullRequest
                } else {
                    Failure::RunInterrupted
                },
            );
        }
        if records.task == Some(TaskStatus::Done) {
            return failed(Failure::TaskClosed);
        }
        // 시작하기 전에 놓은 slot 은 실행이 아니다. kernel 이 다시 배정한다.
        Self::Waiting
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use HandedWorkFailure as Failure;
    use HandedWorkState as State;
    use ParallelModeQueueItemState as Queue;

    fn work(outcome: Option<State>, started: bool) -> HandedWork {
        HandedWork {
            terms: HandedWorkTerms {
                base_branch: "dev".into(),
                start_commit_sha: None,
                seen_projects: Vec::new(),
                granted_projects: Vec::new(),
            },
            outcome,
            started,
        }
    }

    /// 본 프로젝트를 적기 전의 장부도 읽고, 본 것이 없으면 전과 같은 글을 적는다 (#4704).
    #[test]
    fn terms_without_the_seen_projects_are_the_old_terms() {
        let old = r#"{"base_branch":"dev"}"#;
        let terms: HandedWorkTerms = serde_json::from_str(old).unwrap();
        assert_eq!(terms, work(None, false).terms);
        assert_eq!(serde_json::to_string(&terms).unwrap(), old);
    }

    fn records(work: &HandedWork) -> HandedWorkRecords<'_> {
        HandedWorkRecords {
            work,
            task: Some(TaskStatus::Ready),
            leased: false,
            session: None,
            delivery: None,
        }
    }

    fn session(state: &str, refresh_outcome: &str) -> ParallelModeAgentSessionDetailSnapshot {
        serde_json::from_value(serde_json::json!({
            "session_key": "s", "agent_id": "a", "task_id": "t", "task_title": "t", "slot_id": "slot-1",
            "thread_id": null, "worktree_path": "/w", "branch_name": "b", "lease_started_at": "",
            "state_label": state, "completion_state_label": state,
            "latest_summary":
                ParallelModeAgentSessionDetailSnapshot::OFFICIAL_COMPLETION_FAILURE_SUMMARY,
            "validation_summary": "", "authority_refresh_outcome": refresh_outcome,
            "distributor_outcome": null, "history": [], "updated_at": ""
        }))
        .unwrap()
    }

    const fn failed(reason: Failure) -> State {
        State::Failed { reason }
    }

    #[test]
    fn a_settled_outcome_wins_over_every_later_record() {
        let pull = State::Pull {
            number: 7,
            head_sha: "abc".into(),
        };
        for outcome in [pull, failed(Failure::StartCommitUnavailable)] {
            let work = work(Some(outcome.clone()), true);
            assert_eq!(
                State::from_records(HandedWorkRecords {
                    task: None,
                    leased: true,
                    ..records(&work)
                }),
                outcome
            );
        }
    }

    #[test]
    fn only_work_that_never_started_waits() {
        for (started, leased, task, expected) in [
            (false, false, TaskStatus::Ready, State::Waiting),
            (false, true, TaskStatus::Ready, State::Running),
            (true, true, TaskStatus::InProgress, State::Running),
            (
                true,
                false,
                TaskStatus::Ready,
                failed(Failure::RunInterrupted),
            ),
            (false, false, TaskStatus::Done, failed(Failure::TaskClosed)),
            (
                true,
                true,
                TaskStatus::Cancelled,
                failed(Failure::TaskClosed),
            ),
        ] {
            let work = work(None, started);
            assert_eq!(
                State::from_records(HandedWorkRecords {
                    task: Some(task),
                    leased,
                    ..records(&work)
                }),
                expected,
                "{started} {leased} {task:?}"
            );
        }
    }

    #[test]
    fn a_session_tells_why_the_run_ended() {
        for (state, refresh_outcome, started, leased, expected) in [
            // 시작하기 전에 놓은 slot 이다. 다시 배정한다.
            ("assigned", "", false, false, State::Waiting),
            ("cleaned", "", false, false, State::Waiting),
            ("running", "", true, true, State::Running),
            (
                "failed",
                "refresh error",
                true,
                true,
                failed(Failure::RunFailed),
            ),
            (
                "failed",
                ParallelModeAgentSessionDetailSnapshot::OWNER_EXITED_DURING_TURN,
                true,
                false,
                failed(Failure::RunInterrupted),
            ),
            ("cleaned", "", true, false, failed(Failure::NoPullRequest)),
        ] {
            let work = work(None, started);
            let session = session(state, refresh_outcome);
            assert_eq!(
                State::from_records(HandedWorkRecords {
                    leased,
                    session: Some(&session),
                    ..records(&work)
                }),
                expected,
                "{state} {refresh_outcome}"
            );
        }
    }

    #[test]
    fn a_delivery_without_a_pull_request_runs_until_it_cannot_continue() {
        for (state, waits, expected) in [
            (Queue::Queued, false, State::Running),
            (Queue::Pushing, false, State::Running),
            (Queue::Blocked, true, State::Running),
            (Queue::Blocked, false, failed(Failure::DeliveryBlocked)),
            (Queue::Failed, false, failed(Failure::DeliveryBlocked)),
            (Queue::Done, false, failed(Failure::NoPullRequest)),
        ] {
            let work = work(None, true);
            assert_eq!(
                State::from_records(HandedWorkRecords {
                    leased: true,
                    delivery: Some(HandedWorkDelivery { state, waits }),
                    ..records(&work)
                }),
                expected,
                "{state:?} {waits}"
            );
        }
    }
}
