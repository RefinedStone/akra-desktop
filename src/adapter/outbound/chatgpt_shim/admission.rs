//! The host owns claims. Preflight never reserves a slot for a chat message.
pub(super) mod capacity;
#[cfg(all(test, windows))]
mod paired_read_fixture;
use anyhow::{Result, ensure};
use rusqlite::{Connection, OpenFlags};
use serde_json::Value;
use std::{
    fs,
    path::{Path, PathBuf},
    time::Duration,
};

pub(super) fn root() -> Option<PathBuf> {
    std::env::var_os("AKRA_TUNNEL_CAPACITY_DIR")
        .map(PathBuf::from)
        .or_else(|| std::env::home_dir().map(|p| p.join(".akra").join("host-capacity")))
}

pub(super) fn ready(directory: Option<&Path>, recovery: bool, thread: &str) -> bool {
    let required =
        std::env::var_os("AKRA_MANAGED_EXECUTION").as_deref() == Some(std::ffi::OsStr::new("1"));
    let Some(dir) = directory else {
        return !required;
    };
    let marker = dir.join("managed-v1.json");
    if !required && !marker.exists() && !dir.join("managed-required").exists() {
        return true;
    }
    if file_supports_control(&marker) {
        let state = capacity::inspect(directory, thread, chrono::Utc::now().timestamp_millis());
        return state["stopped"] == false && (recovery || state["reason"] == "available");
    }
    root()
        .and_then(|path| read(&path, &marker, recovery).ok())
        .unwrap_or(false)
}

fn file_supports_control(marker: &Path) -> bool {
    fs::symlink_metadata(marker).is_ok_and(|m| m.is_file() && m.len() <= 512)
        && fs::read(marker)
            .ok()
            .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
            .is_some_and(|v| v["capacityControl"] == 1)
}
fn read(path: &Path, marker: &Path, recovery: bool) -> Result<bool> {
    let meta = fs::symlink_metadata(marker)?;
    ensure!(meta.is_file() && meta.len() <= 512, "invalid host marker");
    let host: Value = serde_json::from_slice(&fs::read(marker)?)?;
    ensure!(host["queueProtocol"] == 1, "unsupported host");
    let db =
        Connection::open_with_flags(path.join("slots.sqlite"), OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    db.busy_timeout(Duration::from_millis(50))?;
    let (nonce,stopped,total,managed):(String,bool,u64,u64)=db.query_row(
        "SELECT nonce,stopped,(SELECT count(*) FROM slots),(SELECT count(room) FROM slots) FROM journal JOIN control USING(id) WHERE id=1",[],
        |r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?)))?;
    ensure!(host["queueId"] == nonce, "host queue changed");
    if stopped || recovery {
        return Ok(!stopped);
    }
    let limits = path.join("limits.json");
    if !limits.try_exists()? {
        return Ok(total == 0);
    }
    let meta = fs::symlink_metadata(&limits)?;
    ensure!(meta.is_file() && meta.len() <= 4096, "invalid limits");
    let policy: Value = serde_json::from_slice(&fs::read(limits)?)?;
    Ok(total < policy["total"].as_u64().unwrap_or(1)
        && managed < policy["managed"].as_u64().unwrap_or(1))
}

use crate::domain::goal::{ExecutionIntent, HostEvidence};
use sha2::{Digest, Sha256};

pub(super) fn denial(intent: &ExecutionIntent) -> Option<&'static str> {
    let db = Connection::open_with_flags(
        root()?.join("slots.sqlite"),
        OpenFlags::SQLITE_OPEN_READ_ONLY,
    )
    .ok()?;
    db.busy_timeout(Duration::from_millis(25)).ok()?;
    let key = format!("{:x}", Sha256::digest(&intent.request));
    let reason: String = db
        .query_row(
            "SELECT reason FROM denials WHERE attempt=?1",
            [key],
            |row| row.get(0),
        )
        .ok()?;
    Some(match reason.as_str() {
        "role" => "role",
        "workspace" => "workspace",
        "command" => "command",
        "duplicate" => "duplicate",
        _ => "unsupported",
    })
}

pub(super) fn evidence(directory: Option<&Path>, intent: &ExecutionIntent) -> HostEvidence {
    let required =
        std::env::var_os("AKRA_MANAGED_EXECUTION").as_deref() == Some(std::ffi::OsStr::new("1"));
    let Some(dir) = directory else {
        return if required {
            HostEvidence::Unknown
        } else {
            HostEvidence::Legacy
        };
    };
    let stream = format!(
        "{:x}",
        Sha256::digest(format!("akra-execution-v1/{}", intent.goal))
    );
    let ledger = dir.join(format!("execution-{stream}.json"));
    let marker = dir.join("managed-v1.json");
    if !required && !marker.exists() && !dir.join("managed-required").exists() && !ledger.exists() {
        return HostEvidence::Legacy;
    }
    let attempt = format!("{:x}", Sha256::digest(&intent.request));
    root()
        .and_then(|path| read_evidence(&path, &marker, &ledger, &attempt).ok())
        .unwrap_or(HostEvidence::Unknown)
}

fn read_evidence(path: &Path, marker: &Path, ledger: &Path, attempt: &str) -> Result<HostEvidence> {
    let load = |file: &Path| -> Result<Value> {
        let meta = fs::symlink_metadata(file)?;
        ensure!(meta.is_file() && meta.len() <= 2048, "invalid journal");
        Ok(serde_json::from_slice(&fs::read(file)?)?)
    };
    let grant = load(ledger)?;
    let host = load(marker)?;
    ensure!(
        grant["attempt"] == attempt
            && grant["taskJournal"].is_string()
            && grant["taskJournal"] == host["taskJournal"],
        "foreign journal"
    );
    let db =
        Connection::open_with_flags(path.join("slots.sqlite"), OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    db.busy_timeout(Duration::from_millis(50))?;
    let (nonce,active,receipts):(String,bool,u64)=db.query_row(
        "SELECT nonce,EXISTS(SELECT 1 FROM claims WHERE attempt=?1),(SELECT count(*) FROM exits WHERE attempt=?1) FROM journal WHERE id=1",
        [attempt],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?)))?;
    ensure!(host["queueId"] == nonce, "host replaced");
    Ok(if active {
        HostEvidence::Active
    } else if receipts > 0 {
        HostEvidence::Settled
    } else {
        HostEvidence::Unknown
    })
}

#[test]
fn managed_recovery_requires_matching_terminal_evidence() {
    let dir = std::env::temp_dir().join(format!("reconcile-{:032x}", rand::random::<u128>()));
    fs::create_dir(&dir).unwrap();
    let marker = dir.join("marker");
    let ledger = dir.join("ledger");
    fs::write(&marker, r#"{"taskJournal":"one","queueId":"host"}"#).unwrap();
    fs::write(&ledger, r#"{"taskJournal":"one","attempt":"key"}"#).unwrap();
    let db = Connection::open(dir.join("slots.sqlite")).unwrap();
    db.execute_batch("CREATE TABLE journal(id,nonce); INSERT INTO journal VALUES(1,'host');
      CREATE TABLE claims(attempt); CREATE TABLE exits(attempt); INSERT INTO exits VALUES('foreign')").unwrap();
    let check = || read_evidence(&dir, &marker, &ledger, "key").unwrap();
    assert_eq!(check(), HostEvidence::Unknown);
    db.execute_batch("INSERT INTO claims VALUES('key');INSERT INTO exits VALUES('key')")
        .unwrap();
    assert_eq!(check(), HostEvidence::Active);
    db.execute_batch("DELETE FROM claims").unwrap();
    assert_eq!(check(), HostEvidence::Settled);
    assert!(read_evidence(&dir, &marker, &ledger, "other").is_err());
    db.execute_batch("UPDATE journal SET nonce='new'").unwrap();
    assert!(read_evidence(&dir, &marker, &ledger, "key").is_err());
    drop(db);
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn managed_admission_survives_restart_and_keeps_recovery_observable() {
    let dir = std::env::temp_dir().join(format!("queue-{:032x}", rand::random::<u128>()));
    fs::create_dir(&dir).unwrap();
    let marker = dir.join("managed-v1.json");
    fs::write(&marker, r#"{"queueProtocol":1,"queueId":"host"}"#).unwrap();
    let db = Connection::open(dir.join("slots.sqlite")).unwrap();
    db.execute_batch(
        "CREATE TABLE journal(id,nonce); INSERT INTO journal VALUES(1,'host');
        CREATE TABLE control(id,stopped); INSERT INTO control VALUES(1,0);
        CREATE TABLE slots(room); INSERT INTO slots VALUES('busy');",
    )
    .unwrap();
    assert!(!read(&dir, &marker, false).unwrap());
    assert!(read(&dir, &marker, true).unwrap());
    db.execute_batch("UPDATE control SET stopped=1; DELETE FROM slots")
        .unwrap();
    assert!(!read(&dir, &marker, true).unwrap());
    db.execute_batch("UPDATE control SET stopped=0").unwrap();
    assert!(read(&dir, &marker, false).unwrap());
    db.execute_batch("UPDATE journal SET nonce='other'")
        .unwrap();
    assert!(read(&dir, &marker, false).is_err());
    drop(db);
    fs::remove_dir_all(dir).unwrap();
}
