use std::path::Path;

use crate::application::port::outbound::context_path_evidence_port::ContextWorktree;
use crate::domain::work_context::path_observation::{
    ContextGitReference, ObservedFileChange, PathAssociation, PathAssociationEvidence,
    PathEvidenceSource, PathObservationSkip, git_references,
};

use super::*;

const MAX_OBSERVED_DOCUMENTS: usize = 32;
const MAX_OBSERVED_REVISIONS: usize = 4;
const MAX_PATH_ASSOCIATIONS: usize = 256;

impl WorkContextService {
    pub(super) fn observe_paths(&self, cwd: &str, thread_id: &str, turn_id: &str) -> Result<()> {
        let (Some(identity), Some(evidence)) = (&self.repository_identity, &self.path_evidence)
        else {
            return Ok(());
        };
        let thread_id = valid_scope_id(thread_id)?;
        let turn_id = valid_scope_id(turn_id)?;
        let repository = identity.repository_identity(cwd)?;
        if self
            .store
            .path_observation(&repository, thread_id, turn_id)?
            .is_some()
        {
            return Ok(());
        }
        let tree = evidence.worktree(cwd)?;
        let mut observation = PathObservation {
            repository: &repository,
            tree: &tree,
            evidence: evidence.as_ref(),
            links: Vec::new(),
            skipped: BTreeSet::new(),
        };
        match self.transcript.completed_turn_evidence(thread_id, turn_id) {
            Ok(turn)
                if evidence
                    .worktree(&turn.thread_cwd)
                    .is_ok_and(|current| current == tree) =>
            {
                observation.associate(turn, &self.recognizers);
            }
            Ok(_) => {
                observation
                    .skipped
                    .insert(PathObservationSkip::WorkingDirectoryChanged);
            }
            Err(_) => {
                observation
                    .skipped
                    .insert(PathObservationSkip::TurnEvidenceUnavailable);
            }
        }
        if !identity
            .repository_identity(cwd)
            .is_ok_and(|current| current == repository)
            || !evidence.worktree(cwd).is_ok_and(|current| current == tree)
        {
            observation.links.clear();
            observation
                .skipped
                .insert(PathObservationSkip::WorkingDirectoryChanged);
        }
        self.store.save_path_observation(
            &repository,
            thread_id,
            turn_id,
            &observation.links,
            &observation.skipped.into_iter().collect::<Vec<_>>(),
        )
    }
}

struct PathObservation<'a> {
    repository: &'a str,
    tree: &'a ContextWorktree,
    evidence: &'a dyn ContextPathEvidencePort,
    links: Vec<PathAssociation>,
    skipped: BTreeSet<PathObservationSkip>,
}

impl PathObservation<'_> {
    fn associate(
        &mut self,
        turn: crate::application::port::outbound::thread_transcript_port::CompletedTurnEvidence,
        recognizers: &[Box<dyn ExternalResourceRecognizer>],
    ) {
        let mut documents = BTreeMap::new();
        let mut revisions = BTreeSet::new();
        for fragment in &turn.fragments {
            for document in extract_external_resources(&fragment.text, recognizers) {
                documents
                    .entry((document.kind.clone(), document.key.clone()))
                    .or_insert(document);
            }
            revisions.extend(git_references(&fragment.text));
            if documents.len() > MAX_OBSERVED_DOCUMENTS || revisions.len() > MAX_OBSERVED_REVISIONS
            {
                self.skipped.insert(PathObservationSkip::EvidenceLimit);
                return;
            }
        }
        if turn.changes.is_empty() && revisions.is_empty() {
            self.skipped.insert(PathObservationSkip::NoFileEvidence);
            return;
        }
        let sole_document = if documents.len() == 1 {
            documents.values().next()
        } else {
            None
        };
        let insufficient_documents = if documents.is_empty() {
            PathObservationSkip::NoDocument
        } else {
            PathObservationSkip::AmbiguousDocuments
        };
        if let Some(document) = sole_document {
            for (id, change) in turn.changes {
                match valid_scope_id(&id) {
                    Ok(id) => {
                        self.associate_change(document, PathEvidenceSource::FileChange, id, &change)
                    }
                    Err(_) => {
                        self.skipped
                            .insert(PathObservationSkip::TurnEvidenceUnavailable);
                    }
                }
            }
        } else if !turn.changes.is_empty() {
            self.skipped.insert(insufficient_documents);
        }
        for revision in revisions {
            let (document, source) = match &revision {
                ContextGitReference::Commit { .. } => (sole_document, PathEvidenceSource::Commit),
                ContextGitReference::PullRequest { repository, number } => (
                    documents
                        .get(&("github".into(), format!("{repository}#{number}")))
                        .filter(|document| document.url.contains("/pull/")),
                    PathEvidenceSource::PullRequest,
                ),
            };
            let Some(document) = document else {
                self.skipped.insert(insufficient_documents);
                continue;
            };
            match self.evidence.revision_changes(&self.tree.root, &revision) {
                Ok((version, changes)) if !changes.is_empty() => {
                    for change in changes {
                        self.associate_change(document, source, &version, &change);
                    }
                }
                Ok(_) => {
                    self.skipped.insert(PathObservationSkip::NoFileEvidence);
                }
                Err(_) => {
                    self.skipped.insert(PathObservationSkip::UnverifiedRevision);
                }
            }
        }
    }

    fn associate_change(
        &mut self,
        document: &ExternalResourceRef,
        source: PathEvidenceSource,
        observed_version: &str,
        change: &ObservedFileChange,
    ) {
        if change.removed {
            self.skipped.insert(PathObservationSkip::RemovedPath);
            return;
        }
        let evidence = self
            .paths(change, source)
            .map(|(file_path, previous_path)| {
                let scope_path = if source == PathEvidenceSource::FileChange {
                    file_path
                        .rsplit_once('/')
                        .map_or(file_path.as_str(), |(parent, _)| parent)
                } else {
                    &file_path
                };
                let scope_id = repository_scope_id(self.repository, scope_path);
                PathAssociation {
                    resource: document.clone(),
                    scope_id,
                    evidence: PathAssociationEvidence {
                        kind: document.kind.clone(),
                        key: document.key.clone(),
                        scope_path: scope_path.to_owned(),
                        file_path,
                        previous_path,
                        source,
                        observed_version: observed_version.to_owned(),
                        document_version: None,
                    },
                }
            });
        match evidence {
            Ok(link) if self.links.contains(&link) => {}
            Ok(link) if self.links.len() < MAX_PATH_ASSOCIATIONS => self.links.push(link),
            Ok(_) => {
                self.skipped.insert(PathObservationSkip::EvidenceLimit);
            }
            Err(_) => {
                self.skipped.insert(PathObservationSkip::InvalidPath);
            }
        }
    }

    fn paths(
        &self,
        change: &ObservedFileChange,
        source: PathEvidenceSource,
    ) -> Result<(String, Option<String>)> {
        let original = self.path(&change.path, source)?;
        match change.move_to.as_deref() {
            Some(destination) => Ok((self.path(destination, source)?, Some(original))),
            None => Ok((original, None)),
        }
    }

    fn path(&self, raw: &str, source: PathEvidenceSource) -> Result<String> {
        anyhow::ensure!(!raw.is_empty(), "context path is empty");
        let raw = raw.replace('\\', "/");
        let path = Path::new(&raw);
        let relative = if source != PathEvidenceSource::FileChange {
            normalize_repository_path(&raw)?
        } else if path.is_absolute() {
            let relative = path.strip_prefix(&self.tree.root)?;
            normalize_repository_path(
                relative
                    .to_str()
                    .ok_or_else(|| anyhow::anyhow!("context path is not UTF-8"))?,
            )?
        } else {
            anyhow::ensure!(
                !raw.starts_with('/') && !raw.contains(':'),
                "ambiguous context path"
            );
            normalize_repository_path(&format!("{}{}", self.tree.prefix, raw))?
        };
        self.evidence.validate_path(&self.tree.root, &relative)?;
        Ok(relative)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adapter::outbound::db::sqlite_work_context_store::SqliteWorkContextStore;
    use crate::application::port::outbound::thread_transcript_port::{
        CompletedTurnEvidence, ThreadTextFragment, ThreadTextPage,
    };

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
                    source: "user".into(),
                    text,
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
}
