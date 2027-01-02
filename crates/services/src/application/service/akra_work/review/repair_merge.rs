//! Select the outbound capability before any repair integration is sent.
use crate::application::port::outbound::{
    akra_work_store_port::{
        AkraWorkStoreError, AkraWorkStorePort, WatchMergeRefusal, WatchMergeRefusalReason,
        WatchRecord,
    },
    github_pr_validation_port::GithubPrValidationError,
    github_pull_request_port::{
        GithubExactRepairMergeRequest, GithubPullRequestMergeOutcome as Outcome,
        GithubPullRequestMergeRequest, GithubPullRequestPort,
    },
};
use crate::domain::akra_work::{
    Work, WorkStage,
    attempt::{Attempt, Role},
    engine::Engine,
    pull_merge::MergePermit,
    watch::RepairState,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Route {
    Ordinary,
    ExactRepair,
    Denied,
}

pub(super) fn route(
    ledger: &dyn AkraWorkStorePort,
    work: &Work,
    builder: &Attempt,
    permit: &MergePermit,
) -> Route {
    let row = match ledger.many() {
        Some(store) => match store.watch_for_work(&work.id) {
            Ok(row) => row,
            Err(_) => return Route::Denied,
        },
        None => None,
    };
    classify(work, builder, permit, row.as_slice())
}

pub(super) fn recorded_refusal(
    ledger: &dyn AkraWorkStorePort,
    work: &Work,
    builder: &Attempt,
) -> Option<Outcome> {
    let request_id = builder.chunk_id.as_ref()?;
    let row = ledger.many()?.watch_for_work(&work.id).ok()??;
    let refusal = row.merge_refusal.as_ref()?;
    if row.follow_up.as_ref() != Some(request_id) || &refusal.request_id != request_id {
        return None;
    }
    // A changed head or mismatched legacy identity cannot resurrect an
    // automatic merge of this same request. A distinct request ignores it.
    let exact = row.adoption_version == refusal.adoption_version
        && refusal.builder_attempt_id == builder.id
        && builder.linked.as_ref().map(|linked| &linked.pull) == Some(&refusal.pull);
    Some(
        if exact && refusal.reason == WatchMergeRefusalReason::Unsupported {
            Outcome::AtomicBaseUnsupported
        } else {
            Outcome::BlockedByRules
        },
    )
}

pub(super) fn persist_refusal(
    ledger: &dyn AkraWorkStorePort,
    work: &Work,
    builder: &Attempt,
    review: &Attempt,
    permit: &MergePermit,
    reason: WatchMergeRefusalReason,
) -> anyhow::Result<bool> {
    let Some(store) = ledger.many() else {
        return Ok(false);
    };
    // Recheck the current identity with both Work and watch versions. If
    // either has been replaced, the already-reserved review remains Looking.
    for _ in 0..3 {
        let Some(latest) = ledger.work(&work.id)? else {
            return Ok(false);
        };
        if latest.stage != WorkStage::Doing
            || latest.project_id != work.project_id
            || latest.repository != work.repository
            || latest.goal != work.goal
            || latest.check != work.check
            || latest.revision != work.revision
            || latest.decisions != work.decisions
        {
            return Ok(false);
        }
        let Some(mut row) = store.watch_for_work(&work.id)? else {
            return Ok(false);
        };
        if classify(&latest, builder, permit, std::slice::from_ref(&row)) != Route::ExactRepair
            || !ledger
                .attempts(Some(&work.id))?
                .iter()
                .any(|attempt| attempt == review)
        {
            return Ok(false);
        }
        let expected = row.version;
        let Some(next) = expected.checked_add(1) else {
            return Ok(false);
        };
        row.version = next;
        row.merge_refusal = Some(WatchMergeRefusal {
            request_id: builder.chunk_id.clone().expect("classified repair"),
            adoption_version: row.adoption_version,
            builder_attempt_id: builder.id.clone(),
            review_attempt_id: review.id.clone(),
            pull: permit.pull.clone(),
            base_sha: permit.base_sha.clone(),
            reason,
        });
        match store.set_watch(&latest, expected, Some(&row), false) {
            Ok(()) => return Ok(true),
            Err(AkraWorkStoreError::Stale) => continue,
            Err(error) => return Err(error.into()),
        }
    }
    Ok(false)
}

fn classify(work: &Work, builder: &Attempt, permit: &MergePermit, rows: &[WatchRecord]) -> Route {
    let Some(id) = builder.chunk_id.as_ref() else {
        return Route::Denied;
    };
    // A reserved ID remains a repair marker after watch removal (legacy IDs
    // included). A persisted follow-up is also a marker, even if malformed.
    let marked = id.contains("/watch/")
        || work.chunks.iter().any(|chunk| {
            chunk.id.contains("/watch/") && chunk.attempt_id.as_ref() == Some(&builder.id)
        });
    let mut rows = rows.iter().filter(|row| row.work_id == work.id);
    let recorded = rows.clone().any(|row| {
        row.follow_up.as_ref() == Some(id)
            || row
                .watch
                .problem()
                .and_then(|p| p.repair.as_ref())
                .is_some_and(|r| &r.request_id == id)
            || row
                .watch
                .history()
                .iter()
                .any(|p| p.repair.as_ref().is_some_and(|r| &r.request_id == id))
    });
    if !marked && !recorded {
        return Route::Ordinary;
    }
    let Some(row) = rows.next() else {
        return Route::Denied;
    };
    let mut chunks = work.chunks.iter().filter(|chunk| &chunk.id == id);
    let Some(chunk) = chunks.next() else {
        return Route::Denied;
    };
    let target = row.watch.target();
    if !id.contains("/watch/")
        || rows.next().is_some()
        || chunks.next().is_some()
        || row.ci.is_some()
        || row.failed
        || row.follow_up.as_ref() != Some(id)
        || row
            .merge_refusal
            .as_ref()
            .is_some_and(|refusal| &refusal.request_id == id)
        || row.watch.check().method_version != "json-pointer-v1"
        || target.goal_id != work.id
        || work.project_id.as_ref() != Some(&target.project)
        || target.revision != work.revision
        || target.repository_id.0 != permit.pull.repository_id
        || target.branch.0 != permit.base_branch
        || target.branch.0 != "dev"
        || row.last_commit != permit.base_sha
        || chunk.attempt_id.as_ref() != Some(&builder.id)
        || chunk.revision != work.revision
        || chunk.pull.as_ref() != Some(&permit.pull)
        || builder.work_id != work.id
        || builder.revision != work.revision
        || builder.role != Role::Build
        || builder.engine != Engine::Dot
        || builder.linked.as_ref().map(|link| &link.pull) != Some(&permit.pull)
        || !row
            .watch
            .problem()
            .and_then(|p| p.repair.as_ref())
            .is_some_and(|repair| {
                repair.request_id == *id
                    && repair.state == RepairState::Reserved
                    && repair.basis.head.as_deref() == Some(permit.base_sha.as_str())
                    && builder
                        .throw
                        .as_ref()
                        .is_some_and(|sent| sent.dot_id == repair.builder)
            })
    {
        return Route::Denied;
    }
    // This classifies only. Existing within_scope/live authorization still
    // decides if the repair may be sent at the final boundary.
    Route::ExactRepair
}

pub(super) fn dispatch(
    github: &dyn GithubPullRequestPort,
    route: Route,
    request: &GithubPullRequestMergeRequest,
    allowed: &dyn Fn() -> bool,
) -> Result<Outcome, GithubPrValidationError> {
    match route {
        Route::Ordinary => github.merge_if(request, allowed),
        Route::Denied => Ok(Outcome::BlockedByRules),
        Route::ExactRepair => {
            let Some((repository_id, base_sha)) = request.expected_base.as_ref() else {
                return Ok(Outcome::BlockedByRules);
            };
            github.merge_exact_repair_if(
                &GithubExactRepairMergeRequest {
                    target: request.target.clone(),
                    repository_id: repository_id.clone(),
                    base_branch: request.expected_base_branch.clone(),
                    base_sha: base_sha.clone(),
                    head_sha: request.expected_head_sha.clone(),
                    method: request.method,
                },
                allowed,
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::application::port::outbound::github_pull_request_port::{
        GithubMergeMethod, GithubPullRequestListing, GithubPullRequestObservation,
    };
    use crate::domain::github_review::{GithubCommitSha, GithubPullRequestTarget};
    use chrono::{DateTime, Utc};
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn request() -> GithubPullRequestMergeRequest {
        GithubPullRequestMergeRequest {
            target: GithubPullRequestTarget::new("example/sample", 1),
            expected_base_branch: "dev".into(),
            expected_base: Some(("repo-node".into(), GithubCommitSha::new("a".repeat(40)))),
            expected_head_sha: GithubCommitSha::new("b".repeat(40)),
            method: GithubMergeMethod::Rebase,
        }
    }

    // A head-only provider can integrate even if the branch moves between
    // the last base read and the actual write. That provider is unsuitable.
    #[derive(Default)]
    struct HeadOnly {
        generic_sends: AtomicUsize,
    }

    impl GithubPullRequestPort for HeadOnly {
        fn find_opened_since(
            &self,
            _: &str,
            _: DateTime<Utc>,
        ) -> Result<GithubPullRequestListing, GithubPrValidationError> {
            unreachable!()
        }
        fn read(
            &self,
            _: &GithubPullRequestTarget,
        ) -> Result<GithubPullRequestObservation, GithubPrValidationError> {
            unreachable!()
        }
        fn merge(
            &self,
            _: &GithubPullRequestMergeRequest,
        ) -> Result<Outcome, GithubPrValidationError> {
            self.generic_sends.fetch_add(1, Ordering::Relaxed);
            // A head-only merge still succeeds on a different base tip.
            Ok(Outcome::Merged {
                merge_sha: GithubCommitSha::new("c".repeat(40)),
            })
        }
    }

    #[test]
    fn ordinary_merge_and_denied_repair_do_not_share_a_fallback() {
        let github = HeadOnly::default();
        assert_eq!(
            dispatch(&github, Route::Denied, &request(), &|| true).unwrap(),
            Outcome::BlockedByRules
        );
        assert_eq!(github.generic_sends.load(Ordering::Relaxed), 0);
        assert_eq!(
            dispatch(&github, Route::Ordinary, &request(), &|| true).unwrap(),
            Outcome::Merged {
                merge_sha: GithubCommitSha::new("c".repeat(40))
            }
        );
        assert_eq!(github.generic_sends.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn missing_row_remains_a_denied_legacy_repair_not_an_ordinary_pull() {
        use crate::domain::akra_work::{
            Budget, WorkStage,
            attempt::{AttemptState, PullRef},
        };
        let mut builder = Attempt {
            id: "builder".into(),
            work_id: "work".into(),
            chunk_id: Some("work/watch/2-3".into()),
            role: Role::Build,
            engine: Engine::Dot,
            model: None,
            revision: 1,
            started_at: 1,
            state: AttemptState::Passed,
            throw: None,
            candidates: vec![],
            linked: None,
            findings: vec![],
            observation: None,
            granted_projects: None,
        };
        let work = Work {
            id: "work".into(),
            version: 1,
            project: "example".into(),
            project_id: None,
            repository: None,
            goal: "fixture".into(),
            check: None,
            revision: 1,
            stage: WorkStage::Doing,
            decisions: vec![],
            questions: vec![],
            sheet: vec![],
            chunks: vec![],
            budget: Budget {
                sends_left: 1,
                until: 10,
            },
        };
        let permit = MergePermit {
            pull: PullRef {
                repository_id: "repo-node".into(),
                number: 1,
                head_sha: "b".repeat(40),
            },
            base_branch: "dev".into(),
            base_sha: "a".repeat(40),
            verification_sha: "c".repeat(40),
        };
        assert_eq!(classify(&work, &builder, &permit, &[]), Route::Denied);
        builder.chunk_id = Some("work/chunk/3".into());
        assert_eq!(classify(&work, &builder, &permit, &[]), Route::Ordinary);

        // Even a corrupt/malformed non-prefix ID must not make a recorded
        // repair an ordinary PR. An unreserved watch is still ordinary.
        use crate::domain::akra_work::{speech::ProjectKey, watch::*};
        use crate::domain::project_context::SourceKind;
        let project = ProjectKey {
            id: "project".into(),
            generation: 1,
        };
        let base = permit.base_sha.clone();
        let mut row = WatchRecord {
            work_id: work.id.clone(),
            version: 1,
            adoption_version: Some(work.version),
            path: "prefs.json".into(),
            pointer: "/flag".into(),
            expected: serde_json::json!(true),
            watch: Watch::new(
                WatchTarget {
                    project: project.clone(),
                    repository_id: permit.pull.repository_id.clone().into(),
                    branch: "dev".into(),
                    goal_id: work.id.clone(),
                    revision: work.revision,
                },
                AdoptedCheck {
                    id: "prefs.json#/flag".into(),
                    method_version: "json-pointer-v1".into(),
                    passed_commit: base.clone(),
                    passed_evidence: "fixture".into(),
                    passed_at: 1,
                    decision: DecisionVersion {
                        id: work.id.clone(),
                        version: 1,
                    },
                    sources: vec![AdoptedSource {
                        project,
                        kind: SourceKind::File,
                        origin_ref: "prefs.json".into(),
                        origin_version: base.clone(),
                        tracking_ref: "prefs.json".into(),
                    }],
                },
                WatchPolicy::default(),
            )
            .unwrap(),
            last_commit: base,
            checked_at: 1,
            follow_up: None,
            dot: None,
            repairs_left: 0,
            deadline: 10,
            failed: false,
            merge_refusal: None,
            ci: None,
        };
        assert_eq!(
            classify(&work, &builder, &permit, &[row.clone()]),
            Route::Ordinary
        );
        row.follow_up = builder.chunk_id.clone();
        assert_eq!(
            classify(&work, &builder, &permit, &[row.clone()]),
            Route::Denied
        );
        let mut other = row.clone();
        other.follow_up = None;
        assert_eq!(
            classify(&work, &builder, &permit, &[other, row]),
            Route::Denied
        );
    }

    #[derive(Default)]
    struct Atomic {
        ordinary: HeadOnly,
        sends: AtomicUsize,
        current: std::sync::Mutex<Option<GithubExactRepairMergeRequest>>,
        authority: std::sync::atomic::AtomicBool,
        revoke_at_boundary: std::sync::atomic::AtomicBool,
    }
    impl GithubPullRequestPort for Atomic {
        fn find_opened_since(
            &self,
            r: &str,
            since: DateTime<Utc>,
        ) -> Result<GithubPullRequestListing, GithubPrValidationError> {
            self.ordinary.find_opened_since(r, since)
        }
        fn read(
            &self,
            target: &GithubPullRequestTarget,
        ) -> Result<GithubPullRequestObservation, GithubPrValidationError> {
            self.ordinary.read(target)
        }
        fn merge(
            &self,
            request: &GithubPullRequestMergeRequest,
        ) -> Result<Outcome, GithubPrValidationError> {
            self.ordinary.merge(request)
        }
        fn merge_exact_repair_if(
            &self,
            request: &GithubExactRepairMergeRequest,
            allowed: &dyn Fn() -> bool,
        ) -> Result<Outcome, GithubPrValidationError> {
            if self.revoke_at_boundary.swap(false, Ordering::AcqRel) {
                self.authority.store(false, Ordering::Release);
            }
            if !allowed() {
                return Ok(Outcome::BlockedByRules);
            }
            let mut current = self.current.lock().unwrap();
            if current.as_ref() != Some(request) {
                return Ok(Outcome::BlockedByRules);
            }
            self.sends.fetch_add(1, Ordering::Relaxed);
            *current = None;
            Ok(Outcome::Merged {
                merge_sha: GithubCommitSha::new("c".repeat(40)),
            })
        }
    }

    fn exact_request() -> GithubExactRepairMergeRequest {
        let generic = request();
        let (repository_id, base_sha) = generic.expected_base.unwrap();
        GithubExactRepairMergeRequest {
            target: generic.target,
            repository_id,
            base_branch: generic.expected_base_branch,
            base_sha,
            head_sha: generic.expected_head_sha,
            method: generic.method,
        }
    }

    #[test]
    fn exact_provider_compares_the_remote_tip_at_write_and_never_falls_back() {
        let github = Atomic::default();
        for field in 0..5 {
            let mut remote = exact_request();
            match field {
                0 => remote.base_sha = GithubCommitSha::new("d".repeat(40)),
                1 => remote.head_sha = GithubCommitSha::new("d".repeat(40)),
                2 => remote.repository_id = "wrong-node".into(),
                3 => remote.target.number += 1,
                _ => remote.base_branch = "main".into(),
            }
            *github.current.lock().unwrap() = Some(remote);
            assert_eq!(
                dispatch(&github, Route::ExactRepair, &request(), &|| true).unwrap(),
                Outcome::BlockedByRules
            );
        }
        *github.current.lock().unwrap() = Some(exact_request());
        // Move the base after entry, during the final local authority check.
        let advance = || {
            github.current.lock().unwrap().as_mut().unwrap().base_sha =
                GithubCommitSha::new("d".repeat(40));
            true
        };
        assert_eq!(
            dispatch(&github, Route::ExactRepair, &request(), &advance).unwrap(),
            Outcome::BlockedByRules
        );
        *github.current.lock().unwrap() = Some(exact_request());
        assert_eq!(
            dispatch(&github, Route::ExactRepair, &request(), &|| false).unwrap(),
            Outcome::BlockedByRules
        );
        // The provider reaches the actual dispatch callback only after the
        // simulated revoked/locked authority has changed.
        github.authority.store(true, Ordering::Release);
        github.revoke_at_boundary.store(true, Ordering::Release);
        assert_eq!(
            dispatch(&github, Route::ExactRepair, &request(), &|| github
                .authority
                .load(Ordering::Acquire))
            .unwrap(),
            Outcome::BlockedByRules
        );
        assert!(!github.authority.load(Ordering::Acquire));
        assert_eq!(github.sends.load(Ordering::Relaxed), 0);
        assert!(matches!(
            dispatch(&github, Route::ExactRepair, &request(), &|| true).unwrap(),
            Outcome::Merged { .. }
        ));
        assert_eq!(github.sends.load(Ordering::Relaxed), 1);
        assert_eq!(github.ordinary.generic_sends.load(Ordering::Relaxed), 0);
    }
    #[test]
    fn repair_never_uses_head_only_merge_after_base_moves() {
        let github = HeadOnly::default();
        let outcome = dispatch(&github, Route::ExactRepair, &request(), &|| true).unwrap();
        assert_eq!(github.generic_sends.load(Ordering::Relaxed), 0);
        assert_eq!(outcome, Outcome::AtomicBaseUnsupported);
    }
}
