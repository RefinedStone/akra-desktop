//! A local scheduling fence. This never replaces connector or user approvals.
use super::{MAX_INSTRUCTION_CHARS, PendingTurn, observation_directory};
use crate::domain::goal::ExecutionIntent;
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File, OpenOptions},
    io::Read,
    path::{Path, PathBuf},
};

/// The Tunnel refuses a grant that ends later than this, so a longer step renews its grant.
const GRANT_MS: i64 = 30 * 60_000;

fn digest(bytes: impl AsRef<[u8]>) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn stream(intent: &ExecutionIntent) -> String {
    digest(format!("akra-execution-v1/{}", intent.goal))
}

fn ledger_path(directory: &Path, id: &str) -> PathBuf {
    directory.join(format!("execution-{id}.json"))
}

fn private_file() -> OpenOptions {
    let mut opts = OpenOptions::new();
    opts.write(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut opts, 0o600);
    opts
}

/// Returns the lock and the last grant. `replace` renames a new file over the ledger, so the lock is a file of its own.
fn ledger(directory: &Path, id: &str) -> Result<(File, Option<Value>)> {
    let path = ledger_path(directory, id);
    let lock = private_file()
        .create(true)
        .truncate(false)
        .open(path.with_extension("lock"))?;
    lock.try_lock()?;
    if !path.try_exists()? {
        return Ok((lock, None));
    }
    ensure!(
        fs::symlink_metadata(&path)?.is_file(),
        "invalid execution ledger"
    );
    let mut file = File::open(&path)?;
    #[cfg(windows)]
    ensure!(
        crate::private_fs::windows_file_link_count(&file)? == 1,
        "linked execution file"
    );
    #[cfg(unix)]
    ensure!(
        std::os::unix::fs::MetadataExt::nlink(&file.metadata()?) == 1,
        "linked execution file"
    );
    let meta = file.metadata()?;
    ensure!(
        meta.is_file() && meta.len() <= 2048,
        "invalid execution file"
    );
    let mut raw = Vec::new();
    file.read_to_end(&mut raw)?;
    let old: Value = serde_json::from_slice(&raw)?;
    ensure!(old["stream"] == id && old["version"] == 1, "invalid owner");
    Ok((lock, Some(old)))
}

/// A crash leaves the old or the new ledger, never an empty one. The caller holds the lock from `ledger`.
fn replace(directory: &Path, id: &str, value: &Value) -> Result<()> {
    let path = ledger_path(directory, id);
    let next = path.with_extension("tmp");
    let _ = fs::remove_file(&next);
    let mut file = private_file().create_new(true).open(&next)?;
    serde_json::to_writer(&mut file, value)?;
    file.sync_all()?;
    drop(file);
    fs::rename(&next, &path)?;
    #[cfg(unix)]
    File::open(directory)?.sync_all()?;
    Ok(())
}

fn work_id(intent: &ExecutionIntent) -> Result<String> {
    Ok(digest(serde_json::to_vec(&(
        &intent.goal,
        intent.plan_version,
        &intent.task,
    ))?))
}

fn durable_instruction(intent: &ExecutionIntent) -> Result<String> {
    let key = format!("{}.main", work_id(intent)?);
    let task = digest(&key);
    Ok(format!(
        "Use task_submit for long commands. Use requestId={key} for the first effect (task_status taskId={}). For each distinct further effect replace main with a stable short name. Across reconnects and handoffs query the original task first. Never change a key to retry, replay a plain shell command, or start a replacement on missing, interrupted or uncertain results. Verify outputs before continuing.",
        &task[..32]
    ))
}

fn issue(directory: &Path, intent: &ExecutionIntent, now: i64) -> Result<String> {
    let target = intent.target.as_ref().context("unbound target")?;
    ensure!(
        target.thread_id == intent.thread
            && !target.account_id.is_empty()
            && !target.profile_id.is_empty()
            && !target.tool_host_id.is_empty()
            && intent.generation > 0
            && !intent.scope.is_empty(),
        "incomplete identity"
    );
    let marker = directory.join("managed-v1.json");
    let meta = fs::symlink_metadata(&marker)?;
    ensure!(
        meta.is_file() && meta.len() <= 512 && directory.join("active.lock").is_file(),
        "host unavailable"
    );
    let host: Value = serde_json::from_slice(&fs::read(marker)?)?;
    // A legacy observer cannot enforce per-host admission. Do not dispatch a
    // managed write if the host cannot account for outliving processes.
    ensure!(host["capacityProtocol"] == 1, "host admission unavailable");
    ensure!(host["queueProtocol"] == 1, "host queue unavailable");
    ensure!(
        host["toolPolicy"] == 1,
        "managed development tools unsupported"
    );
    let journal = host["taskJournal"]
        .as_str()
        .context("durable tasks unavailable")?;
    ensure!(
        journal.len() == 64 && journal.bytes().all(|c| c.is_ascii_hexdigit()),
        "invalid task journal"
    );
    let instance = host["instance"].as_str().context("no instance")?;
    ensure!(
        host["version"] == 1
            && instance.len() == 64
            && instance.bytes().all(|b| b.is_ascii_hexdigit()),
        "unsupported host"
    );
    let id = stream(intent);
    let (_lock, old) = ledger(directory, &id)?;
    if let Some(previous) = old {
        ensure!(
            previous["taskJournal"] == journal,
            "task journal changed, reconcile previous host"
        );
        ensure!(
            previous["generation"]
                .as_u64()
                .is_some_and(|g| g < intent.generation),
            "execution already reserved"
        );
    }
    let code = format!(
        "{id}.{:032x}{:032x}",
        rand::random::<u128>(),
        rand::random::<u128>()
    );
    let work = work_id(intent)?;
    let workspace = fs::canonicalize(&intent.scope).ok().and_then(|p| {
        p.to_str().map(|s| {
            if cfg!(windows) {
                digest(s.trim_start_matches(r"\\?\").to_lowercase())
            } else {
                digest(s)
            }
        })
    });
    replace(
        directory,
        &id,
        &json!({
            "version":1, "instance":instance, "stream":id, "generation":intent.generation,
            "role":"developer","workspace":workspace,"taskJournal":journal, "work":work, "attempt":digest(&intent.request), "threadId":intent.thread,
            "target":digest(serde_json::to_vec(&(target, &intent.scope))?),
            "digest":digest(&code), "expiresAt":now.saturating_add(GRANT_MS)
        }),
    )?;
    Ok(code)
}

pub(super) fn prepare(turn: &PendingTurn, mut instruction: String, now: i64) -> Result<String> {
    let Some(intent) = turn.execution.as_ref() else {
        return Ok(instruction);
    };
    let directory = observation_directory(turn);
    if std::env::var_os("AKRA_MANAGED_EXECUTION").as_deref() != Some(std::ffi::OsStr::new("1"))
        && !directory.is_some_and(|d| {
            d.join("managed-v1.json").exists() || d.join("managed-required").exists()
        })
    {
        return Ok(instruction);
    }
    ensure!(
        intent.request == turn.turn_id && intent.thread == turn.thread_id,
        "stale turn"
    );
    instruction.push('\n');
    instruction.push_str("Within the approved workspace choose available file reads, directory listings, text edits and approved durable build/test commands as needed, without forcing a tool order or a new turn per call. Use relative paths. Call akra_workspace for allowed commands. Never publish, bypass a refusal, change security settings or read secrets. ");
    instruction.push_str(&durable_instruction(intent)?);
    let code = issue(directory.context("missing local host")?, intent, now)?;
    instruction.push_str(&format!("\nFor this turn only, include akraExecution={code} in every Tunnel tool call except akra_bind. If admission explicitly returns accepted=false with a transient queue delay, retry the identical request after retryAfterMs at most twice. Otherwise stop on rejection. Do not repeat this code in replies or files."));
    ensure!(
        instruction.encode_utf16().count() <= MAX_INSTRUCTION_CHARS,
        "instruction too long"
    );
    Ok(instruction)
}

/// Changes the grant of this attempt. A later attempt's grant stays as it is.
fn amend(
    directory: &Path,
    intent: &ExecutionIntent,
    change: impl FnOnce(&mut Value),
) -> Result<()> {
    let id = stream(intent);
    if !ledger_path(directory, &id).try_exists()? {
        return Ok(());
    }
    let (_lock, old) = ledger(directory, &id)?;
    if let Some(mut previous) = old
        && previous["attempt"] == digest(&intent.request)
        && previous["generation"] == intent.generation
    {
        change(&mut previous);
        replace(directory, &id, &previous)?;
    }
    Ok(())
}

fn revoke(directory: &Path, intent: &ExecutionIntent) -> Result<()> {
    amend(directory, intent, |grant| {
        grant["expiresAt"] = json!(0);
        grant["digest"] = Value::Null;
    })
}

fn extend(directory: &Path, intent: &ExecutionIntent, now: i64) -> Result<()> {
    amend(directory, intent, |grant| {
        if !grant["digest"].is_null() {
            grant["expiresAt"] = json!(now.saturating_add(GRANT_MS));
        }
    })
}

/// Keeps the grant of a step that still runs. `false`: try again soon.
pub(super) fn renew(turn: &PendingTurn, now: i64) -> bool {
    let (Some(directory), Some(intent)) = (observation_directory(turn), &turn.execution) else {
        return true;
    };
    let renewed = extend(directory, intent, now);
    if let Err(error) = &renewed {
        tracing::warn!(%error, "could not renew managed execution");
    }
    renewed.is_ok()
}

pub(super) fn retire(turn: &PendingTurn) {
    if let (Some(directory), Some(intent)) = (observation_directory(turn), &turn.execution)
        && revoke(directory, intent).is_err()
    {
        tracing::warn!("could not retire managed execution");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::goal_orchestration::model::ExecutionTarget;

    #[test]
    fn managed_execution_fences_old_rooms_and_late_retirement() {
        let dir = std::env::temp_dir().join(format!("akra-fence-{:032x}", rand::random::<u128>()));
        fs::create_dir(&dir).unwrap();
        let mut intent = ExecutionIntent {
            goal: "g".into(),
            plan_version: 1,
            task: "T1".into(),
            generation: 1,
            request: "r1".into(),
            thread: "one".into(),
            scope: "repo".into(),
            target: Some(ExecutionTarget {
                account_id: "a".into(),
                profile_id: "p".into(),
                tool_host_id: "h".into(),
                connector_id: None,
                thread_id: "one".into(),
                conversation_id: None,
            }),
        };
        assert!(issue(&dir, &intent, 1).is_err());
        fs::write(dir.join("active.lock"), "").unwrap();
        fs::write(
            dir.join("managed-v1.json"),
            json!({"version":1,"instance":"a".repeat(64)}).to_string(),
        )
        .unwrap();
        assert!(issue(&dir, &intent, 1).is_err());
        fs::write(
            dir.join("managed-v1.json"),
            json!({"version":1,"instance":"a".repeat(64),"capacityProtocol":1, "queueProtocol":1, "toolPolicy":1, "taskJournal":"b".repeat(64)}).to_string(),
        )
        .unwrap();
        let first = issue(&dir, &intent, 1).unwrap();
        assert!(issue(&dir, &intent, 2).is_err());
        let path = ledger_path(&dir, &stream(&intent));
        let mut before = File::open(&path).unwrap();
        let read = || {
            serde_json::from_slice::<Value>(
                &fs::read(dir.join(format!("execution-{}.json", stream(&intent)))).unwrap(),
            )
            .unwrap()
        };
        let old = read();
        assert_eq!(old["role"], "developer");
        let mut next = intent.clone();
        next.thread = "two".into();
        next.generation += 1;
        next.request = "r2".into();
        assert!(issue(&dir, &next, 3).is_err());
        next.target.as_mut().unwrap().thread_id = next.thread.clone();
        assert_eq!(
            durable_instruction(&intent).unwrap(),
            durable_instruction(&next).unwrap()
        );
        let mut changed = next.clone();
        changed.plan_version += 1;
        assert_ne!(
            durable_instruction(&intent).unwrap(),
            durable_instruction(&changed).unwrap()
        );
        // 쓰다가 멈춘 이전 실행의 조각은 다음 쓰기를 막지 않는다.
        fs::write(path.with_extension("tmp"), "{\"version\"").unwrap();
        let second = issue(&dir, &next, 4).unwrap();
        // 쓰는 도중에 프로세스가 끝나도 장부가 비지 않게, 옛 파일은 그대로 두고 새 파일로 바꾼다.
        let mut kept = String::new();
        before.read_to_string(&mut kept).unwrap();
        assert_eq!(serde_json::from_str::<Value>(&kept).unwrap(), old);
        revoke(&dir, &intent).unwrap();
        assert_ne!(first, second);
        assert_eq!(read()["digest"], digest(&second));
        assert_eq!(read()["work"], old["work"]);
        assert_ne!(read()["target"], old["target"]);
        // A step longer than 30 minutes keeps its code. An older attempt cannot renew it.
        extend(&dir, &next, 25 * 60_000).unwrap();
        extend(&dir, &intent, 26 * 60_000).unwrap();
        assert_eq!(read()["expiresAt"], 55 * 60_000);
        assert_eq!(read()["digest"], digest(&second));
        assert!(issue(&dir, &intent, 5).is_err());
        revoke(&dir, &next).unwrap();
        extend(&dir, &next, 27 * 60_000).unwrap();
        assert!(read()["digest"].is_null());
        assert_eq!(read()["expiresAt"], 0);
        fs::write(dir.join("managed-v1.json"), json!({"version":1,"instance":"a".repeat(64),"capacityProtocol":1,"queueProtocol":1,"toolPolicy":1,"taskJournal":"c".repeat(64)}).to_string()).unwrap();
        next.generation += 1;
        assert!(issue(&dir, &next, 7).is_err());
        // 빈 장부는 이전 실행을 알 수 없다. 처음 실행으로 보지 않는다.
        fs::write(&path, "").unwrap();
        assert!(issue(&dir, &next, 8).is_err());
        intent.target = None;
        assert!(issue(&dir, &intent, 6).is_err());
        fs::remove_dir_all(dir).unwrap();
    }
}
