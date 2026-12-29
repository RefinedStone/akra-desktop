use super::*;
use crate::domain::akra_work::attempt::{AttemptState, Candidate, Role};
use crate::domain::akra_work::pull_facts::{PullAssignment, PullAssignments, PullState};
use crate::domain::akra_work::pull_test_support::Fixture;
use crate::domain::akra_work::{ChunkState, WorkStage};

fn decide(fixture: &Fixture, evidence: Option<&PullProvenance>) -> PullLinkDecision {
    decide_pull_link(&fixture.context(), evidence, LinkQuestionState::NotAsked)
}

#[test]
fn direct_reply_and_explicit_person_link_only_the_exact_pull() {
    let f = Fixture::new();
    for (proof, by) in [(f.reply(), LinkedBy::Reply), (f.person(), LinkedBy::Person)] {
        assert_eq!(
            decide(&f, Some(&proof)),
            PullLinkDecision::Linked(LinkedPull {
                pull: f.pull.pull.clone(),
                linked_by: by
            })
        );
    }
}

#[test]
fn only_the_exact_branch_that_the_throw_asked_for_is_evidence() {
    use PullLinkRejection as R;
    let asked = work_branch("attempt-a");
    assert_ne!(asked, work_branch("attempt-b"));
    let mut f = Fixture::new();
    let proof = f.branch(&asked);
    assert_eq!(
        decide(&f, Some(&proof)),
        PullLinkDecision::Linked(LinkedPull {
            pull: f.pull.pull.clone(),
            linked_by: LinkedBy::Branch
        })
    );
    for other in [
        work_branch("attempt-b"),
        asked.to_uppercase(),
        format!("{asked}-2"),
        format!("refs/heads/{asked}"),
        String::new(),
    ] {
        let proof = f.branch(&other);
        assert_eq!(
            decide(&f, Some(&proof)),
            PullLinkDecision::Rejected(R::BranchNotAsked),
            "{other}"
        );
    }
    f.pull.head_repository_id = Some("fork-node".into());
    assert_eq!(
        decide(&f, Some(&proof)),
        PullLinkDecision::Rejected(R::Context(PullContextRejection::ForkNotSupported))
    );
    // A throw from before the rule did not name a branch.
    let mut old = Fixture::new();
    let proof = old.branch(&asked);
    old.attempt.throw.as_mut().unwrap().messages[0].text = "build".into();
    assert_eq!(
        decide(&old, Some(&proof)),
        PullLinkDecision::Rejected(R::BranchNotAsked)
    );
    // Codex attempts have no throw.
    old.attempt.engine = Engine::Codex;
    old.attempt.throw = None;
    assert_eq!(
        decide(&old, Some(&proof)),
        PullLinkDecision::Rejected(R::BranchNotAsked)
    );
}

#[test]
fn singleton_candidate_stays_unlinked_and_asks_only_once() {
    let mut f = Fixture::new();
    f.attempt.candidates.push(Candidate {
        pull: f.pull.pull.clone(),
        base_branch: "dev".into(),
        from_fork: false,
        opened_at: 2_000,
        seen_at: 2_100,
    });
    for (history, next) in [
        (LinkQuestionState::NotAsked, CandidateNext::AskOnce),
        (LinkQuestionState::Asked, CandidateNext::AwaitEvidence),
    ] {
        assert_eq!(
            decide_pull_link(&f.context(), None, history),
            PullLinkDecision::Candidate {
                reason: CandidateReason::MissingProvenance,
                next
            }
        );
        assert!(f.attempt.linked.is_none());
        assert!(f.work.chunks[0].pull.is_none());
    }
    assert_eq!(
        decide_pull_link(&f.context(), None, LinkQuestionState::Unknown),
        PullLinkDecision::Rejected(PullLinkRejection::QuestionHistoryUnknown)
    );
}

#[test]
fn delivery_receipt_is_only_for_the_current_codex_attempt() {
    let mut f = Fixture::new();
    let proof = PullProvenance::Delivery {
        pull: f.pull.pull.clone(),
        attempt_id: f.attempt.id.clone(),
        revision: f.attempt.revision,
    };
    assert_eq!(
        decide(&f, Some(&proof)),
        PullLinkDecision::Rejected(PullLinkRejection::DeliveryNotFromCodex)
    );
    f.attempt.engine = Engine::Codex;
    f.attempt.throw = None;
    assert_eq!(
        decide(&f, Some(&proof)),
        PullLinkDecision::Linked(LinkedPull {
            pull: f.pull.pull.clone(),
            linked_by: LinkedBy::Delivery
        })
    );
    assert_eq!(
        decide(&f, Some(&f.reply())),
        PullLinkDecision::Rejected(PullLinkRejection::ReplyNotFromDotAttempt)
    );
}

#[test]
fn context_rejections_are_typed_and_fail_closed() {
    use PullContextRejection as R;
    type Case = (fn(&mut Fixture), R);
    let cases: &[Case] = &[
        (|f| f.pull.pull.repository_id.clear(), R::InvalidIdentity),
        (|f| f.pull.pull.number = 0, R::InvalidIdentity),
        (|f| f.pull.pull.head_sha.clear(), R::InvalidIdentity),
        (|f| f.work.stage = WorkStage::Stopped, R::WorkNotActive),
        (|f| f.attempt.work_id = "other-work".into(), R::WrongWork),
        (|f| f.attempt.role = Role::Research, R::NotBuildAttempt),
        (|f| f.attempt.engine = Engine::Claude, R::UnsupportedEngine),
        (|f| f.attempt.state = AttemptState::Moved, R::AttemptClosed),
        (|f| f.attempt.chunk_id = None, R::ChunkUnknown),
        (
            |f| f.work.chunks[0].state = ChunkState::Dropped,
            R::ChunkNotActive,
        ),
        (
            |f| f.work.chunks[0].attempt_id = None,
            R::CurrentAttemptUnknown,
        ),
        (
            |f| f.work.chunks[0].attempt_id = Some("new-attempt".into()),
            R::NotCurrentAttempt,
        ),
        (|f| f.work.chunks[0].revision += 1, R::RevisionChanged),
        (|f| f.work.repository = None, R::RepositoryUnknown),
        (
            |f| f.pull.pull.repository_id = "other-repo".into(),
            R::RepositoryMismatch,
        ),
        (|f| f.pull.base_branch = None, R::BaseUnknown),
        (
            |f| f.pull.base_branch = Some("main".into()),
            R::BaseMismatch,
        ),
        (|f| f.pull.opened_at = None, R::OpenedAtUnknown),
        (|f| f.pull.opened_at = Some(999), R::OpenedBeforeAttempt),
        (
            |f| f.pull.head_repository_id = None,
            R::HeadRepositoryUnknown,
        ),
        (
            |f| f.pull.head_repository_id = Some("fork".into()),
            R::ForkNotSupported,
        ),
        (|f| f.pull.state = PullState::Unknown, R::PullStateUnknown),
        (|f| f.pull.state = PullState::Closed, R::PullNotOpen),
        (
            |f| {
                f.assignments.push(PullAssignment {
                    pull: f.pull.pull.clone(),
                    attempt_id: String::new(),
                })
            },
            R::InvalidAssignment,
        ),
        (
            |f| {
                f.assignments.push(PullAssignment {
                    pull: f.pull.pull.clone(),
                    attempt_id: "other".into(),
                })
            },
            R::LinkedToOtherAttempt,
        ),
        (
            |f| {
                let mut pull = f.pull.pull.clone();
                pull.number += 1;
                f.attempt.linked = Some(LinkedPull {
                    pull,
                    linked_by: LinkedBy::Person,
                });
            },
            R::AttemptAlreadyLinked,
        ),
    ];
    for (mutate, expected) in cases {
        let mut f = Fixture::new();
        mutate(&mut f);
        assert_eq!(
            decide(&f, Some(&f.person())),
            PullLinkDecision::Rejected(PullLinkRejection::Context(*expected)),
            "{expected:?}"
        );
    }
    let f = Fixture::new();
    let mut context = f.context();
    context.assignments = PullAssignments::Unknown;
    assert_eq!(
        decide_pull_link(&context, Some(&f.person()), LinkQuestionState::NotAsked),
        PullLinkDecision::Rejected(PullLinkRejection::Context(R::AssignmentsUnknown))
    );
}

#[test]
fn missing_or_wrong_reply_metadata_is_not_provenance() {
    use PullLinkRejection as R;
    type Case = (fn(&mut Fixture, &mut PullProvenance), R);
    let cases: &[Case] = &[
        (
            |_, p| {
                if let PullProvenance::Reply { pull, .. } = p {
                    pull.number += 1;
                }
            },
            R::ProvenancePullMismatch,
        ),
        (
            |_, p| {
                if let PullProvenance::Reply { dot_id, .. } = p {
                    *dot_id = "other".into();
                }
            },
            R::ReplySourceMismatch,
        ),
        (
            |_, p| {
                if let PullProvenance::Reply { room_id, .. } = p {
                    room_id.clear();
                }
            },
            R::ReplySourceMismatch,
        ),
        (
            |_, p| {
                if let PullProvenance::Reply { reply_to, .. } = p {
                    *reply_to = "other-message".into();
                }
            },
            R::ReplyNotToThisThrow,
        ),
        (
            |_, p| {
                if let PullProvenance::Reply { replied_at, .. } = p {
                    *replied_at = 1_000;
                }
            },
            R::ReplyPredatesMessage,
        ),
        (
            |f, _| f.attempt.throw = None,
            R::Context(PullContextRejection::ThrowUnknown),
        ),
        (
            |f, _| f.attempt.throw.as_mut().unwrap().messages[0].sent = None,
            R::Context(PullContextRejection::ThrowTimeUnknown),
        ),
        (
            |f, _| f.attempt.throw.as_mut().unwrap().messages[0].kind = MessageKind::Stop,
            R::Context(PullContextRejection::ThrowTimeUnknown),
        ),
    ];
    for (mutate, expected) in cases {
        let mut f = Fixture::new();
        let mut proof = f.reply();
        mutate(&mut f, &mut proof);
        assert_eq!(
            decide(&f, Some(&proof)),
            PullLinkDecision::Rejected(*expected),
            "{expected:?}"
        );
    }
}

#[test]
fn person_confirmation_cannot_be_replayed_for_another_attempt_or_revision() {
    let f = Fixture::new();
    for (attempt_id, revision, reason) in [
        (
            "old-attempt",
            3,
            PullLinkRejection::ConfirmationAttemptMismatch,
        ),
        (
            "attempt-a",
            2,
            PullLinkRejection::ConfirmationRevisionMismatch,
        ),
    ] {
        let proof = PullProvenance::Person {
            pull: f.pull.pull.clone(),
            attempt_id: attempt_id.into(),
            revision,
        };
        assert_eq!(decide(&f, Some(&proof)), PullLinkDecision::Rejected(reason));
    }
}

#[test]
fn concurrent_throws_in_same_room_cannot_swap_their_reply_provenance() {
    let a = Fixture::new();
    let mut b = Fixture::new();
    b.attempt.id = "attempt-b".into();
    b.work.chunks[0].attempt_id = Some("attempt-b".into());
    b.attempt.throw.as_mut().unwrap().messages[0]
        .sent
        .as_mut()
        .unwrap()
        .message_id = "message-b".into();
    b.pull.pull.number = 43;
    let mut proof_for_a_pull_in_b = a.reply();
    if let PullProvenance::Reply { pull, .. } = &mut proof_for_a_pull_in_b {
        *pull = b.pull.pull.clone();
    }
    assert_eq!(
        decide(&b, Some(&proof_for_a_pull_in_b)),
        PullLinkDecision::Rejected(PullLinkRejection::ReplyNotToThisThrow)
    );
    assert_eq!(
        decide(&a, Some(&b.person())),
        PullLinkDecision::Rejected(PullLinkRejection::ProvenancePullMismatch)
    );
}

#[test]
fn old_attempts_and_old_pull_creation_cannot_gain_authority_from_new_proof() {
    for state in [
        AttemptState::Moved,
        AttemptState::Dropped,
        AttemptState::Failed,
    ] {
        let mut f = Fixture::new();
        f.attempt.state = state;
        assert_eq!(
            decide(&f, Some(&f.person())),
            PullLinkDecision::Rejected(PullLinkRejection::Context(
                PullContextRejection::AttemptClosed
            ))
        );
    }
    let mut f = Fixture::new();
    f.pull.opened_at = Some(f.attempt.started_at - 1);
    assert_eq!(
        decide(&f, Some(&f.reply())),
        PullLinkDecision::Rejected(PullLinkRejection::Context(
            PullContextRejection::OpenedBeforeAttempt
        ))
    );
}

#[test]
fn uniqueness_is_by_repository_and_number_not_moving_head_or_active_attempts_only() {
    let mut f = Fixture::new();
    let mut earlier = f.pull.pull.clone();
    earlier.head_sha = "earlier-head".into();
    f.assignments.push(PullAssignment {
        pull: earlier,
        attempt_id: "closed-attempt".into(),
    });
    assert_eq!(
        decide(&f, Some(&f.person())),
        PullLinkDecision::Rejected(PullLinkRejection::Context(
            PullContextRejection::LinkedToOtherAttempt
        ))
    );
}

#[test]
fn unrelated_plan_revision_and_other_repository_pull_number_do_not_block_linking() {
    let mut f = Fixture::new();
    f.work.revision += 1;
    let mut other = f.pull.pull.clone();
    other.repository_id = "another-repo".into();
    f.assignments.push(PullAssignment {
        pull: other,
        attempt_id: "other-attempt".into(),
    });
    assert!(matches!(
        decide(&f, Some(&f.person())),
        PullLinkDecision::Linked(_)
    ));
}

#[test]
fn pr_opened_while_first_dot_send_was_pending_is_not_this_throw_result() {
    let mut f = Fixture::new();
    f.attempt.throw.as_mut().unwrap().messages[0]
        .sent
        .as_mut()
        .unwrap()
        .at = 2_001;
    assert_eq!(
        decide(&f, Some(&f.person())),
        PullLinkDecision::Rejected(PullLinkRejection::Context(
            PullContextRejection::OpenedBeforeAttempt
        ))
    );
    f.pull.opened_at = Some(2_001);
    assert!(matches!(
        decide(&f, Some(&f.person())),
        PullLinkDecision::Linked(_)
    ));
}

#[test]
fn pending_or_ambiguous_first_send_cannot_be_replaced_by_a_later_nudge() {
    let mut f = Fixture::new();
    let mut nudge = f.attempt.throw.as_ref().unwrap().messages[0].clone();
    nudge.kind = MessageKind::Nudge;
    f.attempt.throw.as_mut().unwrap().messages[0].sent = None;
    f.attempt.throw.as_mut().unwrap().messages.push(nudge);
    assert_eq!(
        decide(&f, Some(&f.person())),
        PullLinkDecision::Rejected(PullLinkRejection::Context(
            PullContextRejection::ThrowTimeUnknown
        ))
    );
    let mut f = Fixture::new();
    let duplicate = f.attempt.throw.as_ref().unwrap().messages[0].clone();
    f.attempt.throw.as_mut().unwrap().messages.push(duplicate);
    assert_eq!(
        decide(&f, Some(&f.person())),
        PullLinkDecision::Rejected(PullLinkRejection::Context(
            PullContextRejection::ThrowTimeUnknown
        ))
    );
}

#[test]
fn reply_to_stop_cannot_link_even_when_first_send_is_known() {
    let mut f = Fixture::new();
    let mut stop = f.attempt.throw.as_ref().unwrap().messages[0].clone();
    stop.kind = MessageKind::Stop;
    stop.sent.as_mut().unwrap().message_id = "stop-message".into();
    f.attempt.throw.as_mut().unwrap().messages.push(stop);
    let mut proof = f.reply();
    if let PullProvenance::Reply { reply_to, .. } = &mut proof {
        *reply_to = "stop-message".into();
    }
    assert_eq!(
        decide(&f, Some(&proof)),
        PullLinkDecision::Rejected(PullLinkRejection::ReplyNotToThisThrow)
    );
}

#[test]
fn replies_to_sent_nudge_and_fix_link_after_the_confirmed_first_send() {
    for kind in [MessageKind::Nudge, MessageKind::Fix] {
        let mut f = Fixture::new();
        let mut follow_up = f.attempt.throw.as_ref().unwrap().messages[0].clone();
        follow_up.kind = kind;
        follow_up.request_id = "follow-up-request".into();
        let sent = follow_up.sent.as_mut().unwrap();
        sent.message_id = "follow-up-message".into();
        sent.at = 2_050;
        f.attempt.throw.as_mut().unwrap().messages.push(follow_up);
        let mut proof = f.reply();
        if let PullProvenance::Reply { reply_to, .. } = &mut proof {
            *reply_to = "follow-up-message".into();
        }
        assert_eq!(
            decide(&f, Some(&proof)),
            PullLinkDecision::Linked(LinkedPull {
                pull: f.pull.pull.clone(),
                linked_by: LinkedBy::Reply,
            }),
            "{kind:?}"
        );
        // Keep the same reply and confirmed First; only this follow-up loses its send receipt.
        f.attempt.throw.as_mut().unwrap().messages[1].sent = None;
        assert_eq!(
            decide(&f, Some(&proof)),
            PullLinkDecision::Rejected(PullLinkRejection::ReplyNotToThisThrow),
            "unsent {kind:?}"
        );
    }
}

#[test]
fn pc_clock_two_minutes_ahead_does_not_reject_service_timestamps() {
    let mut f = Fixture::new();
    f.attempt.started_at += 120_000;
    for proof in [f.reply(), f.person()] {
        assert!(matches!(
            decide(&f, Some(&proof)),
            PullLinkDecision::Linked(_)
        ));
    }
    let mut proof = f.reply();
    if let PullProvenance::Reply { replied_at, .. } = &mut proof {
        *replied_at = 1_000;
    }
    assert_eq!(
        decide(&f, Some(&proof)),
        PullLinkDecision::Rejected(PullLinkRejection::ReplyPredatesMessage)
    );
}

#[test]
fn legacy_local_send_timestamp_is_not_a_provider_opening_bound() {
    let mut f = Fixture::new();
    f.attempt.throw.as_mut().unwrap().messages[0]
        .sent
        .as_mut()
        .unwrap()
        .service_time = false;
    for proof in [f.reply(), f.person()] {
        assert_eq!(
            decide(&f, Some(&proof)),
            PullLinkDecision::Rejected(PullLinkRejection::Context(
                PullContextRejection::ThrowTimeUnknown
            ))
        );
    }
}
