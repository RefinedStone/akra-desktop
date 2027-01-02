use super::super::IssueCreationJournalAdapter;
use crate::adapter::outbound::filesystem::evidence_vault_store::FilesystemEvidenceVaultStoreAdapter;
use crate::adapter::outbound::filesystem::issue_creation_journal::windows_test_support::*;
use crate::adapter::outbound::filesystem::issue_publish_intent_journal::IssuePublishIntentJournalAdapter;
use crate::application::port::inbound::issue_draft_port::IssueCreationTarget;
use crate::application::port::outbound::evidence_vault_port::{
    EvidenceVaultStorePort, VaultKey, VaultPlaintext, VaultRecordBinding, VaultRecordField,
    VaultRecordKey, VaultRecordLoadRequest, VaultRecordScope,
};
use crate::application::port::outbound::issue_create_port::{
    IssueCreatePort, IssueCreateRequest, IssueCreateResponse, IssueRepositoryResolveRequest,
};
use crate::application::port::outbound::issue_creation_journal_port::IssueCreationJournalPort;
use crate::application::port::outbound::issue_creation_provenance_port::IssueCreationProvenancePort;
use crate::application::port::outbound::issue_publish_intent_journal_port::IssuePublishIntentJournalPort;
use crate::application::port::outbound::issue_snapshot_port::{
    IssueRawFields, IssueSnapshotPort, IssueSnapshotReadRequest, IssueSnapshotResolveRequest,
    IssueSnapshotResponse,
};
use crate::application::port::outbound::issue_update_port::{
    IssueUpdatePort, IssueUpdateRequest, IssueUpdateResponse,
};
use crate::application::service::issue_creation::{
    IssueCreationApprovedRequest, IssueCreationOutcome, IssueCreationService,
};
use crate::application::service::issue_publish_journal::{
    IssueJournaledPublishService, IssueRestorableField,
};
use crate::domain::issue_automation::source::IssueSourceRepository;
use crate::domain::issue_creation::{
    IssueCreationApproval, IssueCreationIntentState, IssueRepositoryReference,
};
use crate::domain::issue_publish_intent::IssuePublishVaultField;
use crate::domain::issue_validation::{IssueRequirements, validate_issue};
use crate::domain::issue_work::{
    IssueComparisonBasis, IssueFieldHash, IssueProjectScope, IssueProvider, IssueReference,
    IssueSharedCopy,
};
use anyhow::{Context, Result, bail};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

struct Remote {
    journal: IssueCreationJournalAdapter,
    source: IssueSourceRepository,
    snapshot: Mutex<Option<IssueSnapshotResponse>>,
    creates: AtomicUsize,
}

impl IssueCreatePort for Remote {
    fn resolve_repository(
        &self,
        request: IssueRepositoryResolveRequest,
    ) -> Result<IssueRepositoryReference> {
        Ok(IssueRepositoryReference {
            provider: IssueProvider::GitHub,
            server_id: "github.com".into(),
            repository_id: "R_WIDGET".into(),
            project_scope: request.project_scope,
        })
    }
    fn create_issue(&self, request: IssueCreateRequest) -> Result<IssueCreateResponse> {
        request.ensure_authorized()?;
        assert!(self.journal.load(&self.source)?.unresolved);
        assert_eq!(request.shared_copy, copy());
        self.creates.fetch_add(1, Ordering::SeqCst);
        let issue = IssueReference {
            provider: request.repository.provider,
            server_id: request.repository.server_id,
            repository_id: request.repository.repository_id,
            project_scope: request.repository.project_scope,
            issue_id: "I_CREATED".into(),
        };
        let raw = IssueRawFields::new(request.shared_copy.title, request.shared_copy.body);
        *self.snapshot.lock().unwrap() = Some(IssueSnapshotResponse {
            issue,
            comparison_basis: IssueComparisonBasis {
                field_hash: raw.field_hash(),
                provider_updated_at: "2026-11-25T00:00:00Z".into(),
            },
            raw_fields: raw,
        });
        bail!("synthetic response lost after create")
    }
}

impl IssueSnapshotPort for Remote {
    fn resolve(&self, _: IssueSnapshotResolveRequest) -> Result<IssueSnapshotResponse> {
        self.snapshot
            .lock()
            .unwrap()
            .clone()
            .context("not yet created")
    }
    fn read(&self, _: IssueSnapshotReadRequest) -> Result<IssueSnapshotResponse> {
        self.snapshot
            .lock()
            .unwrap()
            .clone()
            .context("not yet created")
    }
}

impl IssueUpdatePort for Remote {
    fn update_title_and_body(&self, _: IssueUpdateRequest) -> Result<IssueUpdateResponse> {
        panic!("creation recovery must not update remote fields")
    }
}

#[test]
fn lost_response_recovers_by_stable_id_with_real_windows_journal_and_vault() {
    let fixture = Fixture::new();
    let remote = Arc::new(Remote {
        journal: fixture.adapter(),
        source: fixture.source(),
        snapshot: Mutex::new(None),
        creates: AtomicUsize::new(0),
    });
    let vault = Arc::new(FilesystemEvidenceVaultStoreAdapter::new(
        fixture.0.join("vault"),
    ));
    let runtime = fixture.runtime();
    let publication = Arc::new(IssuePublishIntentJournalAdapter::new(move |_| {
        Ok(runtime.clone())
    }));
    let service = || {
        IssueCreationService::new(
            remote.clone(),
            remote.clone(),
            Arc::new(fixture.adapter()),
            vault.clone(),
            Arc::new(IssueJournaledPublishService::new(
                remote.clone(),
                remote.clone(),
                publication.clone(),
                vault.clone(),
            )),
        )
    };
    let target = IssueCreationTarget {
        cwd: fixture.workspace(),
        owner: "acme".into(),
        repository: "widget".into(),
    };
    let opened = service().open(&target).unwrap();
    let key = VaultRecordKey {
        key_id: "synthetic-test-key".into(),
        key: VaultKey::new(vec![7; 32]),
    };
    let raw = "synthetic secret must never appear in journal or shared copy";
    let copy = copy();
    let request = || IssueCreationApprovedRequest {
        target: target.clone(),
        intent_id: opened.intent_id.clone(),
        validated: validate_issue(&copy, &IssueRequirements::default()).unwrap(),
        approval: IssueCreationApproval {
            repository: opened.repository.clone(),
            intent_id: opened.intent_id.clone(),
            shared_copy_hash: IssueFieldHash::of_fields(&copy.title, &copy.body),
            policy_version: "p1".into(),
            template_version: None,
        },
        policy_version: "p1".into(),
        template_version: None,
        restorable: vec![IssueRestorableField {
            field: IssuePublishVaultField::Body,
            plaintext: VaultPlaintext::new(raw.into()),
        }],
        vault_key: Some(key.clone()),
        shared_copy_only: false,
    };
    assert!(
        matches!(service().publish(request()).unwrap(),IssueCreationOutcome::Intent(record) if record.state==IssueCreationIntentState::NeedsConfirmation)
    );
    assert!(
        service()
            .recheck(&target, &opened.intent_id, Some(key.clone()))
            .is_ok()
    );
    let _ = service().publish(request()).unwrap();
    assert_eq!(remote.creates.load(Ordering::SeqCst), 1);
    let confirmed = service()
        .confirm(
            &target,
            &opened.intent_id,
            "https://github.com/acme/widget/issues/7",
            Some(key.clone()),
        )
        .unwrap();
    assert_eq!(confirmed.state, IssueCreationIntentState::Confirmed);
    assert!(confirmed.restore_link_finalized);
    assert_eq!(remote.creates.load(Ordering::SeqCst), 1);
    let issue = confirmed.created.unwrap().issue;
    let provenance = fixture.adapter().load(&fixture.source()).unwrap();
    assert!(provenance.created_issue_ids.contains("I_CREATED") && !provenance.unresolved);
    let version = vault
        .load(VaultRecordLoadRequest {
            scope: VaultRecordScope::current_version(issue.clone()),
            key: key.clone(),
        })
        .unwrap();
    let body = vault
        .load(VaultRecordLoadRequest {
            scope: VaultRecordScope {
                issue,
                field: VaultRecordField::Body,
                binding: VaultRecordBinding::ConfirmedVersion(version.expose().to_string()),
            },
            key,
        })
        .unwrap();
    assert_eq!(body.expose(), raw);
    let records = stored_records(&fixture.runtime());
    assert!(!serde_json::to_string(&records).unwrap().contains(raw));
    assert_eq!(publication.load(&fixture.workspace()).unwrap().len(), 1);
}

mod processes;
