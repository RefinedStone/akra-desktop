//! Local host queue control. Only aggregated counts and a revision token cross IPC.
use super::*;
use rusqlite::OptionalExtension;
use serde_json::json;

fn file(path: &Path, max: u64) -> Result<Value> {
    let meta = fs::symlink_metadata(path)?;
    ensure!(meta.is_file() && meta.len() <= max, "호스트 설정 확인 필요");
    Ok(serde_json::from_slice(&fs::read(path)?)?)
}

fn checked(n: &Value) -> Result<u64> {
    n.as_u64()
        .filter(|v| (1..=1024).contains(v))
        .ok_or_else(|| anyhow::anyhow!("한도는 1~1024 사이의 정수입니다"))
}

fn meter(root: &Path, now: i64) -> Option<u64> {
    let sample = file(&root.join("outside.json"), 2048).ok()?;
    let age = now.checked_sub(sample["at"].as_i64()?)?;
    sample["active"]
        .as_u64()
        .filter(|n| *n <= 1024 && (0..=30_000).contains(&age))
}

fn open(root: &Path, write: bool) -> Result<Connection> {
    let path = root.join("slots.sqlite");
    ensure!(
        fs::symlink_metadata(&path)?.is_file(),
        "호스트 저장소 확인 필요"
    );
    let db = Connection::open_with_flags(
        path,
        if write {
            OpenFlags::SQLITE_OPEN_READ_WRITE
        } else {
            OpenFlags::SQLITE_OPEN_READ_ONLY
        },
    )?;
    db.busy_timeout(Duration::from_millis(if write { 250 } else { 25 }))?;
    Ok(db)
}

fn identity(db: &Connection, marker: &Path) -> Result<(String, bool, u64)> {
    let host = file(marker, 512)?;
    let (nonce, stopped, revision): (String, bool, u64) = db.query_row(
        "SELECT nonce,stopped,revision FROM journal JOIN control USING(id) WHERE id=1",
        [],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    )?;
    ensure!(
        host["queueProtocol"] == 1 && host["capacityControl"] == 1 && host["queueId"] == nonce,
        "호스트 변경 · 다시 확인하세요"
    );
    let token = format!(
        "{:x}",
        Sha256::digest(format!("{}:{nonce}", host["instance"]))
    );
    Ok((token, stopped, revision))
}

pub(super) fn status(root: &Path, marker: &Path, thread: &str, now: i64) -> Result<Value> {
    let mut db = open(root, false)?;
    let tx = db.transaction()?;
    let (token, stopped, revision) = identity(&tx, marker)?;
    let config = root.join("limits.json");
    let policy = if config.try_exists()? {
        file(&config, 4096)?
    } else {
        json!({})
    };
    ensure!(policy.is_object(), "한도 설정 확인 필요");
    let limits: Option<(u64, u64, u64)> = tx
        .query_row(
            "SELECT room,managed,total FROM capacity_override WHERE id=1",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    let limit = |key: &str| {
        if policy[key].is_null() {
            Ok(1)
        } else {
            checked(&policy[key])
        }
    };
    let (room, managed, total) = match limits {
        Some(v) => v,
        None => (limit("room")?, limit("managed")?, limit("total")?),
    };
    let digest = format!("{:x}", Sha256::digest(thread));
    let (slots,ade,local,waiting,own):(u64,u64,u64,u64,bool)=tx.query_row(
       "SELECT count(*),count(room),count(CASE WHEN room=?1 THEN 1 END),
          (SELECT count(*) FROM waiting WHERE expires>?2),EXISTS(SELECT 1 FROM waiting WHERE room=?1 AND expires>?2) FROM slots",
       rusqlite::params![digest,now],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?)))?;
    let outside = if policy["outsideMeter"] == true {
        meter(root, now)
    } else {
        Some(0)
    };
    let used = slots + outside.unwrap_or_default();
    let reason = if stopped {
        "stopped"
    } else if outside.is_none() {
        "stale"
    } else if used >= total && used > ade {
        "external"
    } else if local >= room {
        "room"
    } else if ade >= managed {
        "managed"
    } else if used >= total {
        "full"
    } else if own {
        "waiting"
    } else {
        "available"
    };
    Ok(
        json!({"token":token,"revision":revision,"stopped":stopped,"override":limits.is_some(),
     "room":room,"managed":managed,"total":total,"local":local,"ade":ade,"used":outside.map(|_|used),"external":outside.map(|_|used-ade),"meterStale":outside.is_none(),
     "waiting":waiting,"own":own,"reason":reason,"meter":policy["outsideMeter"]==true}),
    )
}

fn update(root: &Path, marker: &Path, p: &Value) -> Result<()> {
    let mut db = open(root, true)?;
    let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let (token, stopped, rev) = identity(&tx, marker)?;
    ensure!(
        p["confirmed"] == true && p["token"] == token && p["hostRevision"] == rev,
        "다른 창에서 변경됐습니다. 호스트 상태를 다시 확인하세요."
    );
    let stop = match p["operation"].as_str() {
        Some("stop") => true,
        Some("resume") if stopped => false,
        Some("limits") => {
            let (n, m, t) = (
                checked(&p["room"])?,
                checked(&p["managed"])?,
                checked(&p["total"])?,
            );
            ensure!(
                n <= m && m <= t,
                "대화 ≤ ADE ≤ 호스트 순서로 한도를 지정하세요"
            );
            tx.execute("INSERT OR REPLACE INTO capacity_override(id,room,managed,total) VALUES(1,?1,?2,?3)",[n,m,t])?;
            stopped
        }
        Some("reset") => {
            tx.execute("DELETE FROM capacity_override WHERE id=1", [])?;
            stopped
        }
        _ => anyhow::bail!("호스트 제어 요청 확인 필요"),
    };
    ensure!(
        tx.execute(
            "UPDATE control SET stopped=?1, revision=revision+1 WHERE id=1 AND revision=?2",
            rusqlite::params![stop, rev]
        )? == 1,
        "호스트 변경"
    );
    tx.commit()?;
    Ok(())
}

pub(in crate::adapter::outbound::chatgpt_shim) fn inspect(
    dir: Option<&Path>,
    thread: &str,
    now: i64,
) -> Value {
    let Some(dir) = dir else {
        return json!({"reason":"unsupported"});
    };
    let marker = dir.join("managed-v1.json");
    if !marker.exists()
        && !dir.join("managed-required").exists()
        && std::env::var_os("AKRA_MANAGED_EXECUTION").is_none()
    {
        return json!({"reason":"legacy"});
    }
    root()
        .and_then(|r| status(&r, &marker, thread, now).ok())
        .unwrap_or_else(|| json!({"reason":"unavailable"}))
}
pub(in crate::adapter::outbound::chatgpt_shim) fn change(dir: &Path, p: &Value) -> Result<()> {
    let r = root().ok_or_else(|| anyhow::anyhow!("호스트 확인 필요"))?;
    update(&r, &dir.join("managed-v1.json"), p)
}

#[test]
fn managed_capacity_stop_race_meter_and_restart() {
    let dir = std::env::temp_dir().join(format!("capacity-{:032x}", rand::random::<u128>()));
    fs::create_dir(&dir).unwrap();
    let marker = dir.join("managed-v1.json");
    fs::write(
        &marker,
        r#"{"queueProtocol":1,"queueId":"test","capacityControl":1,"instance":"a"}"#,
    )
    .unwrap();
    let db = Connection::open(dir.join("slots.sqlite")).unwrap();
    db.execute_batch(
        "CREATE TABLE journal(id,nonce); INSERT INTO journal VALUES(1,'test');
      CREATE TABLE control(id,stopped,revision); INSERT INTO control VALUES(1,0,0);
      CREATE TABLE slots(room); INSERT INTO slots VALUES('other');
      CREATE TABLE waiting(room,expires); INSERT INTO waiting VALUES('other',999);
      CREATE TABLE capacity_override(id INTEGER PRIMARY KEY,room,managed,total);",
    )
    .unwrap();
    let read = || status(&dir, &marker, "mine", 100).unwrap();
    let view = read();
    let mut req =
        json!({"confirmed":true,"operation":"stop","hostRevision":0,"token":view["token"]});
    update(&dir, &marker, &req).unwrap();
    assert_eq!(read()["reason"], "stopped");
    req["operation"] = json!("resume");
    assert!(update(&dir, &marker, &req).is_err());
    assert_eq!(read()["ade"], 1);
    assert_eq!(read()["waiting"], 1);
    assert!(!read().to_string().contains("other"));
    req["hostRevision"] = json!(1);
    update(&dir, &marker, &req).unwrap();
    let mut limits = json!({"confirmed":true,"operation":"limits","hostRevision":2,"token":view["token"],"room":3,"managed":2,"total":4});
    assert!(update(&dir, &marker, &limits).is_err());
    limits["room"] = json!(2);
    update(&dir, &marker, &limits).unwrap();
    assert_eq!(read()["total"], 4);
    fs::write(dir.join("limits.json"), r#"{"outsideMeter":true}"#).unwrap();
    assert_eq!(read()["reason"], "stale");
    db.execute_batch("UPDATE control SET stopped=1").unwrap();
    let held = read();
    assert_eq!(held["reason"], "stopped");
    assert_eq!(held["meterStale"], true);
    assert!(held["used"].is_null() && held["external"].is_null());
    assert_eq!(held["ade"], 1);
    db.execute_batch("UPDATE control SET stopped=0").unwrap();
    fs::write(dir.join("outside.json"), r#"{"at":99,"active":5}"#).unwrap();
    assert_eq!(read()["reason"], "external");
    assert_eq!(read()["external"], 5);
    limits["hostRevision"] = json!(3);
    limits["operation"] = json!("reset");
    update(&dir, &marker, &limits).unwrap();
    assert_eq!(read()["room"], 1);
    drop(db);
    fs::remove_dir_all(dir).unwrap();
}
