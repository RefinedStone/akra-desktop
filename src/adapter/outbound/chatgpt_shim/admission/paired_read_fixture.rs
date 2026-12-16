//! Executable contract for a Windows-only local recovery read. Not a production RPC.
//! A shipping issuer must bind a native human decision to the already verified
//! WebHost account and originating execution. Same-SID transport is not that issuer.

use crate::domain::{goal::ExecutionIntent, goal_orchestration::model::ExecutionTarget};
use crate::private_ipc::{
    PairedOwnerProcess, PrivateIpcListener, connect_owner_checked, verify_paired_owner_process,
    verify_paired_owner_server,
};
use anyhow::{Result, ensure};
use rusqlite::{Connection, OpenFlags, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::cell::Cell;
use std::path::Path;
use std::time::Duration;
use tokio::time::Instant;

const TTL_MS: u64 = 15 * 60 * 1000;
const PURPOSE: &str = "execution_metadata_after_disconnect_v1";

fn digest(bytes: impl AsRef<[u8]>) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
fn exact_digest(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

#[derive(Clone, PartialEq, Eq)]
struct AccountEvidence {
    // Fixture stand-in for the already validated ADE WebHost account pin.
    // Not constructible from a read transport packet.
    account: String,
    web_host: String,
    device: String,
    profile: String,
}

#[derive(Clone, PartialEq, Eq)]
struct ExactTaskScope {
    account: AccountEvidence,
    journal: String,
    host_nonce: String,
    namespace: String,
    work: String,
    target: String,
    stream: String,
    attempt: String,
    generation: u64,
    handle: String,
}

impl ExactTaskScope {
    fn from_original(
        intent: &ExecutionIntent,
        account: AccountEvidence,
        journal: String,
        host_nonce: String,
        namespace: String,
        handle: String,
    ) -> Result<Self> {
        let target = intent
            .target
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("missing origin"))?;
        ensure!(
            target.account_id == account.account
                && target.profile_id == account.profile
                && target.thread_id == intent.thread
                && !account.web_host.is_empty()
                && !account.device.is_empty()
                && !target.tool_host_id.is_empty()
                && intent.generation > 0
                && exact_digest(&journal)
                && host_nonce.len() == 64
                && host_nonce.bytes().all(|ch| ch.is_ascii_hexdigit())
                && journal == digest(serde_json::to_vec(&(&namespace, &host_nonce))?)
                && handle.strip_prefix("task:").is_some_and(exact_digest),
            "original execution is not bound"
        );
        Ok(Self {
            account,
            journal,
            host_nonce,
            namespace,
            work: digest(serde_json::to_vec(&(
                &intent.goal,
                intent.plan_version,
                &intent.task,
            ))?),
            target: digest(serde_json::to_vec(&(target, &intent.scope))?),
            stream: digest(format!("akra-execution-v1/{}", intent.goal)),
            attempt: digest(&intent.request),
            generation: intent.generation,
            handle,
        })
    }
}

/// A confirmation binds this whole target and purpose; a transport reader
/// cannot mint, renew or revoke it. Publication is gated again at the wire.
struct Consent {
    peer: PairedOwnerProcess,
    server: PairedOwnerProcess,
    scope: ExactTaskScope,
    issued: u64,
    expires: u64,
    revoked: Cell<bool>,
    reference: String,
}
struct FixtureNativeChoice {
    confirmed: bool,
    scope: ExactTaskScope,
    purpose: &'static str,
}

impl Consent {
    fn from_explicit_choice(
        store: &Path,
        peer: PairedOwnerProcess,
        server: PairedOwnerProcess,
        choice: FixtureNativeChoice,
        now: u64,
    ) -> Result<Self> {
        ensure!(
            choice.confirmed && choice.purpose == PURPOSE,
            "no exact native consent"
        );
        ensure!(
            lookup(store, &choice.scope, now)?.is_some(),
            "no admitted original"
        );
        let expires = now
            .checked_add(TTL_MS)
            .ok_or_else(|| anyhow::anyhow!("invalid clock"))?;
        Ok(Self {
            peer,
            server,
            scope: choice.scope,
            issued: now,
            expires,
            revoked: Cell::new(false),
            reference: format!("{:032x}", rand::random::<u128>()),
        })
    }

    fn allows(
        &self,
        peer: &PairedOwnerProcess,
        requested: &ReadRequest,
        current: &ExactTaskScope,
        now: u64,
    ) -> bool {
        !self.revoked.get()
            && self.issued <= now
            && now < self.expires
            && self.peer == *peer
            && self.scope == *current
            && self.reference == requested.reference
            && requested.limit == 1
    }
}

/// The packet contains an approved pointer only, not claims about owner,
/// account, host, thread, generation, grant, command or output.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ReadRequest {
    reference: String,
    limit: u8,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "status", rename_all = "snake_case")]
enum Reply {
    Denied,
    Unavailable,
    Found {
        state: ReadState,
        heartbeat_at: Option<u64>,
        last_progress_at: Option<u64>,
        terminal: Option<Terminal>,
        result_version: u64,
        cursor_kind: CursorKind,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum ReadState {
    Unknown,
    RecentlyReportedRunning,
    ConfirmedTerminal,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum CursorKind {
    TaskBytes,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
struct Terminal {
    ended_at: u64,
    outcome: String,
    exit_code: Option<i64>,
    // R3's opaque result reference, not authorization or raw output.
    evidence_ref: String,
}

fn lookup(path: &Path, scope: &ExactTaskScope, now: u64) -> Result<Option<Reply>> {
    let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    db.busy_timeout(Duration::from_millis(25))?;
    let projection = db
        .query_row(
            "SELECT r.state,r.heartbeat_at,r.progress_at,r.confirmed,r.ended_at,r.outcome,
                    r.exit_code,r.proof,r.version,r.started_at,r.launch_at
             FROM execution_records r
             JOIN journal j ON j.id=1 AND j.nonce=?8
             JOIN execution_generations g ON g.owner=r.owner AND g.stream=r.stream AND g.generation=r.generation
             JOIN effects e ON e.owner=r.owner AND e.handle=r.handle AND e.attempt=r.attempt
                 AND e.generation=r.generation AND e.work=r.work AND e.target=r.target
             WHERE r.owner=?1 AND r.handle=?2 AND r.work=?3 AND r.target=?4 AND r.stream=?5
                 AND r.attempt=?6 AND r.generation=?7 AND r.kind='task'
                 AND 0<r.admitted_at AND r.admitted_at<=r.launch_at AND r.launch_at<=?9",
            params![scope.namespace,scope.handle,scope.work,scope.target,scope.stream,scope.attempt,scope.generation,scope.host_nonce,now],
            |row| {
                let state: String = row.get(0)?;
                let time = |at: Option<u64>| at.filter(|&at| at != 0 && at <= now);
                let heartbeat_at = time(row.get(1)?);
                let last_progress_at = time(row.get(2)?);
                let confirmed: Option<bool> = row.get(3)?;
                let ended_at = time(row.get(4)?);
                let outcome: Option<String> = row.get(5)?;
                let exit_code: Option<i64> = row.get(6)?;
                let proof: Option<String> = row.get(7)?;
                let result_version: u64 = row.get(8)?;
                let raw_start:Option<u64>=row.get(9)?;
                let launch_at:u64=row.get(10)?;
                let started_at=time(raw_start).filter(|&at| launch_at<=at);
                let ended_at=ended_at.filter(|&end| launch_at<=end &&
                    raw_start.is_none_or(|_| started_at.is_some_and(|start| start<=end)) &&
                    (outcome.as_deref()!=Some("succeeded") || started_at.is_some()));
                let terminal = if state == "terminal" && confirmed == Some(true) && result_version > 0 {
                    ended_at.zip(outcome.filter(|v| matches!(v.as_str(), "succeeded" | "failed" |
                        "cancelled" | "timed_out" | "spawn_failed")))
                        .zip(proof.filter(|v| exact_digest(v.as_str())))
                        .map(|((ended_at,outcome),evidence_ref)| Terminal { ended_at,outcome,exit_code,evidence_ref })
                } else { None };
                let state = if terminal.is_some() {
                    ReadState::ConfirmedTerminal
                } else if state == "running" && started_at.zip(heartbeat_at)
                                        .is_some_and(|(start,heartbeat)| start <= heartbeat && now-heartbeat <= 10_000) {
                    ReadState::RecentlyReportedRunning
                } else {
                    ReadState::Unknown
                };
                Ok(Reply::Found { state, heartbeat_at,last_progress_at,terminal,result_version,
                    cursor_kind:CursorKind::TaskBytes })
            },
        )
        .optional()?;
    Ok(projection)
}

use crate::private_ipc::credential_frames::{read_header_async, write_header_async};

async fn paired_read(
    mut client: crate::private_ipc::ClientConnection,
    store: &Path,
    consent: &Consent,
    snapshot: impl Fn() -> ExactTaskScope,
    now: u64,
    before_send: impl FnOnce() -> u64,
) -> Result<()> {
    let peer = verify_paired_owner_process(&client)?;
    let request: ReadRequest =
        tokio::time::timeout(Duration::from_secs(2), read_header_async(&mut client)).await??;
    let current = snapshot();
    let value = if consent.allows(&peer, &request, &current, now) {
        lookup(store, &current, now)?.unwrap_or(Reply::Unavailable)
    } else {
        Reply::Denied
    };
    let after = before_send();
    let mut pipe = client;
    let sent = if value == Reply::Denied {
        Reply::Denied
    } else {
        let current_peer = verify_paired_owner_process(&pipe)?;
        let live = snapshot();
        if !consent.allows(&current_peer, &request, &live, after) {
            Reply::Denied
        } else {
            lookup(store, &live, after)?.unwrap_or(Reply::Unavailable)
        }
    };
    tokio::time::timeout(Duration::from_secs(2), write_header_async(&mut pipe, &sent)).await??;
    Ok(())
}

fn fixture_scope() -> Result<ExactTaskScope> {
    let account = AccountEvidence {
        account: digest("original account"),
        web_host: digest("verified web host"),
        device: digest("local device"),
        profile: "private ADE profile".into(),
    };
    let namespace = "host namespace".to_owned();
    let host_nonce = digest("host journal").to_uppercase();
    let task_journal = digest(serde_json::to_vec(&(&namespace, &host_nonce))?);
    ExactTaskScope::from_original(
        &ExecutionIntent {
            goal: "fixture goal".into(),
            plan_version: 1,
            task: "fixture task".into(),
            generation: 1,
            request: "original request".into(),
            thread: "original room".into(),
            scope: "approved workspace".into(),
            target: Some(ExecutionTarget {
                account_id: account.account.clone(),
                profile_id: account.profile.clone(),
                tool_host_id: "original Tunnel host".into(),
                connector_id: Some("configured connector".into()),
                thread_id: "original room".into(),
                conversation_id: Some("original chat".into()),
            }),
        },
        account,
        task_journal,
        host_nonce,
        namespace,
        format!("task:{}", digest("original task")),
    )
}

fn seed(store: &Path, scope: &ExactTaskScope) -> Result<Connection> {
    let db = Connection::open(store)?;
    db.execute_batch("CREATE TABLE journal(id INTEGER PRIMARY KEY,nonce TEXT);
      CREATE TABLE execution_generations(owner TEXT,stream TEXT,generation INTEGER);
      CREATE TABLE effects(owner TEXT,handle TEXT,work TEXT,target TEXT,generation INTEGER,attempt TEXT);
      CREATE TABLE execution_records(owner TEXT,kind TEXT,handle TEXT,work TEXT,target TEXT,stream TEXT,
        attempt TEXT,generation INTEGER,admitted_at INTEGER,launch_at INTEGER,started_at INTEGER,state TEXT,heartbeat_at INTEGER,
        progress_at INTEGER,confirmed INTEGER,ended_at INTEGER,outcome TEXT,exit_code INTEGER,proof TEXT,
        version INTEGER, raw_canary TEXT);
      CREATE TABLE slots(id TEXT);
      CREATE TABLE waiting(id TEXT);")?;
    db.execute("INSERT INTO journal VALUES(1,?)", [&scope.host_nonce])?;
    db.execute(
        "INSERT INTO execution_generations VALUES(?,?,?)",
        params![scope.namespace, scope.stream, scope.generation],
    )?;
    db.execute(
        "INSERT INTO effects VALUES(?,?,?,?,?,?)",
        params![
            scope.namespace,
            scope.handle,
            scope.work,
            scope.target,
            scope.generation,
            scope.attempt
        ],
    )?;
    db.execute("INSERT INTO execution_records VALUES(?1,'task',?2,?3,?4,?5,?6,?7,20,30,40,'running',90,50,NULL,NULL,NULL,NULL,NULL,0,'private fixture command or output')",
        params![scope.namespace,scope.handle,scope.work,scope.target,scope.stream,scope.attempt,scope.generation])?;
    Ok(db)
}

async fn exchange_with(
    listener: &mut PrivateIpcListener,
    store: &Path,
    consent: &Consent,
    snapshot: impl Fn() -> ExactTaskScope,
    request: ReadRequest,
    now: u64,
    before_send: impl FnOnce() -> u64,
) -> Result<Reply> {
    let endpoint = listener.endpoint();
    let client = async {
        let pipe =
            connect_owner_checked(&endpoint, Instant::now() + Duration::from_secs(2)).await?;
        ensure!(
            verify_paired_owner_server(&pipe)? == consent.server,
            "paired fixture server changed"
        );
        let (read, mut write) = tokio::io::split(pipe);
        write_header_async(&mut write, &request).await?;
        let mut read = read;
        let response: Reply =
            tokio::time::timeout(Duration::from_secs(2), read_header_async(&mut read)).await??;
        assert!(!serde_json::to_string(&response)?.contains("private fixture"));
        Ok::<Reply, anyhow::Error>(response)
    };
    let server = async {
        let peer = listener.accept().await?;
        paired_read(peer, store, consent, snapshot, now, before_send).await
    };
    let (reply, ()) = tokio::try_join!(client, server)?;
    Ok(reply)
}

async fn exchange(
    listener: &mut PrivateIpcListener,
    store: &Path,
    consent: &Consent,
    scope: &ExactTaskScope,
    request: ReadRequest,
    now: u64,
    final_now: u64,
) -> Result<Reply> {
    exchange_with(
        listener,
        store,
        consent,
        || scope.clone(),
        request,
        now,
        || final_now,
    )
    .await
}

#[tokio::test]
async fn exact_consent_survives_new_owner_pipe_after_sealing_but_never_crosses_target() -> Result<()>
{
    struct FixtureDir(std::path::PathBuf);
    impl Drop for FixtureDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    let temp = FixtureDir(
        crate::test_utils::platform_safe_temp_dir()
            .join(format!("akra-r4-read-{:032x}", rand::random::<u128>())),
    );
    std::fs::create_dir(&temp.0)?;
    let store = temp.0.join("slots.sqlite");
    let observation = temp.0.join("advisory.jsonl");
    std::fs::write(&observation, "synthetic observation only")?;
    let scope = fixture_scope()?;
    let db = seed(&store, &scope)?;
    let endpoint = format!(r"\\.\pipe\akra-r4-fixture-{:032x}", rand::random::<u128>());
    let mut listener = PrivateIpcListener::bind(&endpoint)?;
    let (first, incoming) = tokio::try_join!(
        connect_owner_checked(&endpoint, Instant::now() + Duration::from_secs(2)),
        async { Ok::<_, anyhow::Error>(listener.accept().await?) },
    )?;
    let original = verify_paired_owner_process(&incoming)?;
    let original_server = verify_paired_owner_server(&first)?;
    let native_no = FixtureNativeChoice {
        confirmed: false,
        scope: scope.clone(),
        purpose: PURPOSE,
    };
    let other_purpose = FixtureNativeChoice {
        confirmed: true,
        scope: scope.clone(),
        purpose: "original execution approval",
    };
    assert!(
        Consent::from_explicit_choice(
            &store,
            original.clone(),
            original_server.clone(),
            native_no,
            100
        )
        .is_err()
    );
    assert!(
        Consent::from_explicit_choice(
            &store,
            original.clone(),
            original_server.clone(),
            other_purpose,
            100
        )
        .is_err()
    );
    let native_yes = FixtureNativeChoice {
        confirmed: true,
        scope: scope.clone(),
        purpose: PURPOSE,
    };
    let reused_pid = original.simulated_reused_pid();
    let consent =
        Consent::from_explicit_choice(&store, original, original_server, native_yes, 100)?;
    let request = || ReadRequest {
        reference: consent.reference.clone(),
        limit: 1,
    };
    drop(first);
    drop(incoming);
    std::fs::remove_file(&observation)?;
    assert!(!consent.allows(&reused_pid, &request(), &scope, 120));
    denies_same_sid_child(&mut listener, &store, &consent, &scope).await?;

    let before = std::fs::read(&store)?;
    for _ in 0..100 {
        assert!(matches!(
            exchange(&mut listener, &store, &consent, &scope, request(), 120, 121).await?,
            Reply::Found {
                state: ReadState::RecentlyReportedRunning,
                terminal: None,
                ..
            }
        ));
    }
    assert_eq!(std::fs::read(&store)?, before);
    assert!(matches!(
        exchange(
            &mut listener,
            &store,
            &consent,
            &scope,
            request(),
            20000,
            20001
        )
        .await?,
        Reply::Found {
            state: ReadState::Unknown,
            terminal: None,
            ..
        }
    ));
    for field in [
        "account",
        "web_host",
        "device",
        "profile",
        "journal",
        "work",
        "attempt",
        "generation",
        "handle",
    ] {
        let mut altered = scope.clone();
        match field {
            "account" => altered.account.account = digest("different account"),
            "web_host" => altered.account.web_host = digest("different web host"),
            "device" => altered.account.device = digest("different device"),
            "profile" => altered.account.profile = "different profile".into(),
            "journal" => altered.journal = digest("different host journal"),
            "work" => altered.work = digest("different work"),
            "attempt" => altered.attempt = digest("different attempt"),
            "generation" => altered.generation += 1,
            "handle" => altered.handle = format!("task:{}", digest("different admitted task")),
            _ => unreachable!(),
        }
        assert_eq!(
            exchange(
                &mut listener,
                &store,
                &consent,
                &altered,
                request(),
                120,
                121
            )
            .await?,
            Reply::Denied
        );
    }
    let guessed = ReadRequest {
        reference: "f".repeat(32),
        limit: 1,
    };
    assert_eq!(
        exchange(&mut listener, &store, &consent, &scope, guessed, 120, 121).await?,
        Reply::Denied
    );
    let widened = ReadRequest {
        reference: consent.reference.clone(),
        limit: 2,
    };
    assert_eq!(
        exchange(&mut listener, &store, &consent, &scope, widened, 120, 121).await?,
        Reply::Denied
    );
    assert_eq!(
        exchange(
            &mut listener,
            &store,
            &consent,
            &scope,
            request(),
            120,
            consent.expires
        )
        .await?,
        Reply::Denied
    );

    // Only the original producer can advance its fixture state. Read does not do so.
    db.execute(
        "UPDATE execution_records SET state='terminal',version=1,confirmed=0,
        ended_at=200,exit_code=0,outcome='succeeded',proof=?",
        [digest("fixture result receipt")],
    )?;
    assert!(matches!(
        exchange(&mut listener, &store, &consent, &scope, request(), 210, 211).await?,
        Reply::Found {
            state: ReadState::Unknown,
            terminal: None,
            ..
        }
    ));
    db.execute("UPDATE execution_records SET confirmed=1,ended_at=29", [])?;
    assert!(matches!(
        exchange(&mut listener, &store, &consent, &scope, request(), 210, 211).await?,
        Reply::Found {
            state: ReadState::Unknown,
            terminal: None,
            ..
        }
    ));
    db.execute("UPDATE execution_records SET ended_at=35", [])?;
    assert!(matches!(
        exchange(&mut listener, &store, &consent, &scope, request(), 210, 211).await?,
        Reply::Found {
            state: ReadState::Unknown,
            terminal: None,
            ..
        }
    ));
    db.execute("UPDATE execution_records SET ended_at=200", [])?;
    assert!(matches!(
        exchange(&mut listener, &store, &consent, &scope, request(), 210, 211).await?,
        Reply::Found {
            state: ReadState::ConfirmedTerminal,
            terminal: Some(Terminal {
                exit_code: Some(0),
                ..
            }),
            ..
        }
    ));
    for alter_account in [true, false] {
        let live = std::cell::RefCell::new(scope.clone());
        let mut replacement = scope.clone();
        if alter_account {
            replacement.account.account = digest("new account during reply");
        } else {
            replacement.attempt = digest("new originating attempt during reply");
        }
        assert_eq!(
            exchange_with(
                &mut listener,
                &store,
                &consent,
                || live.borrow().clone(),
                request(),
                210,
                || {
                    live.replace(replacement);
                    211
                }
            )
            .await?,
            Reply::Denied
        );
    }
    assert!(!observation.exists());
    assert_eq!(
        db.query_row(
            "SELECT (SELECT count(*) FROM slots)+(SELECT count(*) FROM waiting)",
            [],
            |r| r.get::<_, u64>(0)
        )?,
        0
    );
    assert_eq!(
        exchange_with(
            &mut listener,
            &store,
            &consent,
            || scope.clone(),
            request(),
            210,
            || {
                consent.revoked.set(true);
                211
            }
        )
        .await?,
        Reply::Denied
    );
    assert_eq!(
        exchange(&mut listener, &store, &consent, &scope, request(), 210, 211).await?,
        Reply::Denied
    );
    Ok(())
}

const CHILD_ENDPOINT: &str = "AKRA_R4_SYNTHETIC_PIPE";
const CHILD_POINTER: &str = "AKRA_R4_SYNTHETIC_POINTER";

async fn denies_same_sid_child(
    listener: &mut PrivateIpcListener,
    store: &Path,
    consent: &Consent,
    current: &ExactTaskScope,
) -> Result<()> {
    // Spawn only this benign test client, before the read. The read itself
    // cannot start anything and only sees a peer selected by the OS.
    let qualified = module_path!()
        .split_once("::")
        .map(|(_, path)| path)
        .ok_or_else(|| anyhow::anyhow!("fixture module path is unavailable"))?;
    let helper = format!("{qualified}::same_sid_unpaired_peer_fixture_child");
    let mut command = tokio::process::Command::new(std::env::current_exe()?);
    command
        .args(["--ignored", "--exact", &helper])
        .env_clear()
        .env(CHILD_ENDPOINT, listener.endpoint())
        .env(CHILD_POINTER, &consent.reference)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true);
    if let Some(system) = std::env::var_os("SystemRoot") {
        command.env("SystemRoot", system);
    }
    let mut child = command.spawn()?;
    let parent = async {
        let pipe = tokio::time::timeout(Duration::from_secs(10), listener.accept()).await??;
        // This succeeds for the same SID but yields the child's distinct
        // process birth. Do not treat the OS owner check alone as a grant.
        let connected = verify_paired_owner_process(&pipe)?;
        assert!(connected != consent.peer);
        paired_read(pipe, store, consent, || current.clone(), 120, || 121).await
    };
    let child_exit = async {
        let status = tokio::time::timeout(Duration::from_secs(12), child.wait()).await??;
        ensure!(
            status.success(),
            "different process did not get a metadata-free denial"
        );
        Ok::<(), anyhow::Error>(())
    };
    tokio::try_join!(parent, child_exit)?;
    Ok(())
}

#[tokio::test]
#[ignore = "spawned only by the Windows paired-recovery contract test"]
async fn same_sid_unpaired_peer_fixture_child() -> Result<()> {
    let endpoint = std::env::var(CHILD_ENDPOINT)?;
    let reference = std::env::var(CHILD_POINTER)?;
    let pipe = connect_owner_checked(&endpoint, Instant::now() + Duration::from_secs(4)).await?;
    let (mut input, mut output) = tokio::io::split(pipe);
    write_header_async(
        &mut output,
        &ReadRequest {
            reference,
            limit: 1,
        },
    )
    .await?;
    let response: Reply =
        tokio::time::timeout(Duration::from_secs(4), read_header_async(&mut input)).await??;
    assert_eq!(response, Reply::Denied);
    Ok(())
}
