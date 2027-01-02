//! The repository's private, independent text delegation ledger.

use std::path::PathBuf;
use std::time::Duration;

use anyhow::{Result, bail, ensure};
use rand::{RngCore, rngs::OsRng};
use rusqlite::{Connection, OpenFlags, OptionalExtension, TransactionBehavior, params};
use sha2::{Digest, Sha256};

use crate::application::port::outbound::delegation_store_port::{
    DelegationStorePort, DelegationUsageProjection, Job, SubmissionContext, UnsentCancel,
};
use crate::domain::delegation::policy::{DEFAULT_DEADLINE_MS, DOT_ROOM, Route};
use crate::domain::delegation::usage::UsageChange;
use crate::domain::delegation::{
    ChatSession, Delegation, DelegationListFilter, DelegationParentCallback, Delivery, DotSettings,
    EndReason, Evidence, EvidenceSource, MAX_DELEGATION_DEPTH, MyTurn, Phase, State, can_fall_back,
    instruction_preview,
};

const DAY_MS: i64 = 86_400_000;

const FILE_NAME: &str = "delegations.sqlite3";

#[derive(Clone)]
pub struct DelegationStore(PathBuf);

impl DelegationStore {
    pub fn new(runtime: PathBuf) -> Self {
        Self(runtime.join(FILE_NAME))
    }

    pub fn exists(&self) -> bool {
        self.0.exists()
    }

    fn open(&self) -> Result<Connection> {
        let db = Connection::open_with_flags(
            &self.0,
            OpenFlags::SQLITE_OPEN_READ_WRITE
                | OpenFlags::SQLITE_OPEN_CREATE
                | OpenFlags::SQLITE_OPEN_NOFOLLOW,
        )?;
        db.busy_timeout(Duration::from_secs(2))?;
        db.execute_batch(
            "CREATE TABLE IF NOT EXISTS delegation (
                id TEXT PRIMARY KEY NOT NULL,
                request_key TEXT UNIQUE NOT NULL,
                instruction TEXT NOT NULL,
                view TEXT NOT NULL,
                active INTEGER NOT NULL,
                stop_pending INTEGER NOT NULL DEFAULT 0,
                result TEXT
            );
            CREATE TABLE IF NOT EXISTS delegation_route (
                id TEXT PRIMARY KEY NOT NULL,
                route TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS delegation_account (
                id TEXT PRIMARY KEY NOT NULL,
                digest BLOB NOT NULL
            );
            CREATE TABLE IF NOT EXISTS delegation_circuit (
                backend TEXT PRIMARY KEY NOT NULL,
                until_ms INTEGER,
                failures INTEGER NOT NULL
            );
            CREATE TABLE IF NOT EXISTS delegation_callback (
                id TEXT PRIMARY KEY NOT NULL,
                digest BLOB NOT NULL
            );
            CREATE TABLE IF NOT EXISTS delegation_retry (
                request_key TEXT PRIMARY KEY NOT NULL,
                original_id TEXT NOT NULL,
                new_id TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS delegation_event (
                sequence INTEGER PRIMARY KEY,
                id TEXT NOT NULL,
                event TEXT NOT NULL,
                at INTEGER NOT NULL,
                detail TEXT NOT NULL
            );
            CREATE INDEX IF NOT EXISTS delegation_source_thread
                ON delegation(json_extract(view, '$.source_thread_id'));",
        )?;
        Ok(db)
    }

    fn callback(
        &self,
        id: &str,
        token: &str,
        body: &str,
        is_result: bool,
    ) -> Result<Option<Delegation>> {
        ensure!(
            !body.trim().is_empty() && body.len() <= if is_result { 1_048_576 } else { 65_536 },
            "invalid callback body length"
        );
        let mut db = self.open()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let current: Option<(String, Vec<u8>)> = tx
            .query_row(
                "SELECT d.view, c.digest FROM delegation d JOIN delegation_callback c ON c.id = d.id
                 WHERE d.id = ?1 AND d.active = 1",
                [id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        let Some((view, expected)) = current else {
            return Ok(None);
        };
        if !callback_matches(token, &expected) {
            return Ok(None);
        }
        let now = now_ms();
        let mut view: Delegation = serde_json::from_str(&view)?;
        if now >= view.effective_deadline() || view.state == State::Queued {
            return Ok(None);
        }
        let phase = if is_result {
            Phase::Complete
        } else {
            Phase::Working
        };
        view.apply_observation(Delivery::Observed, phase);
        view.last_progress_at = Some(now);
        view.updated_at = now.max(view.updated_at.saturating_add(1));
        if let Some(attempt) = view.attempts.last_mut() {
            attempt.record(Evidence {
                source: EvidenceSource::Callback,
                at: now,
                delivery: Delivery::Observed,
                phase,
            });
        }
        if is_result {
            view.state = State::Succeeded;
            view.reason = None;
            tx.execute("DELETE FROM delegation_callback WHERE id = ?1", [id])?;
            if let Some(attempt) = view.attempts.last() {
                reset_failures(&tx, &attempt.backend)?;
            }
        }
        tx.execute(
            "UPDATE delegation SET view = ?2, active = ?3, result = ?4 WHERE id = ?1",
            params![
                id,
                serde_json::to_string(&view)?,
                !is_result,
                is_result.then_some(body)
            ],
        )?;
        record(
            &tx,
            id,
            if is_result {
                "delegation_succeeded"
            } else {
                "delegation_checkpointed"
            },
            now,
            fingerprint(body),
        )?;
        tx.commit()?;
        Ok(Some(view))
    }
}

impl DelegationStorePort for DelegationStore {
    fn submit_task_session(
        &self,
        key: &str,
        instruction: &str,
        caller: &str,
        route: Result<Route>,
        session: ChatSession,
        context: SubmissionContext<'_>,
    ) -> Result<Delegation> {
        let SubmissionContext {
            account_digest,
            task_id,
            parent_callback,
            source_thread_id,
            backend_kind,
            dot_settings,
            expected_dot_target,
            origin,
        } = context;
        ensure!(
            (dot_settings.is_none() && expected_dot_target.is_none())
                || backend_kind == Some(DOT_ROOM),
            "dot_settings needs the dot_room backend"
        );
        if let Some(task_id) = task_id {
            crate::domain::planning::evidence::validate_evidence_identifier(task_id)
                .map_err(anyhow::Error::msg)?;
        }
        if let Some(thread) = source_thread_id {
            ensure!(
                !thread.is_empty()
                    && thread.len() <= 128
                    && thread
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_')),
                "invalid source_thread_id"
            );
        }
        if key.trim().is_empty() || key.len() > 128 {
            bail!("idempotency_key must contain 1 to 128 bytes");
        }
        if instruction.trim().is_empty() || instruction.len() > 262_144 {
            bail!("invalid delegation instruction length");
        }
        let mut db = self.open()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        // Authenticate lineage before checking the request key or allocating a job.
        let lineage = match parent_callback {
            Some(callback) => verify_parent(&tx, callback)?,
            None => Lineage::default(),
        };
        let existing = tx
            .query_row(
                "SELECT instruction, view FROM delegation WHERE request_key = ?1",
                [key],
                |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
            )
            .optional()?;
        if let Some((original, view)) = existing {
            let existing: Delegation = serde_json::from_str(&view)?;
            let stored_route = load_route(&tx, &existing.id)?;
            let other_backend = backend_kind.is_some_and(|kind| {
                stored_route
                    .backends
                    .iter()
                    .any(|backend| backend.kind != kind)
            });
            let stored_dot = stored_route
                .backends
                .iter()
                .find_map(|backend| backend.dot.as_ref());
            if original != instruction
                || existing.session != session
                || existing.task_id.as_deref() != task_id
                || existing.source_thread_id.as_deref() != source_thread_id
                || existing.parent_id != lineage.parent_id
                || existing.depth != lineage.depth
                || other_backend
                || !same_dot_settings(dot_settings, stored_dot, existing.dot_settings.as_ref())
            {
                bail!("idempotency_key already belongs to another delegation request");
            }
            return Ok(existing);
        }
        let mut route = route?;
        ensure!(session.valid(), "invalid ChatGPT conversation URL");
        if session.selected_url().is_some() {
            ensure!(account_digest.is_some(), "chat_account_unknown");
            route
                .backends
                .retain(|backend| backend.kind == crate::domain::delegation::policy::CHAT);
            ensure!(!route.backends.is_empty(), "chat_route_unavailable");
        }
        // 고른 종류에만 보낸다. 그 종류가 경로에 없으면 다른 백엔드로 보내지 않고 거절한다.
        if let Some(kind) = backend_kind {
            route.backends.retain(|backend| backend.kind == kind);
            ensure!(!route.backends.is_empty(), "backend_not_in_route");
        }
        ensure!(
            route.requires_defensive_isolation || instruction.len() <= 65_536,
            "instruction must contain 1 to 65536 bytes"
        );
        let dot = route
            .backends
            .iter()
            .find_map(|backend| backend.dot.as_ref());
        // 사람이 본 dot 과 접수 때의 dot 이 다르면 아무것도 넣지 않는다 (plan 45 §5.2).
        ensure!(
            expected_dot_target
                .is_none_or(|expected| dot.is_some_and(|dot| dot.target_version() == expected)),
            "dot_target_changed"
        );
        // dot 경로에는 늘 고른 값을 남긴다: 빈 칸은 접수 때의 기본값이다 (plan 45 §5.4).
        let dot_settings = dot
            .map(|dot| dot.resolve(dot_settings.unwrap_or(&DotSettings::default())))
            .transpose()?;
        let view = insert(
            &tx,
            key,
            instruction,
            caller,
            &route,
            session,
            InsertContext {
                account_digest,
                task_id,
                lineage,
                source_thread_id,
                dot_settings,
                origin,
            },
        )?;
        tx.commit()?;
        Ok(view)
    }

    fn task_usage(&self, task_id: &str) -> Result<DelegationUsageProjection> {
        if !self.exists() {
            return Ok(DelegationUsageProjection {
                delegations: Vec::new(),
                unlinked: 0,
                truncated: false,
            });
        }
        let db = Connection::open_with_flags(
            &self.0,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NOFOLLOW,
        )?;
        db.busy_timeout(Duration::from_secs(2))?;
        let unlinked: u64 = db.query_row(
            "SELECT count(*) FROM delegation WHERE json_extract(view,'$.task_id') IS NULL",
            [],
            |row| row.get(0),
        )?;
        let mut statement = db.prepare(
            "SELECT view FROM delegation
            WHERE json_extract(view,'$.task_id')=?1 ORDER BY rowid LIMIT 4097",
        )?;
        let mut delegations = statement
            .query_map([task_id], |row| row.get::<_, String>(0))?
            .map(|row| Ok(serde_json::from_str::<Delegation>(&row?)?))
            .collect::<Result<Vec<_>>>()?;
        let truncated = delegations.len() > 4096;
        delegations.truncate(4096);
        Ok(DelegationUsageProjection {
            delegations,
            unlinked,
            truncated,
        })
    }

    fn find(&self, id: &str) -> Result<Option<Delegation>> {
        let view: Option<String> = self
            .open()?
            .query_row("SELECT view FROM delegation WHERE id = ?1", [id], |row| {
                row.get(0)
            })
            .optional()?;
        view.map(|value| serde_json::from_str(&value).map_err(Into::into))
            .transpose()
    }

    fn result(&self, id: &str) -> Result<Option<String>> {
        Ok(self
            .open()?
            .query_row("SELECT result FROM delegation WHERE id = ?1", [id], |row| {
                row.get::<_, Option<String>>(0)
            })
            .optional()?
            .flatten())
    }

    fn list_filtered(&self, filter: &DelegationListFilter) -> Result<Vec<Delegation>> {
        let db = self.open()?;
        // 옛 일은 위임 값에 접수 백엔드가 없다. 그때는 묶은 경로의 첫 백엔드 종류이고, 경로 행도 없으면 기본 경로의 첫
        // 종류이다: 목록이 보이는 값 (`project`) 과 같다.
        let mut query = db.prepare(
            "SELECT view, stop_pending, substr(instruction, 1, ?4) FROM delegation
             WHERE (?1 IS NULL OR json_extract(view, '$.source_thread_id') = ?1)
               AND (?2 IS NULL OR coalesce(json_extract(view, '$.requested_backend'),
                    (SELECT json_extract(r.route, '$.backends[0].kind') FROM delegation_route r
                     WHERE r.id = delegation.id), ?5) = ?2)
               AND (?3 IS NULL OR rowid < (SELECT p.rowid FROM delegation p WHERE p.id = ?3))
             ORDER BY rowid DESC LIMIT 100",
        )?;
        let default_backend = Route::default()
            .backends
            .first()
            .map(|backend| backend.kind.clone());
        query
            .query_map(
                params![
                    filter.source_thread_id,
                    filter.backend,
                    filter.before_id,
                    crate::domain::delegation::INSTRUCTION_PREVIEW_CHARS as i64,
                    default_backend
                ],
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get(1)?,
                        row.get::<_, String>(2)?,
                    ))
                },
            )?
            .map(|row| {
                let (view, stop_pending, preview) = row?;
                let mut view = project(&db, &view, stop_pending)?;
                view.instruction_preview.get_or_insert(preview);
                Ok(view)
            })
            .collect()
    }

    fn revision(&self) -> Result<i64> {
        if !self.exists() {
            return Ok(0);
        }
        let db = Connection::open_with_flags(
            &self.0,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NOFOLLOW,
        )?;
        db.busy_timeout(Duration::from_secs(2))?;
        Ok(db.query_row(
            "SELECT coalesce(max(sequence), 0) FROM delegation_event",
            [],
            |row| row.get(0),
        )?)
    }

    fn detail(&self, id: &str) -> Result<Option<Delegation>> {
        let db = self.open()?;
        let row: Option<(String, bool)> = db
            .query_row(
                "SELECT view, stop_pending FROM delegation WHERE id = ?1",
                [id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        row.map(|(view, stop_pending)| project(&db, &view, stop_pending))
            .transpose()
    }

    fn my_turn(&self) -> Result<Vec<MyTurn>> {
        let db = self.open()?;
        let mut query = db.prepare(
            "SELECT id, coalesce(json_extract(view, '$.reason'), 'outcome_unknown')
             FROM delegation WHERE active = 1 AND json_extract(view, '$.state') = 'awaiting_human'
             ORDER BY rowid DESC LIMIT 100",
        )?;
        Ok(query
            .query_map([], |row| {
                Ok(MyTurn {
                    id: row.get(0)?,
                    reason: row.get(1)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?)
    }

    fn active(&self) -> Result<Vec<Job>> {
        // The poller and idle probe must never recreate a missing tracked ledger as empty.
        let db = Connection::open_with_flags(
            &self.0,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NOFOLLOW,
        )?;
        db.busy_timeout(Duration::from_secs(2))?;
        let mut query = db.prepare(
            "SELECT d.view, d.instruction, d.stop_pending, r.route, a.digest
             FROM delegation d LEFT JOIN delegation_route r ON d.id = r.id
             LEFT JOIN delegation_account a ON d.id = a.id
             WHERE d.active = 1 OR d.stop_pending = 1 ORDER BY d.stop_pending DESC, d.rowid",
        )?;
        query
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get::<_, Option<String>>(3)?,
                    row.get(4)?,
                ))
            })?
            .map(|row| {
                let (view, instruction, stop_pending, route, account_digest) = row?;
                Ok(Job {
                    view: serde_json::from_str(&view)?,
                    instruction,
                    stop_pending,
                    account_digest,
                    route: route
                        .as_deref()
                        .map(serde_json::from_str)
                        .transpose()?
                        .unwrap_or_default(),
                })
            })
            .collect()
    }

    /// Persist a state transition before its external effect. A stale observation cannot
    /// overwrite cancellation, even when a cancellation and an RPC response race.
    fn update(
        &self,
        old: &Delegation,
        next: &mut Delegation,
        result: Option<&str>,
        stop_pending: bool,
    ) -> Result<bool> {
        let mut db = self.open()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        ensure!(
            next.task_id == old.task_id,
            "delegation task identity cannot change"
        );
        ensure!(
            next.parent_id == old.parent_id && next.depth == old.depth,
            "delegation lineage cannot change"
        );
        let stored_view: Option<String> = tx
            .query_row(
                "SELECT view FROM delegation WHERE id = ?1",
                [&old.id],
                |row| row.get(0),
            )
            .optional()?;
        let Some(stored_view) = stored_view else {
            return Ok(false);
        };
        // Decode legacy rows with current defaults, but use their original bytes
        // in the write predicate. Re-encoding `old` can add fields absent on disk.
        if serde_json::from_str::<Delegation>(&stored_view)? != *old {
            return Ok(false);
        }
        if old == next && result.is_none() && !stop_pending {
            return Ok(true);
        }
        next.updated_at = now_ms().max(old.updated_at.saturating_add(1));
        if old.state == State::Queued
            && next.state == State::Dispatching
            && let Some(attempt) = next.attempts.last()
        {
            if now_ms() >= old.effective_deadline() {
                return Ok(false);
            }
            let route = load_route(&tx, &old.id)?;
            let limit = route
                .backends
                .iter()
                .find(|backend| backend.name == attempt.backend)
                .map_or(0, |backend| backend.max_concurrent);
            if running(&tx, &attempt.backend, &attempt.backend_kind)? >= limit
                || circuit_until(&tx, &attempt.backend)?.is_some_and(|until| now_ms() < until)
            {
                return Ok(false);
            }
        }
        let rows = tx.execute(
            "UPDATE delegation SET view = ?2, active = ?3, result = ?4, stop_pending = ?5
             WHERE id = ?1 AND view = ?6",
            params![
                old.id,
                serde_json::to_string(next)?,
                !next.state.terminal(),
                result,
                stop_pending,
                stored_view,
            ],
        )?;
        if rows == 1 {
            if old.state == State::Queued
                && next.state == State::Dispatching
                && let Some(attempt) = next.attempts.last()
            {
                record(
                    &tx,
                    &old.id,
                    "backend_started",
                    next.updated_at,
                    serde_json::Value::String(attempt.backend_kind.clone()),
                )?;
            }
            if next.state != old.state {
                record(
                    &tx,
                    &old.id,
                    match next.state {
                        State::Queued => "delegation_queued",
                        State::Dispatching => "delegation_dispatching",
                        State::Running => "delegation_running",
                        State::Interrupted => "delegation_interrupted",
                        State::AwaitingHuman => "delegation_awaiting_human",
                        State::Succeeded => "delegation_succeeded",
                        State::Failed => "delegation_failed",
                        State::Cancelled => "delegation_cancelled",
                        State::Expired => "delegation_expired",
                    },
                    next.updated_at,
                    result.map_or(serde_json::Value::Null, fingerprint),
                )?;
            }
            for fallback in next.fallbacks.iter().skip(old.fallbacks.len()) {
                record(
                    &tx,
                    &old.id,
                    "delegation_fell_back",
                    fallback.at,
                    serde_json::to_value(fallback)?,
                )?;
            }
            if next.state.terminal() || next.state == State::Queued {
                tx.execute("DELETE FROM delegation_callback WHERE id = ?1", [&old.id])?;
            }
            if let Some(attempt) = next.attempts.last()
                && !old
                    .attempts
                    .last()
                    .is_some_and(|last| last.id == attempt.id && last.reason == attempt.reason)
            {
                match attempt.reason {
                    Some(EndReason::Quota) => {
                        let until = attempt.retry_at.unwrap_or_else(|| now_ms() + 60_000);
                        tx.execute(
                            "INSERT INTO delegation_circuit VALUES (?1, ?2, 0)
                             ON CONFLICT(backend) DO UPDATE SET until_ms = max(coalesce(until_ms, 0), excluded.until_ms), failures = 0",
                            params![attempt.backend, until],
                        )?;
                    }
                    Some(EndReason::Transient) => {
                        tx.execute(
                            "INSERT INTO delegation_circuit VALUES (?1, NULL, 1)
                             ON CONFLICT(backend) DO UPDATE SET failures = failures + 1,
                             until_ms = CASE WHEN failures >= 2 THEN max(coalesce(until_ms, 0), ?2) ELSE until_ms END",
                            params![attempt.backend, now_ms() + 300_000],
                        )?;
                    }
                    _ => {}
                }
            }
            if next.state == State::Succeeded
                && let Some(attempt) = next.attempts.last()
            {
                reset_failures(&tx, &attempt.backend)?;
            }
        }
        tx.commit()?;
        Ok(rows == 1)
    }

    fn cancel(&self, id: &str) -> Result<Option<Delegation>> {
        loop {
            let Some(old) = self.find(id)? else {
                return Ok(None);
            };
            if old.state.terminal() {
                return Ok(Some(old));
            }
            let mut next = old.clone();
            next.state = State::Cancelled;
            next.reason = None;
            if self.update(&old, &mut next, None, old.state != State::Queued)? {
                return Ok(Some(next));
            }
        }
    }

    fn cancel_unsent(&self, id: &str) -> Result<Option<UnsentCancel>> {
        // 보내기의 예약 (`queued` 에서 `dispatching`) 과 같은 비교 교체이다. 예약이 먼저 쓰이면 다시 읽고 거절한다.
        loop {
            let Some(old) = self.find(id)? else {
                return Ok(None);
            };
            let unsent = old.delivery == Delivery::NotSent
                && matches!(old.state, State::Queued | State::AwaitingHuman);
            if !unsent {
                return Ok(Some(UnsentCancel::AlreadySent(old)));
            }
            let mut next = old.clone();
            next.state = State::Cancelled;
            next.reason = None;
            if self.update(&old, &mut next, None, false)? {
                return Ok(Some(UnsentCancel::Cancelled(next)));
            }
        }
    }

    fn take_stop(&self, id: &str) -> Result<bool> {
        let mut db = self.open()?;
        let tx = db.transaction()?;
        let taken = tx.execute(
            "UPDATE delegation SET stop_pending = 0 WHERE id = ?1 AND stop_pending = 1",
            [id],
        )? == 1;
        // 목록의 `can_retry` 가 바뀐다. 기록을 남겨 장부의 판 (`revision`) 이 움직이게 한다.
        if taken {
            record(&tx, id, "stop_taken", now_ms(), serde_json::json!({}))?;
        }
        tx.commit()?;
        Ok(taken)
    }

    fn running(&self, backend: &str, kind: &str) -> Result<u32> {
        running(&self.open()?, backend, kind)
    }

    fn circuit_until(&self, backend: &str) -> Result<Option<i64>> {
        circuit_until(&self.open()?, backend)
    }

    fn record_dot_usage(
        &self,
        id: &str,
        backend: &str,
        change: UsageChange,
        at: i64,
    ) -> Result<()> {
        let mut db = self.open()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let points = match change {
            UsageChange::Points(points) => Some(points),
            UsageChange::Unknown => None,
        };
        record(
            &tx,
            id,
            "dot_usage",
            at,
            serde_json::json!({ "backend": backend, "points": points }),
        )?;
        // 위임 기록에도 둔다: Desktop 의 카드가 그 위임의 변화를 읽는다. 끝난 위임이므로 다른 쓰기와 겹치지 않는다.
        tx.execute(
            "UPDATE delegation SET view = json_set(view, '$.dot_usage', json(?2)) WHERE id = ?1",
            params![id, serde_json::json!({ "points": points }).to_string()],
        )?;
        tx.commit()?;
        Ok(())
    }

    fn issue_callback_capability(&self, id: &str) -> Result<Option<String>> {
        let mut random = [0_u8; 32];
        OsRng
            .try_fill_bytes(&mut random)
            .map_err(|_| anyhow::anyhow!("callback entropy unavailable"))?;
        let token: String = random.iter().map(|byte| format!("{byte:02x}")).collect();
        let digest = Sha256::digest(token.as_bytes());
        let inserted = self.open()?.execute(
            "INSERT OR IGNORE INTO delegation_callback SELECT id, ?2 FROM delegation
             WHERE id = ?1 AND active = 1 AND json_extract(view, '$.state') = 'dispatching'
             AND COALESCE(json_extract(view, '$.deadline'), json_extract(view, '$.created_at') + ?4) > ?3",
            params![id, digest.as_slice(), now_ms(), crate::domain::delegation::policy::DEFAULT_DEADLINE_MS],
        )?;
        Ok((inserted == 1).then_some(token))
    }

    fn checkpoint(&self, id: &str, token: &str, message: &str) -> Result<Option<Delegation>> {
        self.callback(id, token, message, false)
    }

    fn report(&self, id: &str, token: &str, result: &str) -> Result<Option<Delegation>> {
        self.callback(id, token, result, true)
    }

    fn retry(&self, id: &str, key: &str) -> Result<Option<Delegation>> {
        ensure!(
            !key.trim().is_empty() && key.len() <= 128,
            "invalid retry idempotency key"
        );
        let mut db = self.open()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let existing: Option<(String, String)> = tx.query_row(
            "SELECT r.original_id, d.view FROM delegation_retry r JOIN delegation d ON r.new_id = d.id
             WHERE r.request_key = ?1", [key], |row| Ok((row.get(0)?, row.get(1)?))
        ).optional()?;
        if let Some((original, view)) = existing {
            ensure!(
                original == id,
                "retry key already belongs to another delegation"
            );
            return Ok(Some(serde_json::from_str(&view)?));
        }
        let original: Option<(String, String, bool)> = tx
            .query_row(
                "SELECT view, instruction, stop_pending FROM delegation WHERE id = ?1",
                [id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .optional()?;
        let Some((view, instruction, stop_pending)) = original else {
            return Ok(None);
        };
        let view: Delegation = serde_json::from_str(&view)?;
        let route = load_route(&tx, id)?;
        ensure!(
            can_retry(&view, &route, stop_pending),
            "delegation cannot be retried safely"
        );
        let account_digest: Option<Vec<u8>> = tx
            .query_row(
                "SELECT digest FROM delegation_account WHERE id = ?1",
                [id],
                |row| row.get(0),
            )
            .optional()?;
        let internal_key: String =
            tx.query_row("SELECT 'retry:' || lower(hex(randomblob(32)))", [], |row| {
                row.get(0)
            })?;
        let next = insert(
            &tx,
            &internal_key,
            &instruction,
            &view.caller,
            &route,
            view.session,
            InsertContext {
                account_digest: account_digest.as_deref(),
                task_id: view.task_id.as_deref(),
                lineage: Lineage {
                    parent_id: view.parent_id,
                    depth: view.depth,
                },
                source_thread_id: view.source_thread_id.as_deref(),
                dot_settings: view.dot_settings,
                origin: view.origin,
            },
        )?;
        tx.execute(
            "INSERT INTO delegation_retry VALUES (?1, ?2, ?3)",
            params![key, id, next.id],
        )?;
        tx.commit()?;
        Ok(Some(next))
    }
}

fn can_retry(view: &Delegation, route: &Route, stop_pending: bool) -> bool {
    let effect = if view.session.selected_url().is_some() {
        crate::domain::delegation::Effect::SideEffecting
    } else {
        route.effect
    };
    !route.requires_defensive_isolation
        && matches!(
            view.state,
            State::Failed | State::Expired | State::Cancelled
        )
        && !stop_pending
        && !view.outcome_unknown
        && view
            .attempts
            .iter()
            .all(|a| can_fall_back(effect, a.delivery, true, false))
        && can_fall_back(effect, view.delivery, true, false)
}

fn project(db: &Connection, value: &str, stop_pending: bool) -> Result<Delegation> {
    let mut view: Delegation = serde_json::from_str(value)?;
    view.can_cancel = !view.state.terminal();
    view.current_backend = view.attempts.last().map(|attempt| attempt.backend.clone());
    if view.state.terminal() || view.requested_backend.is_none() {
        let route = load_route(db, &view.id)?;
        if view.state.terminal() {
            view.can_retry = can_retry(&view, &route, stop_pending);
        }
        if view.requested_backend.is_none() {
            view.requested_backend = route.backends.first().map(|backend| backend.kind.clone());
        }
    }
    Ok(view)
}

fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

fn fingerprint(text: &str) -> serde_json::Value {
    serde_json::json!({ "sha256": format!("{:x}", Sha256::digest(text.as_bytes())), "bytes": text.len() })
}

fn record(
    db: &Connection,
    id: &str,
    event: &str,
    at: i64,
    detail: serde_json::Value,
) -> Result<()> {
    db.execute(
        "INSERT INTO delegation_event (id, event, at, detail) VALUES (?1, ?2, ?3, ?4)",
        params![id, event, at, serde_json::to_string(&detail)?],
    )?;
    Ok(())
}

fn load_route(db: &Connection, id: &str) -> Result<Route> {
    let value: Option<String> = db
        .query_row(
            "SELECT route FROM delegation_route WHERE id = ?1",
            [id],
            |row| row.get(0),
        )
        .optional()?;
    Ok(value
        .as_deref()
        .map(serde_json::from_str)
        .transpose()?
        .unwrap_or_default())
}

/// 성공하면 연속 실패가 끝난다.
fn reset_failures(db: &Connection, backend: &str) -> Result<()> {
    db.execute(
        "UPDATE delegation_circuit SET failures = 0 WHERE backend = ?1",
        [backend],
    )?;
    Ok(())
}

/// 자리를 쓰는 작업 수이다. 보내지 않고 사람을 기다리는 작업은 자리를 쓰지 않는다.
/// dot_room 은 설정 이름이 아니라 종류로 센다: 이름을 바꾸어도 한 dot 이다.
fn running(db: &Connection, backend: &str, kind: &str) -> Result<u32> {
    Ok(db.query_row(
        "SELECT count(*) FROM delegation
         WHERE (active = 1 OR stop_pending = 1) AND json_extract(view, '$.state') != 'queued'
         AND NOT (json_extract(view, '$.state') = 'awaiting_human' AND json_extract(view, '$.delivery') = 'not_sent')
         AND (json_extract(view, '$.attempts[#-1].backend') = ?1
           OR (?2 = 'chatgpt_chat' AND coalesce(json_extract(view, '$.attempts[#-1].backend_kind'), 'chatgpt_chat') = ?2)
           OR (?2 = 'dot_room' AND json_extract(view, '$.attempts[#-1].backend_kind') = ?2))",
        params![backend, kind],
        |row| row.get(0),
    )?)
}

fn circuit_until(db: &Connection, backend: &str) -> Result<Option<i64>> {
    Ok(db
        .query_row(
            "SELECT until_ms FROM delegation_circuit WHERE backend = ?1",
            [backend],
            |row| row.get::<_, Option<i64>>(0),
        )
        .optional()?
        .flatten())
}

#[derive(Default)]
struct Lineage {
    parent_id: Option<String>,
    depth: u32,
}

struct InsertContext<'a> {
    account_digest: Option<&'a [u8]>,
    task_id: Option<&'a str>,
    lineage: Lineage,
    source_thread_id: Option<&'a str>,
    dot_settings: Option<DotSettings>,
    origin: Option<crate::domain::delegation::DelegationOrigin>,
}

/// 같은 요청 키로 다시 낸 값이 장부의 값과 같다. 빈 칸은 접수 때 묶은 경로의 기본값으로 채워 견준다. 고른 값이 없는
/// 옛 일은 값을 보내지 않은 요청만 같다.
fn same_dot_settings(
    requested: Option<&DotSettings>,
    stored_dot: Option<&crate::domain::delegation::policy::DotRoute>,
    existing: Option<&DotSettings>,
) -> bool {
    match (stored_dot, existing) {
        (Some(dot), Some(existing)) => dot
            .resolve(requested.unwrap_or(&DotSettings::default()))
            .is_ok_and(|resolved| resolved == *existing),
        _ => requested.is_none(),
    }
}

fn callback_matches(token: &str, expected: &[u8]) -> bool {
    let actual = Sha256::digest(token.as_bytes());
    expected.len() == actual.len()
        && actual
            .iter()
            .zip(expected)
            .fold(0, |delta, (a, b)| delta | (a ^ b))
            == 0
}

fn verify_parent(db: &Connection, callback: &DelegationParentCallback) -> Result<Lineage> {
    let row: Option<(String, Vec<u8>)> = db
        .query_row(
            "SELECT d.view, c.digest FROM delegation d JOIN delegation_callback c ON c.id = d.id
         WHERE d.id = ?1 AND d.active = 1",
            [&callback.id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    let Some((view, expected)) = row else {
        bail!("invalid_parent_callback");
    };
    ensure!(
        callback_matches(&callback.token, &expected),
        "invalid_parent_callback"
    );
    let parent: Delegation = serde_json::from_str(&view)?;
    ensure!(
        !parent.state.terminal()
            && parent.state != State::Queued
            && now_ms() < parent.effective_deadline(),
        "invalid_parent_callback"
    );
    let depth = parent
        .depth
        .checked_add(1)
        .ok_or_else(|| anyhow::anyhow!("depth_exceeded"))?;
    ensure!(depth <= MAX_DELEGATION_DEPTH, "depth_exceeded");
    Ok(Lineage {
        parent_id: Some(parent.id),
        depth,
    })
}

fn insert(
    db: &Connection,
    key: &str,
    instruction: &str,
    caller: &str,
    route: &Route,
    session: ChatSession,
    context: InsertContext<'_>,
) -> Result<Delegation> {
    let InsertContext {
        account_digest,
        task_id,
        lineage,
        source_thread_id,
        dot_settings,
        origin,
    } = context;
    let now = now_ms();
    let (running, started): (u32, u32) = db.query_row(
        "SELECT coalesce(sum(active = 1 OR stop_pending = 1), 0),
                coalesce(sum(json_extract(view, '$.created_at') >= ?1), 0) FROM delegation",
        [now.div_euclid(DAY_MS) * DAY_MS],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    ensure!(
        running < route.max_running && started < route.max_started_per_day,
        "budget_exhausted"
    );
    let id: String = db.query_row("SELECT lower(hex(randomblob(16)))", [], |row| row.get(0))?;
    let view = Delegation {
        id,
        caller: caller.to_owned(),
        task_id: task_id.map(str::to_owned),
        parent_id: lineage.parent_id,
        depth: lineage.depth,
        state: State::Queued,
        delivery: Delivery::NotSent,
        phase: Phase::Unknown,
        reason: None,
        conversation_url: None,
        outcome_unknown: false,
        created_at: now,
        updated_at: now,
        deadline: Some(now.saturating_add(if route.deadline_ms > 0 {
            route.deadline_ms
        } else {
            DEFAULT_DEADLINE_MS
        })),
        policy_revision: Some(route.revision.clone()),
        attempts: Vec::new(),
        fallbacks: Vec::new(),
        last_progress_at: None,
        session,
        current_backend: None,
        can_cancel: false,
        can_retry: false,
        source_thread_id: source_thread_id.map(str::to_owned),
        dot_usage: None,
        dot_settings,
        instruction_preview: Some(instruction_preview(instruction)),
        requested_backend: route.backends.first().map(|backend| backend.kind.clone()),
        origin,
    };
    db.execute(
        "INSERT INTO delegation(id, request_key, instruction, view, active) VALUES (?1, ?2, ?3, ?4, 1)",
        params![view.id, key, instruction, serde_json::to_string(&view)?],
    )?;
    db.execute(
        "INSERT INTO delegation_route VALUES (?1, ?2)",
        params![view.id, serde_json::to_string(route)?],
    )?;
    if let Some(digest) = account_digest {
        db.execute(
            "INSERT INTO delegation_account VALUES (?1, ?2)",
            params![view.id, digest],
        )?;
    }
    record(
        db,
        &view.id,
        "delegation_queued",
        now,
        fingerprint(instruction),
    )?;
    Ok(view)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::delegation::policy::DOT_ROOM;

    struct TestDirectory(PathBuf);

    impl Drop for TestDirectory {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn ledger() -> (TestDirectory, DelegationStore) {
        let directory = crate::test_utils::platform_safe_temp_dir()
            .join(format!("delegation-ledger-{:016x}", rand::random::<u64>()));
        std::fs::create_dir(&directory).unwrap();
        let store = DelegationStore::new(directory.clone());
        (TestDirectory(directory), store)
    }

    #[test]
    fn gateway_idle_and_polling_never_recreate_a_missing_ledger() {
        let (_directory, store) = ledger();
        store.submit("fixture", "text", "test").unwrap();
        assert_eq!(store.active().unwrap().len(), 1);
        std::fs::remove_file(&store.0).unwrap();
        assert!(store.active().is_err());
        assert!(!store.exists());
    }

    #[test]
    fn authenticated_child_submission_enforces_depth_before_allocating_jobs() {
        let (_directory, store) = ledger();
        let route = Route {
            max_running: 8,
            ..Route::default()
        };
        let submit = |key: &str, parent_callback: Option<&DelegationParentCallback>| {
            store.submit_task_session(
                key,
                "fixture",
                "fake-backend",
                Ok(route.clone()),
                ChatSession::New,
                SubmissionContext {
                    parent_callback,
                    ..SubmissionContext::default()
                },
            )
        };
        let dispatch = |job: &Delegation| {
            let mut active = job.clone();
            active.state = State::Dispatching;
            assert!(store.update(job, &mut active, None, false).unwrap());
            let token = store.issue_callback_capability(&job.id).unwrap().unwrap();
            (
                active,
                DelegationParentCallback {
                    id: job.id.clone(),
                    token,
                },
            )
        };
        let root = submit("root", None).unwrap();
        assert_eq!(root.depth, 0);
        assert!(root.parent_id.is_none());
        let (active, capability) = dispatch(&root);
        let wrong = DelegationParentCallback {
            id: root.id.clone(),
            token: "0".repeat(64),
        };
        assert_eq!(
            submit("invalid", Some(&wrong)).unwrap_err().to_string(),
            "invalid_parent_callback"
        );
        let child = submit("child", Some(&capability)).unwrap();
        assert_eq!(child.depth, 1);
        assert_eq!(child.parent_id.as_deref(), Some(root.id.as_str()));
        assert_eq!(submit("child", Some(&capability)).unwrap().id, child.id);
        assert!(submit("child", None).is_err());
        assert_eq!(store.find(&child.id).unwrap().unwrap().depth, 1);
        let mut forged = child.clone();
        forged.depth = 0;
        assert!(store.update(&child, &mut forged, None, false).is_err());
        // A safe retry of an unsent child must not reset its depth.
        store.cancel(&child.id).unwrap().unwrap();
        let retry = store.retry(&child.id, "retry-child").unwrap().unwrap();
        assert_eq!(retry.depth, 1);
        assert_eq!(retry.parent_id, child.parent_id);
        let (_child_active, child_capability) = dispatch(&retry);
        let count = store.list().unwrap().len();
        assert_eq!(
            submit("grandchild", Some(&child_capability))
                .unwrap_err()
                .to_string(),
            "depth_exceeded"
        );
        assert_eq!(store.list().unwrap().len(), count);
        // Terminal and expired parents cannot authorize another submission.
        let mut expired = active.clone();
        expired.deadline = Some(0);
        assert!(store.update(&active, &mut expired, None, false).unwrap());
        assert_eq!(
            submit("expired", Some(&capability))
                .unwrap_err()
                .to_string(),
            "invalid_parent_callback"
        );
        store.cancel(&root.id).unwrap().unwrap();
        assert_eq!(
            submit("closed", Some(&capability)).unwrap_err().to_string(),
            "invalid_parent_callback"
        );
        assert_eq!(store.list().unwrap().len(), count);
    }

    #[test]
    fn dot_usage_is_recorded_and_never_opens_the_circuit() {
        use UsageChange::{Points, Unknown};

        let (_directory, store) = ledger();
        let changes = [
            Points(30),
            Unknown,
            Points(2),
            Points(30),
            Points(30),
            Unknown,
            Points(30),
            Points(30),
        ];
        for (at, change) in changes.into_iter().enumerate() {
            store
                .record_dot_usage("job", "dot_room", change, at as i64)
                .unwrap();
        }
        // 사용량 변화는 보여 주기만 한다. 큰 변화가 이어져도 회로를 열지 않는다 (plan 43 §5.5).
        assert_eq!(store.circuit_until("dot_room").unwrap(), None);
        // 사건에는 백엔드 이름과 차이(또는 모름)만 남는다. 계정 지문이나 사용량 원값은 남기지 않는다.
        let events: Vec<serde_json::Value> = store
            .open()
            .unwrap()
            .prepare(
                "SELECT detail FROM delegation_event WHERE event = 'dot_usage' ORDER BY sequence",
            )
            .unwrap()
            .query_map([], |row| row.get::<_, String>(0))
            .unwrap()
            .map(|detail| serde_json::from_str(&detail.unwrap()).unwrap())
            .collect();
        assert_eq!(events.len(), 8);
        assert_eq!(
            events[1],
            serde_json::json!({"backend": "dot_room", "points": null})
        );
        for event in &events {
            let keys: Vec<&String> = event.as_object().unwrap().keys().collect();
            assert_eq!(keys, ["backend", "points"]);
        }
    }

    #[test]
    fn a_dot_request_keeps_its_thread_goes_only_to_dot_and_carries_its_usage() {
        use crate::domain::delegation::DotUsage;
        use crate::domain::delegation::policy::{Backend, CHAT};

        let (_directory, store) = ledger();
        let backend = |name: &str, kind: &str| Backend {
            name: name.into(),
            kind: kind.into(),
            model: None,
            max_concurrent: 1,
            max_resumes: None,
            dot: None,
        };
        let route = Route {
            backends: vec![backend("chat", CHAT), backend("dot_room", DOT_ROOM)],
            max_running: 16,
            max_started_per_day: 64,
            ..Route::default()
        };
        let submit = |key: &str, route: &Route, thread: Option<&str>, kind: Option<&str>| {
            store.submit_task_session(
                key,
                "explain",
                "Desktop",
                Ok(route.clone()),
                ChatSession::New,
                SubmissionContext {
                    source_thread_id: thread,
                    backend_kind: kind,
                    ..SubmissionContext::default()
                },
            )
        };
        let job = submit("dot-key", &route, Some("thread-1"), Some(DOT_ROOM)).unwrap();
        assert_eq!(job.source_thread_id.as_deref(), Some("thread-1"));
        // 같은 키의 다른 대화나 다른 백엔드는 다른 요청이다.
        assert_eq!(
            submit("dot-key", &route, Some("thread-1"), Some(DOT_ROOM))
                .unwrap()
                .id,
            job.id
        );
        assert!(submit("dot-key", &route, Some("thread-2"), Some(DOT_ROOM)).is_err());
        assert!(submit("dot-key", &route, Some("thread-1"), Some(CHAT)).is_err());
        // 고른 종류만 경로에 남는다.
        let names: Vec<String> = load_route(&store.open().unwrap(), &job.id)
            .unwrap()
            .backends
            .into_iter()
            .map(|backend| backend.name)
            .collect();
        assert_eq!(names, ["dot_room"]);
        // 고른 종류가 경로에 없으면 다른 백엔드로 보내지 않고 거절한다.
        let chat_only = Route {
            backends: vec![backend("chat", CHAT)],
            ..route.clone()
        };
        let refused = submit("chat-only", &chat_only, None, Some(DOT_ROOM)).unwrap_err();
        assert_eq!(refused.to_string(), "backend_not_in_route");
        assert!(submit("bad-thread", &route, Some("a/b"), None).is_err());
        // 사용량 변화는 그 위임의 기록에도 남는다. 다시 맡겨도 대화는 그대로이다.
        store
            .record_dot_usage(&job.id, "dot_room", UsageChange::Points(3), 7)
            .unwrap();
        let read = store.find(&job.id).unwrap().unwrap();
        assert_eq!(read.dot_usage, Some(DotUsage { points: Some(3) }));
        store.cancel(&job.id).unwrap();
        let retried = store.retry(&job.id, "retry-dot").unwrap().unwrap();
        assert_eq!(retried.source_thread_id.as_deref(), Some("thread-1"));
        assert_eq!(retried.dot_usage, None);
    }

    #[test]
    fn a_dot_request_keeps_its_chosen_settings_through_a_retry() {
        use crate::domain::delegation::policy::{Backend, CHAT, DotRoute};

        let (_directory, store) = ledger();
        let dot = DotRoute {
            dot_id: "dot-1".into(),
            workspace: "/work/repo".into(),
            subagent_model: "gpt-6.3-astra".into(),
            subagent_effort: "high".into(),
            account: Some("0".repeat(64)),
            subagent_models: Vec::new(),
            subagent_efforts: vec!["high".into(), "xhigh".into()],
        };
        let route = Route {
            backends: vec![Backend {
                name: DOT_ROOM.into(),
                kind: DOT_ROOM.into(),
                model: None,
                max_concurrent: 1,
                max_resumes: None,
                dot: Some(dot),
            }],
            max_running: 16,
            max_started_per_day: 64,
            ..Route::default()
        };
        let submit = |key: &str, kind: Option<&str>, effort: Option<&str>| {
            let settings = effort.map(|effort| DotSettings {
                model: None,
                effort: Some(effort.into()),
            });
            store.submit_task_session(
                key,
                "explain",
                "Desktop",
                Ok(route.clone()),
                ChatSession::New,
                SubmissionContext {
                    backend_kind: kind,
                    dot_settings: settings.as_ref(),
                    ..SubmissionContext::default()
                },
            )
        };
        // 빈 칸은 접수 때의 기본값으로 채운다. 설정 없이 낸 dot 일도 기본값을 남긴다.
        let chosen = submit("chosen", Some(DOT_ROOM), Some("xhigh")).unwrap();
        let expected = DotSettings {
            model: Some("gpt-6.3-astra".into()),
            effort: Some("xhigh".into()),
        };
        assert_eq!(chosen.dot_settings.as_ref(), Some(&expected));
        let plain = submit("plain", Some(DOT_ROOM), None).unwrap();
        assert_eq!(
            plain.dot_settings.as_ref().unwrap().effort.as_deref(),
            Some("high")
        );
        // 같은 키는 같은 값이어야 한다. 목록 밖의 값과 dot 밖의 백엔드는 거절한다.
        assert_eq!(
            submit("chosen", Some(DOT_ROOM), Some("xhigh")).unwrap().id,
            chosen.id
        );
        assert!(submit("chosen", Some(DOT_ROOM), Some("high")).is_err());
        // 빈 칸은 기본값 (high) 이므로 xhigh 의 일과 다르다. 기본값으로 낸 일은 빈 칸으로 다시 내도 같다.
        assert!(submit("chosen", Some(DOT_ROOM), None).is_err());
        assert_eq!(
            submit("plain", Some(DOT_ROOM), Some("high")).unwrap().id,
            plain.id
        );
        assert_eq!(
            submit("low", Some(DOT_ROOM), Some("low"))
                .unwrap_err()
                .to_string(),
            "dot_settings_not_allowed"
        );
        assert!(submit("chat", Some(CHAT), Some("high")).is_err());
        assert!(store.find("low").unwrap().is_none());
        store.cancel(&chosen.id).unwrap();
        let retried = store.retry(&chosen.id, "retry-chosen").unwrap().unwrap();
        assert_eq!(retried.dot_settings, Some(expected));
    }

    #[test]
    fn the_revision_moves_when_a_stop_is_taken_and_is_zero_without_a_ledger() {
        let (directory, store) = ledger();
        let empty = directory.0.join("empty");
        std::fs::create_dir(&empty).unwrap();
        let missing = DelegationStore::new(empty.clone());
        assert_eq!(missing.revision().unwrap(), 0);
        assert_eq!(std::fs::read_dir(&empty).unwrap().count(), 0);
        let job = store
            .submit_task_session(
                "stop",
                "explain",
                "cli",
                Ok(Route::default()),
                ChatSession::New,
                SubmissionContext::default(),
            )
            .unwrap();
        store
            .open()
            .unwrap()
            .execute(
                "UPDATE delegation SET stop_pending = 1 WHERE id = ?1",
                [&job.id],
            )
            .unwrap();
        let before = store.revision().unwrap();
        assert!(store.take_stop(&job.id).unwrap());
        assert!(store.revision().unwrap() > before);
        // 가져갈 멈춤이 없으면 판도 그대로이다.
        let after = store.revision().unwrap();
        assert!(!store.take_stop(&job.id).unwrap());
        assert_eq!(store.revision().unwrap(), after);
    }

    #[test]
    fn a_job_keeps_its_origin_through_a_read_and_a_retry() {
        use crate::domain::delegation::DelegationOrigin;

        let (_directory, store) = ledger();
        let submit = |key: &str, origin: Option<DelegationOrigin>| {
            store
                .submit_task_session(
                    key,
                    "explain",
                    "cli",
                    Ok(Route::default()),
                    ChatSession::New,
                    SubmissionContext {
                        origin,
                        ..SubmissionContext::default()
                    },
                )
                .unwrap()
        };
        // 다른 백엔드 (기본 경로의 Chat) 의 일도 보낸 쪽을 남긴다.
        let turn = submit("turn", Some(DelegationOrigin::AgentTurn));
        let plain = submit("plain", None);
        assert_eq!(
            store.find(&turn.id).unwrap().unwrap().origin,
            Some(DelegationOrigin::AgentTurn)
        );
        assert_eq!(store.find(&plain.id).unwrap().unwrap().origin, None);
        store.cancel(&turn.id).unwrap();
        let retried = store.retry(&turn.id, "retry-turn").unwrap().unwrap();
        assert_eq!(retried.origin, Some(DelegationOrigin::AgentTurn));
        // 옛 기록에는 칸이 없다. 그대로 읽힌다.
        let db = store.open().unwrap();
        let view: String = db
            .query_row(
                "SELECT view FROM delegation WHERE id = ?1",
                [&turn.id],
                |row| row.get(0),
            )
            .unwrap();
        let mut old: serde_json::Value = serde_json::from_str(&view).unwrap();
        old.as_object_mut().unwrap().remove("origin");
        db.execute(
            "UPDATE delegation SET view = ?2 WHERE id = ?1",
            params![turn.id, old.to_string()],
        )
        .unwrap();
        assert_eq!(store.find(&turn.id).unwrap().unwrap().origin, None);
    }

    #[test]
    fn a_conversation_lists_its_own_jobs_by_backend_with_a_preview_and_pages() {
        use crate::domain::delegation::policy::{Backend, CHAT};

        let (_directory, store) = ledger();
        let backend = |kind: &str| Backend {
            name: kind.into(),
            kind: kind.into(),
            model: None,
            max_concurrent: 1,
            max_resumes: None,
            dot: None,
        };
        let route = Route {
            backends: vec![backend(CHAT), backend(DOT_ROOM)],
            max_running: 400,
            max_started_per_day: 400,
            ..Route::default()
        };
        let submit = |key: &str, text: &str, thread: &str, kind: Option<&str>| {
            store
                .submit_task_session(
                    key,
                    text,
                    "Desktop",
                    Ok(route.clone()),
                    ChatSession::New,
                    SubmissionContext {
                        source_thread_id: Some(thread),
                        backend_kind: kind,
                        ..SubmissionContext::default()
                    },
                )
                .unwrap()
        };
        let long = "가".repeat(300);
        let first = submit("first", &long, "thread-1", Some(DOT_ROOM));
        assert_eq!(first.requested_backend.as_deref(), Some(DOT_ROOM));
        assert_eq!(first.instruction_preview.unwrap().chars().count(), 200);
        // 줄의 일은 시도가 없어도 접수 백엔드로 걸러진다. 다른 대화와 다른 백엔드의 일은 빠진다.
        submit("chat", "chat", "thread-1", None);
        submit("other", "other", "thread-2", Some(DOT_ROOM));
        for index in 0..120 {
            submit(
                &format!("filler-{index}"),
                "filler",
                "thread-3",
                Some(DOT_ROOM),
            );
        }
        let filter = |before_id: Option<&str>| DelegationListFilter {
            source_thread_id: Some("thread-1".into()),
            backend: Some(DOT_ROOM.into()),
            before_id: before_id.map(str::to_owned),
        };
        let jobs = store.list_filtered(&filter(None)).unwrap();
        assert_eq!(
            jobs.len(),
            1,
            "older jobs of other threads do not push it out"
        );
        assert_eq!(jobs[0].id, first.id);
        assert!(jobs[0].current_backend.is_none());
        assert!(
            store
                .list_filtered(&filter(Some(&first.id)))
                .unwrap()
                .is_empty()
        );
        // 한 대화에 100 건이 넘으면 장부의 순서로 나눈다. 같은 시각의 일도 빠지거나 겹치지 않는다.
        let pages = |thread: &str| {
            let mut seen = Vec::new();
            let mut before_id: Option<String> = None;
            loop {
                let page = store
                    .list_filtered(&DelegationListFilter {
                        source_thread_id: Some(thread.into()),
                        backend: Some(DOT_ROOM.into()),
                        before_id: before_id.clone(),
                    })
                    .unwrap();
                let Some(last) = page.last() else {
                    return seen;
                };
                before_id = Some(last.id.clone());
                seen.extend(page.into_iter().map(|job| job.id));
            }
        };
        let many = pages("thread-3");
        assert_eq!(many.len(), 120);
        assert_eq!(
            many.iter().collect::<std::collections::BTreeSet<_>>().len(),
            120
        );
        // 옛 일은 위임 값에 앞부분과 접수 백엔드가 없다. 목록이 장부에서 채운다. 경로 행도 없으면 기본 경로이다.
        let db = store.open().unwrap();
        let strip = |id: &str| {
            let mut old: serde_json::Value = serde_json::from_str(
                &db.query_row("SELECT view FROM delegation WHERE id = ?1", [id], |row| {
                    row.get::<_, String>(0)
                })
                .unwrap(),
            )
            .unwrap();
            let object = old.as_object_mut().unwrap();
            object.remove("instruction_preview");
            object.remove("requested_backend");
            db.execute(
                "UPDATE delegation SET view = ?2 WHERE id = ?1",
                params![id, old.to_string()],
            )
            .unwrap();
        };
        strip(&first.id);
        let jobs = store.list_filtered(&filter(None)).unwrap();
        assert_eq!(jobs[0].requested_backend.as_deref(), Some(DOT_ROOM));
        assert_eq!(
            jobs[0]
                .instruction_preview
                .as_ref()
                .unwrap()
                .chars()
                .count(),
            200
        );
        let routeless = submit("routeless", "old", "thread-4", Some(CHAT));
        strip(&routeless.id);
        db.execute(
            "DELETE FROM delegation_route WHERE id = ?1",
            [&routeless.id],
        )
        .unwrap();
        let shown = store
            .list_filtered(&DelegationListFilter {
                source_thread_id: Some("thread-4".into()),
                backend: Some(CHAT.into()),
                before_id: None,
            })
            .unwrap();
        assert_eq!(shown.len(), 1);
        assert_eq!(shown[0].requested_backend.as_deref(), Some(CHAT));
        assert_eq!(store.list().unwrap().len(), 100);
    }

    #[test]
    fn a_seen_dot_target_binds_the_submit_and_only_unsent_jobs_cancel() {
        use crate::domain::delegation::policy::{Backend, DotRoute};

        let (_directory, store) = ledger();
        let dot = DotRoute {
            dot_id: "dot-1".into(),
            workspace: "/work/repo".into(),
            subagent_model: "gpt-6.3-astra".into(),
            subagent_effort: "high".into(),
            account: Some("0".repeat(64)),
            subagent_models: Vec::new(),
            subagent_efforts: Vec::new(),
        };
        let route = Route {
            backends: vec![Backend {
                name: DOT_ROOM.into(),
                kind: DOT_ROOM.into(),
                model: None,
                max_concurrent: 1,
                max_resumes: None,
                dot: Some(dot.clone()),
            }],
            max_running: 16,
            max_started_per_day: 64,
            ..Route::default()
        };
        let submit = |key: &str, expected: &str| {
            store.submit_task_session(
                key,
                "explain",
                "Desktop",
                Ok(route.clone()),
                ChatSession::New,
                SubmissionContext {
                    backend_kind: Some(DOT_ROOM),
                    expected_dot_target: Some(expected),
                    ..SubmissionContext::default()
                },
            )
        };
        let seen = dot.target_version();
        assert_eq!(seen.len(), 16);
        let other = DotRoute {
            dot_id: "dot-2".into(),
            ..dot.clone()
        };
        assert_ne!(other.target_version(), seen);
        let refused = submit("stale", &other.target_version()).unwrap_err();
        assert_eq!(refused.to_string(), "dot_target_changed");
        assert!(store.list().unwrap().is_empty(), "nothing is stored");
        let queued = submit("seen", &seen).unwrap();
        // 줄의 일은 보내지 않고 취소한다.
        let UnsentCancel::Cancelled(cancelled) = store.cancel_unsent(&queued.id).unwrap().unwrap()
        else {
            panic!("a queued job is cancelled");
        };
        assert_eq!(cancelled.state, State::Cancelled);
        // 보내기를 예약한 일은 취소하지 않고 지금 값을 돌려준다.
        let job = submit("reserved", &seen).unwrap();
        let mut next = job.clone();
        next.state = State::Dispatching;
        assert!(store.update(&job, &mut next, None, false).unwrap());
        let UnsentCancel::AlreadySent(kept) = store.cancel_unsent(&job.id).unwrap().unwrap() else {
            panic!("a reserved job is not cancelled");
        };
        assert_eq!(kept.state, State::Dispatching);
        assert!(store.cancel_unsent("missing").unwrap().is_none());
    }

    #[test]
    fn dot_room_claims_count_by_kind_and_have_no_daily_limit() {
        use crate::domain::delegation::Attempt;
        use crate::domain::delegation::policy::Backend;

        let (_directory, store) = ledger();
        let backend = |name: &str| Backend {
            name: name.into(),
            kind: DOT_ROOM.into(),
            model: None,
            max_concurrent: 1,
            max_resumes: None,
            dot: None,
        };
        let route = Route {
            backends: vec![backend("dot_room"), backend("renamed")],
            max_running: 16,
            max_started_per_day: 64,
            ..Route::default()
        };
        let claim = |key: &str, name: &str| {
            let job = store
                .submit_with_route(key, "text", "test", Ok(route.clone()))
                .unwrap();
            let mut next = job.clone();
            next.state = State::Dispatching;
            next.attempts.push(Attempt {
                id: job.id.clone(),
                backend: name.into(),
                backend_kind: DOT_ROOM.into(),
                model: None,
                delivery: Delivery::Uncertain,
                phase: Phase::Unknown,
                reason: None,
                retry_at: None,
                observations: vec![],
                recovery: None,
                resumes: None,
            });
            let claimed = store.update(&job, &mut next, None, false).unwrap();
            (next, claimed)
        };
        let finish = |job: &Delegation| {
            let mut done = job.clone();
            done.state = State::Failed;
            assert!(store.update(job, &mut done, None, false).unwrap());
        };
        let (first, claimed) = claim("first", "dot_room");
        assert!(claimed);
        // 설정 이름을 바꾸어도 같은 dot 이다: 앞의 작업이 끝날 때까지 고르지 않는다.
        assert!(!claim("renamed", "renamed").1);
        finish(&first);
        // 배압은 동시 1건뿐이다: 앞의 작업이 끝나면 하루에 몇 번째이든 다음 작업을 고른다.
        for index in 1..=8 {
            let (job, claimed) = claim(&format!("next-{index}"), "dot_room");
            assert!(claimed, "{index}");
            finish(&job);
        }
    }

    #[test]
    fn a_reported_result_resets_the_failure_count_of_its_backend() {
        use crate::domain::delegation::Attempt;
        use crate::domain::delegation::policy::{Backend, CHAT};

        let (_directory, store) = ledger();
        let route = Route {
            backends: vec![Backend {
                name: "chat".into(),
                kind: CHAT.into(),
                model: None,
                max_concurrent: 1,
                max_resumes: None,
                dot: None,
            }],
            max_running: 16,
            max_started_per_day: 64,
            ..Route::default()
        };
        let start = |key: &str| {
            let job = store
                .submit_with_route(key, "text", "test", Ok(route.clone()))
                .unwrap();
            let mut next = job.clone();
            next.state = State::Dispatching;
            next.attempts.push(Attempt {
                id: job.id.clone(),
                backend: "chat".into(),
                backend_kind: CHAT.into(),
                model: None,
                delivery: Delivery::Uncertain,
                phase: Phase::Unknown,
                reason: None,
                retry_at: None,
                observations: vec![],
                recovery: None,
                resumes: None,
            });
            assert!(store.update(&job, &mut next, None, false).unwrap());
            next
        };
        for round in 1..=3 {
            let failing = start(&format!("failure-{round}"));
            let mut failed = failing.clone();
            failed.state = State::Failed;
            failed.attempts[0].reason = Some(EndReason::Transient);
            assert!(store.update(&failing, &mut failed, None, false).unwrap());

            if round < 3 {
                let reported = start(&format!("success-{round}"));
                let token = store
                    .issue_callback_capability(&reported.id)
                    .unwrap()
                    .unwrap();
                assert!(
                    store
                        .report(&reported.id, &token, "result")
                        .unwrap()
                        .is_some()
                );
            }
        }
        assert_eq!(
            store.circuit_until("chat").unwrap(),
            None,
            "only failures in a row close a backend"
        );
    }

    #[test]
    fn task_usage_delegation_scope_is_idempotent_and_retry_keeps_it() {
        let (_directory, store) = ledger();
        let submit = |task_id| {
            store.submit_task_session(
                "task-key",
                "explain",
                "Desktop",
                Ok(Route::default()),
                ChatSession::New,
                SubmissionContext {
                    task_id,
                    ..SubmissionContext::default()
                },
            )
        };
        let original = submit(Some("task-a")).unwrap();
        assert_eq!(submit(Some("task-a")).unwrap().id, original.id);
        assert!(submit(Some("task-b")).is_err());
        assert!(submit(None).is_err());
        assert_eq!(store.task_usage("task-a").unwrap().delegations.len(), 1);
        let mut rebound = original.clone();
        rebound.task_id = Some("task-b".into());
        assert!(store.update(&original, &mut rebound, None, false).is_err());
        store.cancel(&original.id).unwrap();
        let retried = store.retry(&original.id, "retry-task").unwrap().unwrap();
        assert_eq!(retried.task_id.as_deref(), Some("task-a"));
        store.submit("old", "unlinked", "Desktop").unwrap();
        let projection = store.task_usage("task-a").unwrap();
        assert_eq!(projection.delegations.len(), 2);
        assert_eq!(projection.unlinked, 1);
        assert!(store.task_usage("task-b").unwrap().delegations.is_empty());
    }

    fn insert_prerelease_active_row(store: &DelegationStore) -> Delegation {
        // The prerelease writer serialized only these fields, in this order.
        let view = concat!(
            r#"{"id":"legacy","caller":"test","state":"running","delivery":"accepted","#,
            r#""phase":"working","reason":null,"conversation_url":null,"outcome_unknown":false,"#,
            r#""created_at":1000,"updated_at":1001}"#,
        );
        store
            .open()
            .unwrap()
            .execute(
                "INSERT INTO delegation(id, request_key, instruction, view, active)
                 VALUES ('legacy', 'legacy-key', 'text', ?1, 1)",
                [view],
            )
            .unwrap();
        let old = store.active().unwrap().pop().unwrap().view;
        assert_ne!(serde_json::to_string(&old).unwrap(), view);
        old
    }

    #[test]
    fn delegation_prerelease_callback_uses_creation_time_when_deadline_is_missing() {
        let (_directory, store) = ledger();
        insert_prerelease_active_row(&store);
        let db = store.open().unwrap();
        db.execute(
            "UPDATE delegation SET view=json_set(view,'$.state','dispatching') WHERE id='legacy'",
            [],
        )
        .unwrap();
        assert!(store.issue_callback_capability("legacy").unwrap().is_none());
        db.execute(
            "UPDATE delegation SET view=json_set(view,'$.created_at',?1) WHERE id='legacy'",
            [now_ms()],
        )
        .unwrap();
        assert!(store.issue_callback_capability("legacy").unwrap().is_some());
    }

    #[test]
    fn delegation_prerelease_row_can_expire() {
        use crate::domain::delegation::{NextAction, next_action};

        let (directory, store) = ledger();
        let old = insert_prerelease_active_row(&store);
        assert_eq!(next_action(&old, false, now_ms()), NextAction::Expire);
        let mut expired = old.clone();
        expired.state = State::Expired;
        expired.reason = Some("deadline_exceeded".into());
        assert!(store.update(&old, &mut expired, None, true).unwrap());
        let restarted = DelegationStore::new(directory.0.clone());
        assert_eq!(restarted.find(&old.id).unwrap(), Some(expired));
        assert!(restarted.take_stop(&old.id).unwrap());
        assert!(restarted.active().unwrap().is_empty());
    }

    #[test]
    fn delegation_prerelease_row_can_cancel_and_reject_stale_completion() {
        let (directory, store) = ledger();
        let old = insert_prerelease_active_row(&store);
        let other_writer = DelegationStore::new(directory.0.clone());
        let cancelled = other_writer.cancel(&old.id).unwrap().unwrap();
        assert_eq!(cancelled.state, State::Cancelled);
        assert!(cancelled.updated_at > old.updated_at);

        let mut completed = old.clone();
        completed.state = State::Succeeded;
        assert!(
            !store
                .update(&old, &mut completed, Some("stale result"), false)
                .unwrap()
        );
        assert_eq!(store.find(&old.id).unwrap(), Some(cancelled));
        assert!(store.result(&old.id).unwrap().is_none());
        assert!(store.take_stop(&old.id).unwrap());
        assert!(store.active().unwrap().is_empty());
    }

    #[test]
    fn delegation_capability_is_job_scoped_durable_and_revoked_after_report() {
        let (directory, store) = ledger();
        let a = store.submit("a", "private instruction", "test").unwrap();
        let b = store.submit("b", "private instruction", "test").unwrap();
        let mut claimed = a.clone();
        claimed.state = State::Dispatching;
        claimed.delivery = Delivery::Uncertain;
        claimed.outcome_unknown = true;
        assert!(store.update(&a, &mut claimed, None, false).unwrap());
        let token = store.issue_callback_capability(&a.id).unwrap().unwrap();
        let restarted = DelegationStore::new(directory.0.clone());
        assert!(
            restarted
                .issue_callback_capability(&a.id)
                .unwrap()
                .is_none()
        );
        assert!(restarted.report(&b.id, &token, "wrong").unwrap().is_none());
        assert!(restarted.report(&a.id, "wrong", "wrong").unwrap().is_none());
        let working = restarted
            .checkpoint(&a.id, &token, "working")
            .unwrap()
            .unwrap();
        assert_eq!(working.state, State::Running);
        assert!(!working.outcome_unknown);
        let done = restarted.report(&a.id, &token, "result").unwrap().unwrap();
        assert_eq!(done.state, State::Succeeded);
        assert_eq!(restarted.result(&a.id).unwrap().as_deref(), Some("result"));
        assert!(restarted.report(&a.id, &token, "late").unwrap().is_none());
        assert!(
            !std::fs::read(&restarted.0)
                .unwrap()
                .windows(token.len())
                .any(|bytes| bytes == token.as_bytes())
        );
    }

    #[test]
    fn delegation_budget_and_retry_are_transactional_and_never_replay_unknown() {
        let (_directory, store) = ledger();
        let route = Route {
            max_running: 1,
            max_started_per_day: 2,
            ..Route::default()
        };
        let a = store
            .submit_with_route("a", "work", "tester", Ok(route.clone()))
            .unwrap();
        assert_eq!(
            store
                .submit_with_route(
                    "a",
                    "work",
                    "tester",
                    Err(anyhow::anyhow!("policy_blocked"))
                )
                .unwrap()
                .id,
            a.id
        );
        assert!(
            store
                .submit_with_route("b", "next", "tester", Ok(route.clone()))
                .is_err()
        );
        store.cancel(&a.id).unwrap();
        let retry = store.retry(&a.id, "retry-key").unwrap().unwrap();
        assert_ne!(retry.id, a.id);
        assert_eq!(
            store.retry(&a.id, "retry-key").unwrap().unwrap().id,
            retry.id
        );
        let mut uncertain = retry.clone();
        uncertain.state = State::Expired;
        uncertain.delivery = Delivery::Uncertain;
        uncertain.outcome_unknown = true;
        assert!(store.update(&retry, &mut uncertain, None, false).unwrap());
        assert!(store.retry(&retry.id, "unsafe").is_err());
        assert!(
            store
                .submit_with_route("c", "third", "tester", Ok(route))
                .is_err()
        );
    }
}
