use super::test_support::*;
use super::*;
use crate::application::port::outbound::provider_credentials_port::*;
use crate::domain::provider_credentials::*;
use std::sync::Arc;
use std::sync::mpsc::{self};
use std::time::Duration;
use zeroize::Zeroizing;

#[test]
fn real_sqlite_metadata_and_public_receipts_contain_neither_token_nor_fingerprint() {
    use crate::adapter::outbound::db::sqlite_provider_credentials::SqliteProviderCredentialLedgerAdapter;
    let root = crate::test_utils::platform_safe_temp_dir().join(format!(
        "akra-provider-secret-free-{}-{:016x}",
        std::process::id(),
        rand::random::<u64>()
    ));
    crate::private_directory::ensure_private_directory(&root).unwrap();
    let runtime = root.join("runtime");
    let ledger = Arc::new(SqliteProviderCredentialLedgerAdapter::with_runtime(
        PROFILE.into(),
        runtime.clone(),
    ));
    let store = Arc::new(FakeStore::default());
    let service = ProviderCredentialService::new(
        PROFILE.into(),
        ledger,
        store,
        Arc::new(FakePrompt::new()),
        Arc::new(FakeVerifier::default()),
    )
    .unwrap();
    let receipt = service
        .start_connect(request("connect", 0), owner("connect"))
        .unwrap();
    let public = serde_json::to_string(&receipt).unwrap();
    let database = std::fs::read(runtime.join("provider-credentials.db")).unwrap();
    assert!(
        !database
            .windows(b"synthetic-provider-token".len())
            .any(|window| window == b"synthetic-provider-token")
    );
    assert!(!public.contains("synthetic-provider-token"));
    assert!(!public.to_lowercase().contains("fingerprint"));
    assert!(
        !database
            .windows(b"fingerprint".len())
            .any(|window| window == b"fingerprint")
    );
    drop(service);
    std::fs::remove_dir_all(root).unwrap();
}

struct StoreBackend(Arc<FakeStore>);
impl ProviderKeyStoreBackend for StoreBackend {
    fn read_part(&mut self, part: &KeyringPart) -> CredentialResult<Option<Zeroizing<Vec<u8>>>> {
        self.0.read_part(part)
    }
    fn write_part(&mut self, part: &KeyringPart, capsule: &[u8]) -> CredentialResult<()> {
        self.0.write_part(part, capsule)
    }
    fn delete_part(&mut self, part: &KeyringPart) -> CredentialResult<()> {
        self.0.delete_part(part)
    }
}

#[test]
fn real_worker_shutdown_returns_before_a_stalled_write_and_never_publishes_its_late_result() {
    use crate::adapter::outbound::provider_key_store::OsProviderKeyStoreAdapter;
    let ledger = Arc::new(MemoryLedger::default());
    let fake = Arc::new(FakeStore::default());
    let (gate, entered, release) = Gate::pair();
    *fake.write_gate.lock().unwrap() = Some(gate);
    let store =
        Arc::new(OsProviderKeyStoreAdapter::with_backend(Box::new(StoreBackend(fake))).unwrap());
    let service = Arc::new(
        ProviderCredentialService::new(
            PROFILE.into(),
            ledger.clone(),
            store.clone(),
            Arc::new(FakePrompt::new()),
            Arc::new(FakeVerifier::default()),
        )
        .unwrap(),
    );
    let (done, answer) = mpsc::sync_channel(1);
    let worker = {
        let service = service.clone();
        std::thread::spawn(move || {
            done.send(service.start_connect(request("stalled", 0), owner("stalled")))
                .unwrap();
        })
    };
    entered.recv_timeout(Duration::from_secs(10)).unwrap();
    service.shutdown().unwrap();
    let receipt = answer
        .recv_timeout(Duration::from_secs(2))
        .unwrap()
        .unwrap();
    assert_eq!(receipt.status, CredentialOperationStatus::Cancelled);
    assert!(receipt.cleanup_pending);
    assert!(
        service
            .state(Provider::Linear)
            .unwrap()
            .active_connection
            .is_none()
    );
    worker.join().unwrap();
    let candidate = ledger.load(Provider::Linear).unwrap().operations[0]
        .candidate
        .clone()
        .unwrap();
    release.send(()).unwrap();
    // Observe the late fake OS completion through the same worker; no real key store is used.
    assert!(store.read_part(&part_key(&candidate, 0)).unwrap().is_some());
    assert!(
        service
            .state(Provider::Linear)
            .unwrap()
            .active_connection
            .is_none()
    );
    assert_eq!(
        service.operation(operation("stalled")).unwrap().status,
        CredentialOperationStatus::Cancelled
    );
}
