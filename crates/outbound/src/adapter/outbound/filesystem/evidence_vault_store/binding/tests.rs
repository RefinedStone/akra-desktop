use std::fs;
use std::path::{Path, PathBuf};

use super::test_support::*;
use super::*;
use crate::application::port::outbound::evidence_vault_port::{
    EvidenceVaultStorePort, VaultKey, VaultRecordSaveRequest,
};

mod processes;
mod safety;
#[cfg(windows)]
mod storage_failures;

fn record_path(root: &Path, scope: &VaultRecordScope) -> PathBuf {
    root.join(record_relative_path(&scope_bytes(scope)))
}

fn pointer_path(root: &Path) -> PathBuf {
    record_path(root, &load_request().scope)
}

#[test]
fn legacy_records_survive_new_generations_and_exact_retry_after_restart() {
    let fixture = Fixture::new("restart");
    let store = fixture.store();
    let expected = seed_legacy(&store);
    let operation = request(expected.clone(), "first", desired_fields("first"));
    let result = store
        .begin_binding(load_request())
        .unwrap()
        .commit(operation.clone())
        .unwrap();
    let VaultBindingCommitResult::Committed(receipt) = result else {
        panic!("commit expected")
    };
    assert_ne!(receipt.token, expected);
    assert_eq!(receipt.version.matches(":binding:").count(), 1);
    assert_eq!(current_fields(&store), operation.fields);
    let mut tx = store.begin_binding(load_request()).unwrap();
    assert_eq!(
        tx.load_version_fields(&base_version()).unwrap(),
        old_fields()
    );
    drop(tx);

    let before = all_records(&fixture.root);
    let restarted = fixture.store();
    assert_eq!(
        restarted
            .begin_binding(load_request())
            .unwrap()
            .commit(operation)
            .unwrap(),
        VaultBindingCommitResult::AlreadyCommitted(receipt)
    );
    assert_eq!(all_records(&fixture.root), before);
}

#[test]
fn same_review_different_mapping_conflicts_without_any_new_write() {
    let fixture = Fixture::new("different-mapping");
    let store = fixture.store();
    let expected = seed_legacy(&store);
    let first = request(
        expected.clone(),
        "approval",
        fields(Some("title-only"), None),
    );
    let mut second = first.clone();
    second.fields = fields(None, Some("body-only"));
    assert!(matches!(
        store
            .begin_binding(load_request())
            .unwrap()
            .commit(first.clone())
            .unwrap(),
        VaultBindingCommitResult::Committed(_)
    ));
    let before = all_records(&fixture.root);
    assert_eq!(
        store
            .begin_binding(load_request())
            .unwrap()
            .commit(second)
            .unwrap(),
        VaultBindingCommitResult::Conflict
    );
    assert_eq!(all_records(&fixture.root), before);
    assert_eq!(current_fields(&store), first.fields);
}

#[test]
fn immutable_generation_collision_is_rejected_before_other_fields_are_staged() {
    let fixture = Fixture::new("immutable");
    let store = fixture.store();
    let expected = seed_legacy(&store);
    let operation = request(expected, "immutable", desired_fields("expected"));
    let version = operation.generation_version(&key()).unwrap();
    seed_fields(
        &store,
        &version,
        &fields(Some("different-existing-title"), None),
    );
    let before = all_records(&fixture.root);
    assert_eq!(
        store
            .begin_binding(load_request())
            .unwrap()
            .commit(operation)
            .unwrap(),
        VaultBindingCommitResult::Conflict
    );
    assert_eq!(all_records(&fixture.root), before);
    assert_eq!(current_fields(&store), old_fields());
}

#[test]
fn staging_sync_failures_keep_the_old_pointer_and_retry_completes_partial_generation() {
    for stage in [VaultRecordField::Title, VaultRecordField::Body] {
        let fixture = Fixture::new("staging-error");
        let store = fixture.store();
        let expected = seed_legacy(&store);
        let operation = request(expected, "stage-retry", desired_fields("next"));
        if stage == VaultRecordField::Body {
            let version = operation.generation_version(&key()).unwrap();
            seed_fields(
                &store,
                &version,
                &VaultBindingFields {
                    title: operation.fields.title.clone(),
                    body: None,
                },
            );
        }
        let before_pointer = fs::read(pointer_path(&fixture.root)).unwrap();
        vault_fs::install_after_atomic_replace_error_hook("synthetic staged record sync failure");
        let result = store
            .begin_binding(load_request())
            .unwrap()
            .commit(operation.clone());
        assert!(
            matches!(result, Err(VaultStoreError::Storage(_))),
            "{result:?}"
        );
        assert_eq!(
            fs::read(pointer_path(&fixture.root)).unwrap(),
            before_pointer
        );
        assert_eq!(current_fields(&store), old_fields());
        assert!(matches!(
            store
                .begin_binding(load_request())
                .unwrap()
                .commit(operation.clone())
                .unwrap(),
            VaultBindingCommitResult::Committed(_)
        ));
        assert_eq!(current_fields(&store), operation.fields);
    }
}

#[test]
fn pointer_sync_failure_is_unknown_and_the_original_attempt_is_retryable() {
    let fixture = Fixture::new("pointer-error");
    let store = fixture.store();
    let expected = seed_legacy(&store);
    let operation = request(expected, "pointer-retry", desired_fields("next"));
    test_hooks::install_before_pointer(|| {
        vault_fs::install_after_atomic_replace_error_hook("synthetic pointer sync failure");
    });
    assert_eq!(
        store
            .begin_binding(load_request())
            .unwrap()
            .commit(operation.clone()),
        Err(VaultStoreError::WriteOutcomeUnknown)
    );
    assert_eq!(current_fields(&store), operation.fields);
    let before = all_records(&fixture.root);
    assert!(matches!(
        store
            .begin_binding(load_request())
            .unwrap()
            .commit(operation)
            .unwrap(),
        VaultBindingCommitResult::AlreadyCommitted(_)
    ));
    assert_eq!(all_records(&fixture.root), before);
}

#[test]
fn ciphertext_cas_keeps_a_noncooperating_pointer_change() {
    let fixture = Fixture::new("external-cas");
    let store = fixture.store();
    let expected = seed_legacy(&store);
    let operation = request(expected, "candidate", desired_fields("candidate"));
    let external_version = "1:synthetic-external-version";
    seed_fields(&store, external_version, &desired_fields("external"));
    let external = seal_record(
        &key(),
        &scope_bytes(&load_request().scope),
        &VaultPlaintext::new(external_version.to_string()),
    )
    .unwrap();
    let path = pointer_path(&fixture.root);
    let external_copy = external.clone();
    test_hooks::install_before_pointer(move || {
        vault_fs::install_before_atomic_replace_hook(move || {
            fs::write(&path, &external_copy).unwrap();
        });
    });
    assert_eq!(
        store
            .begin_binding(load_request())
            .unwrap()
            .commit(operation)
            .unwrap(),
        VaultBindingCommitResult::Conflict
    );
    assert_eq!(fs::read(pointer_path(&fixture.root)).unwrap(), external);
    assert_eq!(current_fields(&store), desired_fields("external"));
}

#[test]
fn unreadable_recovery_is_explicit_and_does_not_replace_a_readable_binding() {
    let fixture = Fixture::new("recover");
    let store = fixture.store();
    seed_legacy(&store);
    fs::write(pointer_path(&fixture.root), b"{synthetic-corrupt").unwrap();
    let observed = snapshot(&store);
    assert!(matches!(
        observed.state,
        VaultBindingState::Unreadable {
            error: VaultStoreError::CorruptRecord,
        }
    ));
    let mut operation = request(observed.token, "recover", desired_fields("recovered"));
    for policy in [
        VaultBindingCommitPolicy::ReplaceExpected,
        VaultBindingCommitPolicy::InstallIfMissing,
    ] {
        operation.policy = policy;
        assert_eq!(
            store
                .begin_binding(load_request())
                .unwrap()
                .commit(operation.clone())
                .unwrap(),
            VaultBindingCommitResult::Conflict
        );
    }
    operation.policy = VaultBindingCommitPolicy::RecoverUnreadable;
    assert!(matches!(
        store
            .begin_binding(load_request())
            .unwrap()
            .commit(operation.clone())
            .unwrap(),
        VaultBindingCommitResult::Committed(_)
    ));
    assert!(matches!(
        store
            .begin_binding(load_request())
            .unwrap()
            .commit(operation.clone())
            .unwrap(),
        VaultBindingCommitResult::AlreadyCommitted(_)
    ));
    operation.expected = snapshot(&store).token;
    operation.operation_id = "must-preserve-readable".to_string();
    let before = all_records(&fixture.root);
    assert_eq!(
        store
            .begin_binding(load_request())
            .unwrap()
            .commit(operation)
            .unwrap(),
        VaultBindingCommitResult::Conflict
    );
    assert_eq!(all_records(&fixture.root), before);
}

#[test]
fn ordinary_save_cannot_bypass_binding_transactions_but_staging_does_not_relock() {
    let fixture = Fixture::new("save-boundary");
    let store = fixture.store();
    for scope in [
        load_request().scope,
        field_scope(&base_version(), VaultRecordField::Title),
    ] {
        assert!(matches!(
            store.save(VaultRecordSaveRequest {
                scope,
                key: key(),
                plaintext: VaultPlaintext::new("must-not-write".to_string()),
            }),
            Err(VaultStoreError::Storage(_))
        ));
    }
    assert!(all_records(&fixture.root).is_empty());
    let tx = store.begin_binding(load_request()).unwrap();
    store
        .save(VaultRecordSaveRequest {
            scope: VaultRecordScope {
                issue: issue(),
                field: VaultRecordField::Title,
                binding: VaultRecordBinding::PublishIntent("safe-staging".to_string()),
            },
            key: key(),
            plaintext: VaultPlaintext::new("synthetic-staging".to_string()),
        })
        .unwrap();
    assert!(matches!(tx.snapshot().state, VaultBindingState::Missing));
}

#[test]
fn missing_tokens_are_bound_to_the_full_issue_and_cannot_be_cross_applied() {
    let fixture = Fixture::new("scope-token");
    let store = fixture.store();
    let first = snapshot(&store).token;
    let mut other = load_request();
    other
        .scope
        .issue
        .project_scope
        .workspace_dir
        .push_str("-other");
    let tx = store.begin_binding(other).unwrap();
    assert_eq!(
        tx.commit(request(first, "other", desired_fields("other")))
            .unwrap(),
        VaultBindingCommitResult::Conflict
    );
    assert!(all_records(&fixture.root).is_empty());
}
