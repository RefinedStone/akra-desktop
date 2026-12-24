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
