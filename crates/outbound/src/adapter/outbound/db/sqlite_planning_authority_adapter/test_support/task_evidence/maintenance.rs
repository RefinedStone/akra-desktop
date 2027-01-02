//! 오래된 증거를 비우는 시험이 같이 쓰는 값과 읽기이다.
use super::*;

pub const OLD: &str = "2001-01-01T00:00:00Z";

pub fn originals(f: &Fixture) -> Vec<(String, String)> {
    let db = authority_connection(&f.workspace);
    let mut statement = db
        .prepare(
            "SELECT event_id,payload_json FROM task_evidence_events ORDER BY evidence_revision",
        )
        .unwrap();
    statement
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
        .unwrap()
        .collect::<rusqlite::Result<Vec<_>>>()
        .unwrap()
}
