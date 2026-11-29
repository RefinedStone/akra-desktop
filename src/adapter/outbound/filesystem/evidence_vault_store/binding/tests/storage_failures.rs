//! Windows binding recovery after native share denial or an injected post-replace failure.
use super::*;
use std::fs::OpenOptions;
use std::os::windows::fs::OpenOptionsExt;
use std::process::Command;
use windows_sys::Win32::Foundation::ERROR_SHARING_VIOLATION;
use windows_sys::Win32::Storage::FileSystem::{
    DELETE, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE,
};

#[test]
fn windows_denied_pointer_replace_keeps_original_and_allows_exact_retry() {
    let fixture = Fixture::new("sharing-failure");
    let store = fixture.store();
    let expected = seed_legacy(&store);
    let operation = request(expected, "sharing-retry", desired_fields("next"));
    let path = pointer_path(&fixture.root);
    let before = all_records(&fixture.root);
    let before_pointer = fs::read(&path).unwrap();

    // Reads and writes remain shareable, but this private handle refuses deletion
    // and replacement of the current pointer until explicitly released.
    let blocker = OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
        .open(&path)
        .unwrap();
    let denied = OpenOptions::new()
        .access_mode(DELETE)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)
        .open(&path)
        .unwrap_err();
    assert_eq!(denied.raw_os_error(), Some(ERROR_SHARING_VIOLATION as i32));

    let result = store
        .begin_binding(load_request())
        .unwrap()
        .commit(operation.clone());
    assert!(
        matches!(&result, Err(VaultStoreError::Storage(message))
            if message.contains("the vault record could not be installed by its source handle")),
        "a failed native rename must be a known storage failure, not an acknowledged or unknown commit: {result:?}"
    );
    assert_eq!(fs::read(&path).unwrap(), before_pointer);
    assert_eq!(current_fields(&store), old_fields());
    let retained = all_records(&fixture.root);
    for (name, bytes) in before {
        assert_eq!(
            retained.get(&name),
            Some(&bytes),
            "existing ciphertext changed: {name}"
        );
    }
    assert!(
        retained.keys().all(|name| !name.starts_with(".vault-")),
        "a known, unchanged destination permits cleanup of this attempt's temporary file"
    );
    drop(blocker);
    drop(store);

    // Reopen the actual filesystem store and explicitly retry the same immutable
    // operation. Partial staged fields must be reused, and old versions survive.
    let restarted = fixture.store();
    assert_eq!(current_fields(&restarted), old_fields());
    assert!(matches!(
        restarted
            .begin_binding(load_request())
            .unwrap()
            .commit(operation.clone())
            .unwrap(),
        VaultBindingCommitResult::Committed(_)
    ));
    assert_eq!(current_fields(&restarted), operation.fields);
    let mut tx = restarted.begin_binding(load_request()).unwrap();
    assert_eq!(
        tx.load_version_fields(&base_version()).unwrap(),
        old_fields()
    );
    drop(tx);
    let committed = all_records(&fixture.root);
    assert!(matches!(
        restarted
            .begin_binding(load_request())
            .unwrap()
            .commit(operation)
            .unwrap(),
        VaultBindingCommitResult::AlreadyCommitted(_)
    ));
    assert_eq!(all_records(&fixture.root), committed);
}

const FLUSH_WORKER_ROOT: &str = "AKRA_TEST_VAULT_FLUSH_ROOT";
const FLUSH_WORKER_TEST: &str = "adapter::outbound::filesystem::evidence_vault_store::binding::tests::storage_failures::pointer_flush_failure_is_unknown_across_process_restart";

fn run_flush_worker(root: &Path, phase: &str) {
    let output = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", FLUSH_WORKER_TEST, "--nocapture"])
        .env(FLUSH_WORKER_ROOT, root)
        .env("AKRA_TEST_VAULT_FLUSH_PHASE", phase)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{phase} failed:\n{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        String::from_utf8_lossy(&output.stdout).contains("1 passed"),
        "{phase} worker did not run the selected test"
    );
}

#[test]
fn pointer_flush_failure_is_unknown_across_process_restart() {
    let Some(root) = std::env::var_os(FLUSH_WORKER_ROOT).map(PathBuf::from) else {
        let fixture = Fixture::new("pointer-flush-restart");
        seed_legacy(&fixture.store());
        let before = all_records(&fixture.root);
        let pointer = pointer_path(&fixture.root);
        let pointer_name = pointer.file_name().unwrap().to_str().unwrap();
        fs::copy(&pointer, fixture.root.join("observed-pointer")).unwrap();

        run_flush_worker(&fixture.root, "inject");
        let installed = all_records(&fixture.root);
        assert_ne!(installed[pointer_name], before[pointer_name]);
        for (name, bytes) in before {
            if name != pointer_name {
                assert_eq!(installed.get(&name), Some(&bytes), "{name}");
            }
        }

        run_flush_worker(&fixture.root, "read");
        assert_eq!(all_records(&fixture.root), installed);
        run_flush_worker(&fixture.root, "retry");
        assert_eq!(all_records(&fixture.root), installed);
        return;
    };

    let store = FilesystemEvidenceVaultStoreAdapter::new(root.clone());
    let original = fs::read(root.join("observed-pointer")).unwrap();
    let expected =
        VaultBindingToken::observed(load_request().scope, Some(Sha256::digest(original).into()));
    let operation = request(expected, "flush-restart", desired_fields("next"));
    match std::env::var("AKRA_TEST_VAULT_FLUSH_PHASE")
        .unwrap()
        .as_str()
    {
        "inject" => {
            test_hooks::install_before_pointer(|| {
                vault_fs::install_after_atomic_replace_error_hook(
                    "synthetic pointer flush failure",
                );
            });
            assert_eq!(
                store
                    .begin_binding(load_request())
                    .unwrap()
                    .commit(operation),
                Err(VaultStoreError::WriteOutcomeUnknown)
            );
        }
        "read" => {
            assert_eq!(current_fields(&store), operation.fields);
            assert_eq!(
                store
                    .begin_binding(load_request())
                    .unwrap()
                    .load_version_fields(&base_version())
                    .unwrap(),
                old_fields()
            );
        }
        "retry" => {
            assert!(matches!(
                store
                    .begin_binding(load_request())
                    .unwrap()
                    .commit(operation)
                    .unwrap(),
                VaultBindingCommitResult::AlreadyCommitted(_)
            ));
        }
        phase => panic!("unknown flush worker phase: {phase}"),
    }
}
