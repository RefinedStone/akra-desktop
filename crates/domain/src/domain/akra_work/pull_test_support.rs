use super::attempt::{
    Attempt, AttemptState, LinkedPull, MessageKind, PullRef, Role, SentMessage, Throw, ThrowMessage,
};
use super::engine::Engine;
use super::pull_facts::{PullAssignment, PullAssignments, PullContext, PullFacts, PullState};
use super::pull_link::{
    LinkQuestionState, PullLinkDecision, PullProvenance, decide_pull_link, work_branch,
};
use super::pull_merge::{
    ApplicableCiCommit, ChangeRisk, GateState, MergeFacts, MergeTargetKind, PullReview,
    RequiredCheck, RequiredCheckStatus, RequiredChecks,
};
use super::{Budget, Chunk, ChunkState, Work, WorkRepository, WorkStage};

pub(super) struct Fixture {
    pub work: Work,
    pub attempt: Attempt,
    pub pull: PullFacts,
    pub assignments: Vec<PullAssignment>,
    pub merge: MergeFacts,
}

impl Fixture {
    pub fn new() -> Self {
        let pull = PullRef {
            repository_id: "repo-node".into(),
            number: 42,
            head_sha: "head-a".into(),
        };
        Self {
            work: Work {
                id: "work-a".into(),
                version: 2,
                project: "Akra".into(),
                project_id: None,
                repository: Some(WorkRepository {
                    id: "repo-node".into(),
                    workspace: "fixture".into(),
                    base_branch: "dev".into(),
                }),
                goal: "deliver".into(),
                check: None,
                revision: 8,
                stage: WorkStage::Doing,
                decisions: vec![],
                questions: vec![],
                sheet: vec![],
                budget: Budget {
                    sends_left: 2,
                    until: 10_000,
                },
                chunks: vec![Chunk {
                    id: "chunk-a".into(),
                    title: "chunk".into(),
                    task: "build".into(),
                    needs: vec![],
                    keeps: vec![],
                    expected_lines: 100,
                    model: None,
                    revision: 3,
                    state: ChunkState::Building,
                    note: None,
                    attempt_id: Some("attempt-a".into()),
                    pull: None,
                }],
            },
            attempt: Attempt {
                id: "attempt-a".into(),
                work_id: "work-a".into(),
                chunk_id: Some("chunk-a".into()),
                role: Role::Build,
                engine: Engine::Dot,
                model: None,
                revision: 3,
                started_at: 1_000,
                state: AttemptState::Looking,
                throw: Some(Throw {
                    dot_id: "dot-a".into(),
                    room_id: "room-a".into(),
                    account: "account-a".into(),
                    messages: vec![ThrowMessage {
                        request_id: "request-a".into(),
                        kind: MessageKind::First,
                        text: "build".into(),
                        not_sent: false,
                        sent: Some(SentMessage {
                            service_time: true,
                            message_id: "message-a".into(),
                            at: 1_001,
                        }),
                    }],
                }),
                candidates: vec![],
                granted_projects: None,
                model_failure: None,
                linked: None,
                observation: None,
                findings: vec![],
            },
            pull: PullFacts {
                pull: pull.clone(),
                base_branch: Some("dev".into()),
                head_repository_id: Some("repo-node".into()),
                opened_at: Some(2_000),
                state: PullState::Open,
            },
            assignments: vec![],
            merge: MergeFacts {
                observed_pull: pull.clone(),
                observed_base_branch: String::from("dev"),
                target_kind: MergeTargetKind::Development,
                review: Some(PullReview {
                    pull: pull.clone(),
                    passed: Some(true),
                }),
                current_base_sha: Some("base-a".into()),
                applicable_ci: ApplicableCiCommit::Head,
                required_checks: Some(RequiredChecks {
                    sha: pull.head_sha,
                    checks: vec![RequiredCheck {
                        name: "Dev Gate".into(),
                        status: RequiredCheckStatus::Passed,
                    }],
                }),
                changes: ChangeRisk::Ordinary,
                repository_rules: GateState::Satisfied,
                permission: GateState::Satisfied,
            },
        }
    }

    pub fn context(&self) -> PullContext<'_> {
        PullContext {
            work: &self.work,
            attempt: &self.attempt,
            pull: &self.pull,
            assignments: PullAssignments::Complete(&self.assignments),
        }
    }

    pub fn reply(&self) -> PullProvenance {
        PullProvenance::Reply {
            pull: self.pull.pull.clone(),
            dot_id: "dot-a".into(),
            room_id: "room-a".into(),
            reply_to: "message-a".into(),
            replied_at: 2_100,
        }
    }

    /// The throw asked for its branch, and GitHub reports `head_branch`.
    pub fn branch(&mut self, head_branch: &str) -> PullProvenance {
        self.attempt.throw.as_mut().unwrap().messages[0].text =
            format!("build on {}", work_branch(&self.attempt.id));
        PullProvenance::Branch {
            pull: self.pull.pull.clone(),
            head_branch: head_branch.into(),
        }
    }

    pub fn person(&self) -> PullProvenance {
        PullProvenance::Person {
            pull: self.pull.pull.clone(),
            attempt_id: self.attempt.id.clone(),
            revision: self.attempt.revision,
        }
    }

    pub fn link(&mut self) -> LinkedPull {
        let PullLinkDecision::Linked(linked) = decide_pull_link(
            &self.context(),
            Some(&self.person()),
            LinkQuestionState::NotAsked,
        ) else {
            panic!("fixture must link")
        };
        self.attempt.linked = Some(linked.clone());
        self.work.chunks[0].pull = Some(linked.pull.clone());
        self.assignments.push(PullAssignment {
            pull: linked.pull.clone(),
            attempt_id: self.attempt.id.clone(),
        });
        linked
    }

    pub fn test_merge(&mut self) {
        self.merge.applicable_ci = ApplicableCiCommit::TestMerge {
            sha: "test-merge-a".into(),
            head_sha: "head-a".into(),
            base_sha: "base-a".into(),
        };
        self.merge.required_checks.as_mut().unwrap().sha = "test-merge-a".into();
    }
}
