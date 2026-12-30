use crate::adapter::outbound::db::sqlite_work_context_store::SqliteWorkContextStore;
use crate::application::port::inbound::work_context_port::{
    AttachContextRequest, ContextScope, ContextScopeRequest, ContextSelectionRequest,
    WorkContextPort,
};
use crate::application::port::outbound::context_path_evidence_port::{
    ContextPathEvidencePort, ContextWorktree,
};
use crate::application::port::outbound::repository_identity_port::RepositoryIdentityPort;
use crate::application::port::outbound::thread_transcript_port::{
    CompletedTurnEvidence, ThreadTextFragment, ThreadTextPage, ThreadTranscriptPort,
};
use crate::application::port::outbound::work_context_store_port::{
    ResourceVersionCheck, WORK_CONTEXT_SCOPE_PATH, WORK_CONTEXT_SCOPE_THREAD, WorkContextStorePort,
};
use crate::application::service::work_context::*;
use crate::domain::work_context::ContextPreference;
use crate::domain::work_context::path_observation::{
    ContextGitReference, ObservedFileChange, PathEvidenceSource, PathObservationSkip,
};
use anyhow::{Result, bail};
use std::collections::BTreeSet;
use std::path::Path;
use std::sync::Arc;

struct TestIdentity;

impl RepositoryIdentityPort for TestIdentity {
    fn repository_identity(&self, cwd: &str) -> Result<String> {
        Ok(cwd.into())
    }

    fn task_exists(&self, _: &str, _: &str) -> Result<bool> {
        Ok(false)
    }

    fn validate_path(&self, _: &str, path: &str) -> Result<()> {
        anyhow::ensure!(!path.starts_with("linked/"), "fixture link escape");
        Ok(())
    }
}

struct TestEvidence;

impl ContextPathEvidencePort for TestEvidence {
    fn worktree(&self, cwd: &str) -> Result<ContextWorktree> {
        Ok(ContextWorktree {
            root: cwd.into(),
            prefix: String::new(),
        })
    }

    fn validate_path(&self, _: &Path, path: &str) -> Result<()> {
        TestIdentity.validate_path("", path)
    }

    fn revision_changes(
        &self,
        _: &Path,
        reference: &ContextGitReference,
    ) -> Result<(String, Vec<ObservedFileChange>)> {
        match reference {
            ContextGitReference::Commit { repository, sha } if repository == "acme/repo" => {
                Ok((sha.clone(), vec![change("schema/api.json")]))
            }
            ContextGitReference::PullRequest {
                repository,
                number: 3,
            } if repository == "acme/repo" => {
                Ok(("base..head".into(), vec![change("docs/design.md")]))
            }
            _ => bail!("revision cannot be verified"),
        }
    }
}

struct TestTranscript;

fn change(path: &str) -> ObservedFileChange {
    ObservedFileChange {
        path: path.into(),
        move_to: None,
        removed: false,
    }
}

impl ThreadTranscriptPort for TestTranscript {
    fn text_after(&self, _: &str, _: Option<&str>) -> Result<ThreadTextPage> {
        Ok(ThreadTextPage::default())
    }

    fn completed_turn_evidence(&self, _: &str, turn: &str) -> Result<CompletedTurnEvidence> {
        let (text, changes) = match turn {
                "server" => (
                    format!("https://github.com/acme/repo/issues/1 https://github.com/acme/repo/commit/{}",
                        "1".repeat(40)),
                    vec![
                        change("src/api.rs"),
                        ObservedFileChange { move_to: Some("lib/new.rs".into()), ..change("src/old.rs") },
                        ObservedFileChange { removed: true, ..change("src/deleted.rs") },
                        change("linked/outside.rs"),
                        change("../outside.rs"),
                    ],
                ),
                "pr" => (
                    "https://github.com/acme/repo/pull/3 https://github.com/acme/repo/issues/9 https://github.com/other/repo/pull/3".into(),
                    vec![change("unexpected/guess.rs")],
                ),
                _ => bail!("unexpected observation fixture"),
            };
        Ok(CompletedTurnEvidence {
            thread_cwd: "/repo".into(),
            fragments: vec![ThreadTextFragment {
                item_id: String::new(),
                source: "user".into(),
                text,
                said_at: None,
            }],
            changes: changes
                .into_iter()
                .map(|change| ("file-1".into(), change))
                .collect(),
        })
    }
}

#[test]
fn automatic_path_observation_preserves_scope_and_measures_candidate_quality() {
    let directory = crate::test_utils::platform_safe_temp_dir().join(format!(
        "akra-context-observation-{:032x}",
        rand::random::<u128>()
    ));
    let store = Arc::new(SqliteWorkContextStore::at(directory.join("ledger.sqlite")));
    let service = WorkContextService::new(Arc::new(TestTranscript), store.clone())
        .with_repository_identity(Arc::new(TestIdentity))
        .with_path_evidence(Arc::new(TestEvidence));
    let url = |n| format!("https://github.com/acme/repo/issues/{n}");
    let manual = |path: &str, n| {
        service
            .attach_scope_resource(&AttachContextRequest {
                scope: ContextScopeRequest {
                    cwd: "/repo".into(),
                    scope: ContextScope::Path { path: path.into() },
                },
                url: url(n),
                source: "user".into(),
            })
            .unwrap()
    };
    manual("src", 7);
    manual("src/old.rs", 5);
    service
        .set_repository_preference("/repo", &url(2), ContextPreference::Pin)
        .unwrap();
    service
        .set_repository_preference("/repo", &url(9), ContextPreference::Exclude)
        .unwrap();
    let document = attached_resource(&url(1), &service.recognizers).unwrap();
    store
        .link_resources(
            WORK_CONTEXT_SCOPE_THREAD,
            "thread",
            "user",
            std::slice::from_ref(&document),
        )
        .unwrap();
    store
        .record_resource_version(
            &document,
            &ResourceVersionCheck {
                version: "observed-v1".into(),
                checked_at: "2026-12-11T00:00:00Z".into(),
            },
        )
        .unwrap();
    let metrics = || {
        let entries = service
            .select_resources(&ContextSelectionRequest {
                cwd: "/repo".into(),
                task_id: None,
                paths: vec!["src/api.rs".into()],
            })
            .unwrap();
        let active: BTreeSet<_> = entries
            .iter()
            .filter(|entry| entry.selected)
            .map(|entry| entry.resource.key.as_str())
            .collect();
        let required = ["acme/repo#1", "acme/repo#2"];
        let missing = required
            .iter()
            .filter(|key| !active.contains(**key))
            .count();
        let irrelevant = active.iter().filter(|key| !required.contains(key)).count();
        let stale = entries
            .iter()
            .filter(|entry| {
                entry.selected
                    && entry.resource.key == "acme/repo#1"
                    && entry.resource.current_version.as_deref() != Some("provider-v2")
            })
            .count();
        (missing, irrelevant, stale)
    };
    let manual_only = metrics();
    service
        .observe_completed_turn("/repo", "thread", "server")
        .unwrap();
    service
        .observe_completed_turn("/repo", "thread", "pr")
        .unwrap();
    let report = service
        .path_observation("/repo", "thread", "server")
        .unwrap()
        .unwrap();
    service
        .observe_completed_turn("/repo", "thread", "server")
        .unwrap();
    assert_eq!(
        service
            .path_observation("/repo", "thread", "server")
            .unwrap(),
        Some(report.clone())
    );
    assert_eq!(report.links.len(), 3);
    assert!(
        report
            .links
            .iter()
            .all(|entry| entry.document_version.as_deref() == Some("observed-v1"))
    );
    assert!(
        report
            .links
            .iter()
            .any(|link| link.source == PathEvidenceSource::FileChange
                && link.previous_path.as_deref() == Some("src/old.rs")
                && link.scope_path == "lib")
    );
    assert!(
        report
            .links
            .iter()
            .any(|link| link.source == PathEvidenceSource::Commit
                && link.scope_path == "schema/api.json")
    );
    assert_eq!(
        report.skipped,
        [
            PathObservationSkip::InvalidPath,
            PathObservationSkip::RemovedPath
        ]
    );
    assert_eq!(
        store
            .links(
                WORK_CONTEXT_SCOPE_PATH,
                &repository_scope_id("/repo", "src/old.rs")
            )
            .unwrap()
            .len(),
        1
    );
    let pr = service
        .path_observation("/repo", "thread", "pr")
        .unwrap()
        .unwrap();
    assert_eq!(pr.links.len(), 1);
    assert_eq!(pr.links[0].key, "acme/repo#3");
    assert_eq!(pr.links[0].observed_version, "base..head");
    assert!(
        pr.skipped
            .contains(&PathObservationSkip::AmbiguousDocuments)
    );
    assert!(
        pr.skipped
            .contains(&PathObservationSkip::UnverifiedRevision)
    );
    assert!(
        service
            .path_observation("/other", "thread", "pr")
            .unwrap()
            .is_none()
    );
    let auto = metrics();
    assert_eq!(manual_only, (1, 1, 0));
    assert_eq!(auto, (0, 1, 1));
    println!(
        "context path evaluation: missing/irrelevant/stale manual={manual_only:?} automatic={auto:?}"
    );
    drop(service);
    drop(store);
    std::fs::remove_dir_all(directory).unwrap();
}
