//! The host owns claims. Preflight never reserves a slot for a chat message.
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

pub(super) fn ready(directory: Option<&Path>, recovery: bool) -> bool {
    let required =
        std::env::var_os("AKRA_MANAGED_EXECUTION").as_deref() == Some(std::ffi::OsStr::new("1"));
    let Some(dir) = directory else {
        return !required;
    };
    let marker = dir.join("managed-v1.json");
    if !required && !marker.exists() && !dir.join("managed-required").exists() {
        return true;
    }
    root()
        .and_then(|path| read(&path, &marker, recovery).ok())
        .unwrap_or(false)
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
