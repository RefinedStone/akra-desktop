use super::*;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, SyncSender};
use std::time::{Duration, Instant};
use zeroize::Zeroizing;

pub const PROFILE: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

pub struct Gate {
    pub entered: SyncSender<()>,
    pub release: Mutex<Receiver<()>>,
}

impl Gate {
    pub fn pair() -> (Arc<Self>, Receiver<()>, SyncSender<()>) {
        let (entered, observed) = mpsc::sync_channel(1);
        let (release, wait) = mpsc::sync_channel(1);
        (
            Arc::new(Self {
                entered,
                release: Mutex::new(wait),
            }),
            observed,
            release,
        )
    }
    pub fn wait(&self) {
        self.entered.send(()).unwrap();
        self.release
            .lock()
            .unwrap()
            .recv_timeout(Duration::from_secs(15))
            .unwrap();
    }
}

#[derive(Default)]
pub struct MemoryLedger {
    pub rows: Mutex<HashMap<Provider, CredentialLedger>>,
    pub before_publish: Mutex<Option<Arc<Gate>>>,
    pub before_begin: Mutex<Option<Arc<Gate>>>,
}

impl ProviderCredentialLedgerPort for MemoryLedger {
    fn load(&self, provider: Provider) -> CredentialResult<CredentialLedger> {
        Ok(self
            .rows
            .lock()
            .unwrap()
            .get(&provider)
            .cloned()
            .unwrap_or_else(|| CredentialLedger::empty(PROFILE.into(), provider)))
    }
    fn compare_exchange_guarded(
        &self,
        expected: &CredentialLedger,
        next: &CredentialLedger,
        allowed: &dyn Fn() -> bool,
    ) -> CredentialResult<bool> {
        if next.operations.len() > expected.operations.len()
            && next
                .operations
                .last()
                .is_some_and(|operation| operation.receipt.kind == CredentialOperationKind::Connect)
        {
            let gate = self.before_begin.lock().unwrap().take();
            if let Some(gate) = gate {
                gate.wait();
            }
        }
        if next.active.is_some() && next.active != expected.active {
            let gate = self.before_publish.lock().unwrap().take();
            if let Some(gate) = gate {
                gate.wait();
            }
        }
        let mut rows = self.rows.lock().unwrap();
        let current = rows
            .get(&expected.provider)
            .cloned()
            .unwrap_or_else(|| CredentialLedger::empty(PROFILE.into(), expected.provider));
        if &current != expected {
            return Ok(false);
        }
        if !allowed() {
            return Err(ProviderCredentialError::Cancelled);
        }
        next.validate()?;
        rows.insert(next.provider, next.clone());
        Ok(true)
    }
}

#[derive(Default)]
pub struct FakeStore {
    pub values: Mutex<Vec<(KeyringPart, Zeroizing<Vec<u8>>)>>,
    pub reads: AtomicUsize,
    pub writes: AtomicUsize,
    pub deletes: AtomicUsize,
    pub fail_write: Mutex<Option<(u16, bool)>>,
    pub fail_delete: AtomicBool,
    pub fail_read: AtomicBool,
    pub write_gate: Mutex<Option<Arc<Gate>>>,
    pub delete_gate: Mutex<Option<Arc<Gate>>>,
}

impl ProviderKeyStorePort for FakeStore {
    fn read_part(&self, part: &KeyringPart) -> CredentialResult<Option<Zeroizing<Vec<u8>>>> {
        self.reads.fetch_add(1, Ordering::SeqCst);
        if self.fail_read.load(Ordering::SeqCst) {
            return Err(ProviderCredentialError::Locked);
        }
        Ok(self
            .values
            .lock()
            .unwrap()
            .iter()
            .find(|(key, _)| key == part)
            .map(|(_, value)| Zeroizing::new(value.to_vec())))
    }
    fn write_part(&self, part: &KeyringPart, capsule: &[u8]) -> CredentialResult<()> {
        self.writes.fetch_add(1, Ordering::SeqCst);
        let gate = self.write_gate.lock().unwrap().take();
        if let Some(gate) = gate {
            gate.wait();
        }
        let failure = *self.fail_write.lock().unwrap();
        if failure == Some((part.index, false)) {
            return Err(ProviderCredentialError::Unavailable);
        }
        let mut values = self.values.lock().unwrap();
        values.retain(|(key, _)| key != part);
        values.push((part.clone(), Zeroizing::new(capsule.to_vec())));
        if failure == Some((part.index, true)) {
            return Err(ProviderCredentialError::OutcomeUnknown);
        }
        Ok(())
    }
    fn delete_part(&self, part: &KeyringPart) -> CredentialResult<()> {
        self.deletes.fetch_add(1, Ordering::SeqCst);
        let gate = self.delete_gate.lock().unwrap().take();
        if let Some(gate) = gate {
            gate.wait();
        }
        if self.fail_delete.load(Ordering::SeqCst) {
            return Err(ProviderCredentialError::Unavailable);
        }
        self.values.lock().unwrap().retain(|(key, _)| key != part);
        Ok(())
    }
}

pub struct FakePrompt {
    pub token: Mutex<Vec<u8>>,
    pub calls: AtomicUsize,
    pub confirms: AtomicUsize,
    pub consent: AtomicBool,
}

impl Default for FakePrompt {
    fn default() -> Self {
        Self::new()
    }
}

impl FakePrompt {
    pub fn new() -> Self {
        Self {
            token: Mutex::new(b"synthetic-provider-token".to_vec()),
            calls: AtomicUsize::new(0),
            confirms: AtomicUsize::new(0),
            consent: AtomicBool::new(true),
        }
    }
}

impl NativePromptPort for FakePrompt {
    fn prompt(
        &self,
        request: &ProviderCredentialPromptRequest,
        _: &AtomicBool,
        _: Instant,
    ) -> CredentialResult<SecretToken> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        SecretToken::from_bytes(request.provider, self.token.lock().unwrap().clone())
    }
    fn confirm_migration(
        &self,
        _: &LegacyImportOffer,
        _: &AtomicBool,
        _: Instant,
    ) -> CredentialResult<bool> {
        self.confirms.fetch_add(1, Ordering::SeqCst);
        Ok(self.consent.load(Ordering::SeqCst))
    }
}

#[derive(Default)]
pub struct FakeVerifier {
    pub calls: AtomicUsize,
    pub reject: AtomicBool,
}

impl ProviderAccountVerifierPort for FakeVerifier {
    fn verify(
        &self,
        request: &ConnectRequest,
        _: &SecretToken,
        _: &AtomicBool,
        _: Instant,
    ) -> CredentialResult<ConnectionMetadata> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        if self.reject.load(Ordering::SeqCst) {
            return Err(ProviderCredentialError::Unauthorized);
        }
        Ok(ConnectionMetadata {
            configuration: request.configuration.clone(),
            account_id: "account-1".into(),
            account_name: "Test Account".into(),
        })
    }
}

pub fn request(id: &str, revision: u64) -> ConnectRequest {
    ConnectRequest {
        operation_id: id.into(),
        profile_id: PROFILE.into(),
        provider: Provider::Linear,
        expected_revision: revision,
        configuration: ConnectionConfiguration::default(),
    }
}

pub fn operation(id: &str) -> CredentialOperationRequest {
    CredentialOperationRequest {
        operation_id: id.into(),
        profile_id: PROFILE.into(),
        provider: Provider::Linear,
    }
}

pub fn owner(id: &str) -> NativeOperationOwner {
    NativeOperationOwner::new(
        format!("owner-{id}"),
        Instant::now() + Duration::from_secs(30),
    )
    .unwrap()
}

pub fn token() -> SecretToken {
    SecretToken::from_bytes(Provider::Linear, b"synthetic-provider-token".to_vec())
        .unwrap_or_else(|_| panic!("fixture token"))
}
