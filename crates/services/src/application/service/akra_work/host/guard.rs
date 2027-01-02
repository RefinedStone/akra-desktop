//! Plan 66. Authority stays in the ledger. A user adopts a specific value from
//! an integrated pass. Arbitrary code, commands and working files are never run.
use super::AkraWorkHost;
use crate::application::port::outbound::akra_work_code_port::AkraWorkCodePort;
use crate::application::port::outbound::akra_work_store_port::{
    AkraWorkStorePort, ManyProjectStore, WatchRecord as Row,
};
use crate::domain::akra_work::{
    Chunk, ChunkState, Work, WorkStage,
    attempt::{ReceiptResult, ReceiptTarget, Role},
    engine::Engine,
    watch::*,
};
use crate::domain::git_graph::is_git_commit_id;
use crate::domain::project_context::SourceKind;
use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use serde_json::{Value, json};
use std::sync::Arc;

mod ci;
pub(in crate::application::service::akra_work) use ci::CiWorkers;
pub(in crate::application::service::akra_work) mod dispatch;
mod follow_up;
#[cfg(test)]
mod moves_tests;
mod patch;
mod restoration;
mod strict_json;
#[cfg(test)]
mod test_fixture;
pub(in crate::application::service::akra_work) use patch::within_scope;
const DAY: i64 = 86_400_000;
const WEEK: i64 = 7 * DAY;
const PREFIX: &str = "/watch/";
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Request {
    action: Action,
    #[serde(default)]
    work_id: String,
    #[serde(default)]
    version: u64,
    #[serde(default)]
    work_version: u64,
    path: Option<String>,
    pointer: Option<String>,
    workflow_id: Option<u64>,
}
#[derive(Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
enum Action {
    List,
    Register,
    Recheck,
    Once,
    Reconfirm,
    Later,
    Grant,
    Revoke,
}

fn target(w: &Work) -> Result<WatchTarget> {
    let r = w.repository.as_ref().context("no repository")?;
    ensure!(r.base_branch.0 == "dev", "unexpected branch");
    Ok(WatchTarget {
        project: w.project_id.clone().context("missing project")?,
        repository_id: r.id.clone(),
        branch: r.base_branch.clone(),
        goal_id: w.id.clone(),
        revision: w.revision,
    })
}

fn decision(w: &Work) -> DecisionVersion {
    DecisionVersion {
        id: w.id.clone(),
        version: w
            .decisions
            .iter()
            .map(|d| d.revision)
            .max()
            .unwrap_or(w.revision),
    }
}

fn valid_path(path: &str, pointer: &str) -> bool {
    path.len() <= 180
        && path.ends_with(".json")
        && path
            .split('/')
            .all(|s| !s.is_empty() && !s.starts_with('.'))
        && path
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"/._-".contains(&c))
        && pointer.len() <= 128
        && pointer.starts_with('/')
        && pointer.len() > 1
        && pointer
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"/_-".contains(&c))
}

fn setting(
    code: &dyn AkraWorkCodePort,
    root: &str,
    revision: &str,
    path: &str,
    pointer: &str,
) -> Option<(String, Value)> {
    let file = code.read_at(root, revision, path).ok()??;
    Some((file.commit, scalar(&file.text, pointer)?))
}

fn scalar(text: &str, pointer: &str) -> Option<Value> {
    let doc = strict_json::parse(text)?;
    let v = doc.pointer(pointer)?;
    strict_json::supported_scalar(v).then(|| v.clone())
}

/// Old v1 rows may have adopted a value from ambiguous JSON. Do not use the
/// last observation (or a relocated file) to reinterpret the immutable pass.
fn baseline_matches(row: &Row, root: &str, code: &dyn AkraWorkCodePort) -> bool {
    let check = row.watch.check();
    let [source] = check.sources.as_slice() else {
        return false;
    };
    check.method_version == "json-pointer-v1"
        && check.id == format!("{}#{}", row.path, row.pointer)
        && is_git_commit_id(&check.passed_commit)
        && source.project == row.watch.target().project
        && source.kind == SourceKind::File
        && source.origin_ref == row.path
        && source.tracking_ref == row.path
        && source.origin_version == check.passed_commit
        && valid_path(&row.path, &row.pointer)
        && strict_json::supported_scalar(&row.expected)
        && setting(code, root, &check.passed_commit, &row.path, &row.pointer).is_some_and(
            |(commit, expected)| commit == check.passed_commit && expected == row.expected,
        )
}

/// The marker remains even if the source moves back to its original path.
/// A relocated watch remains readable but never inherits its old repair authority.
fn resolved_path(row: &Row) -> Option<&str> {
    row.watch
        .observation()?
        .sources
        .iter()
        .find(|s| {
            s.kind == SourceKind::File
                && s.project == row.watch.target().project
                && s.tracking_ref == row.path
        })?
        .resolved_ref
        .as_deref()
}

fn has_relocated(row: &Row) -> bool {
    resolved_path(row).is_some()
}

fn track(
    w: &Work,
    path: String,
    pointer: String,
    passed: &str,
    proof: &str,
    at: i64,
    code: &dyn AkraWorkCodePort,
) -> Result<Row> {
    ensure!(
        valid_path(&path, &pointer) && w.stage == WorkStage::Done,
        "invalid adoption"
    );
    let repository = w.repository.as_ref().context("missing workspace")?;
    let (commit, expected) = setting(code, &repository.workspace.0, passed, &path, &pointer)
        .context("baseline not readable")?;
    ensure!(commit == passed, "mismatched baseline");
    let t = target(w)?;
    let source = AdoptedSource {
        project: t.project.clone(),
        kind: SourceKind::File,
        origin_ref: path.clone(),
        origin_version: commit.clone(),
        tracking_ref: path.clone(),
    };
    let check = AdoptedCheck {
        id: format!("{path}#{pointer}"),
        method_version: "json-pointer-v1".into(),
        passed_commit: commit.clone(),
        passed_evidence: proof.into(),
        passed_at: at,
        decision: decision(w),
        sources: vec![source],
    };
    let policy = WatchPolicy {
        version: 1,
        read: true,
        recheck: true,
        until: i64::MAX,
        calls: 512,
        repair: RepairMode::Notify,
    };
    let watch = Watch::new(t, check, policy).map_err(|_| anyhow::anyhow!("watch refused"))?;
    Ok(Row {
        work_id: w.id.clone(),
        version: 1,
        adoption_version: Some(w.version),
        path,
        pointer,
        expected,
        watch,
        last_commit: commit,
        checked_at: at,
        follow_up: None,
        dot: None,
        repairs_left: 0,
        deadline: 0,
        failed: false,
        ci: None,
    })
}

fn apply(row: &mut Row, access: &WatchAccess, event: WatchEvent) -> Result<()> {
    row.watch
        .apply(row.watch.version(), access, event)
        .map_err(|e| anyhow::anyhow!("watch transition {e:?}"))
}

fn observe(
    w: &Work,
    row: &mut Row,
    code: &dyn AkraWorkCodePort,
    now: i64,
    dot: Option<String>,
) -> Result<WatchAccess> {
    let t = target(w)?;
    let current_decision = decision(w);
    let retired = matches!(
        row.watch.state(),
        WatchState::Replaced | WatchState::Revoked
    );
    if retired || t != *row.watch.target() || current_decision != row.watch.check().decision {
        // Do not read a previous adoption from a newly selected target or decision.
        let access = WatchAccess {
            target: t.clone(),
            decision: current_decision,
            policy_version: 1,
            readable_projects: vec![t.project],
            enabled: true,
            cycle_enabled: false,
            allowed_dots: vec![],
            current_head: None,
            current_sources: vec![],
            now,
        };
        if !retired {
            apply(row, &access, WatchEvent::Invalidate)?;
            row.repairs_left = 0;
            row.deadline = 0;
            row.dot = None;
        }
        return Ok(access);
    }
    let root = &w
        .repository
        .as_ref()
        .context("repository missing")?
        .workspace
        .0;
    let baseline_valid = baseline_matches(row, root, code);
    let previous_resolved = resolved_path(row).map(str::to_owned);
    let path = previous_resolved
        .clone()
        .unwrap_or_else(|| row.path.clone());
    let anchor = row.last_commit.clone();
    let pointer = row.pointer.clone();
    let current = || {
        let located = code.watch_file(root, &anchor, &path).ok()??;
        if !valid_path(&located.path, &pointer) {
            return None;
        }
        let value = scalar(&located.file.text, &pointer)?;
        Some((located.file.commit, located.path, value))
    };
    let found = baseline_valid.then(current).flatten();
    let head = found.as_ref().map(|v| v.0.clone());
    // Keep the last proven address on incomplete evidence, not its old value.
    let resolved = found
        .as_ref()
        .and_then(|(_, found_path, _)| {
            (previous_resolved.is_some() || found_path != &path).then(|| found_path.clone())
        })
        .or(previous_resolved);
    let relocated = resolved.is_some();
    let source = ObservedSource {
        project: t.project.clone(),
        kind: SourceKind::File,
        tracking_ref: row.path.clone(),
        resolved_ref: resolved,
        version: head
            .clone()
            .map_or(SourceVersion::Unknown, SourceVersion::Present),
    };
    // Keep the original source identities on an unproven baseline. No new file
    // content is sampled and no stale result becomes a reproduced failure.
    let current_sources = if baseline_valid {
        vec![source]
    } else {
        row.watch
            .check()
            .sources
            .iter()
            .map(|s| ObservedSource {
                project: s.project.clone(),
                kind: s.kind,
                tracking_ref: s.tracking_ref.clone(),
                resolved_ref: source.resolved_ref.clone(),
                version: SourceVersion::Unknown,
            })
            .collect()
    };
    let access = WatchAccess {
        target: t.clone(),
        decision: decision(w),
        policy_version: 1,
        readable_projects: vec![t.project.clone()],
        enabled: true,
        cycle_enabled: baseline_valid && dot.is_some() && !relocated,
        allowed_dots: dot
            .filter(|_| baseline_valid && !relocated)
            .into_iter()
            .collect(),
        current_head: head.clone(),
        current_sources,
        now,
    };

    if !baseline_valid || relocated {
        row.repairs_left = 0;
        row.deadline = 0;
        row.dot = None;
    }
    if !row.watch.visible(&access) {
        return Ok(access);
    }
    if row
        .watch
        .observation()
        .is_some_and(|o| o.head == head && o.sources == access.current_sources)
        && !row.watch.needs_refresh(now)
    {
        return Ok(access);
    }
    let obs = Observation {
        target: t,
        sequence: row.watch.version() + 1,
        head: head.clone(),
        sources: access.current_sources.clone(),
        at: now,
    };
    apply(row, &access, WatchEvent::Observe(obs))?;
    row.checked_at = now;
    if let Some((commit, _, actual)) = found.as_ref() {
        row.last_commit = commit.clone();
        if row.watch.state() == WatchState::Pending && row.watch.budget().can_send(now) {
            let request_id = format!("{}-{}", row.work_id, row.watch.version());
            apply(row, &access, WatchEvent::ReserveRecheck { request_id })?;
            let ticket = row.watch.pending().cloned().context("missing ticket")?;
            let outcome = if actual == &row.expected {
                CheckOutcome::Passed
            } else {
                CheckOutcome::ReproducedFailure
            };
            ensure!(found == current(), "branch changed during check");
            apply(
                row,
                &access,
                WatchEvent::Rechecked(RecheckResult {
                    ticket,
                    outcome,
                    evidence: commit.clone(),
                    at: now,
                }),
            )?;
        }
    }
    Ok(access)
}

/// Row versions and problem numbers start again when a check is re-adopted.
/// Scope a new repair to the durable adoption and the exact adopted check,
/// not those reusable counters alone. Never rewrite an existing follow-up.
fn new_repair_identity(w: &Work, row: &Row, problem_id: u64) -> Result<(u64, String)> {
    use sha2::{Digest, Sha256};

    let adoption = row.adoption_version.unwrap_or(w.version);
    ensure!(
        adoption > 0 && adoption <= w.version,
        "invalid watch adoption"
    );
    let scope = serde_json::to_vec(&(row.watch.target(), row.watch.check(), adoption))?;
    let digest = Sha256::digest(scope);
    let id = format!(
        "{}{PREFIX}{adoption}-{digest:x}-{}-{problem_id}",
        w.id, row.version
    );
    ensure!(
        !w.chunks.iter().any(|chunk| chunk.id == id),
        "repair identity already used"
    );
    Ok((adoption, id))
}

fn reserve(w: &mut Work, row: &mut Row, access: &WatchAccess, once: bool) -> Result<()> {
    ensure!(
        row.ci.is_none() && !has_relocated(row) && strict_json::supported_scalar(&row.expected),
        "check is notification-only"
    );
    let now = access.now;
    ensure!(row.watch.budget().can_send(now), "watch budget exhausted");
    let builder = access
        .allowed_dots
        .first()
        .context("dot unavailable")?
        .clone();
    ensure!(
        w.stage == WorkStage::Done
            && w.budget.can_send(now)
            && !row.failed
            && row.follow_up.is_none(),
        "not ready"
    );
    ensure!(
        row.watch.current_state(access) == Some(WatchState::ReproducedFailure),
        "failure not current"
    );
    let problem = row.watch.problem().context("no problem")?;
    ensure!(
        once || (row.repairs_left > 0
            && row.deadline > now
            && row.dot.as_ref() == Some(&builder)
            && !problem.deferred),
        "no grant"
    );
    let problem_id = problem.id;
    let (adoption_version, id) = new_repair_identity(w, row, problem_id)?;
    let until = if once { now + DAY } else { row.deadline }.min(w.budget.until);
    let approval = Approval {
        target: access.target.clone(),
        check_id: row.watch.check().id.clone(),
        problem_id,
        decision: access.decision.clone(),
        policy_version: 1,
        until,
    };
    apply(row, access, WatchEvent::ApproveOnce(approval))?;
    apply(
        row,
        access,
        WatchEvent::ReserveRepair {
            problem_id,
            request_id: id.clone(),
            builder: builder.clone(),
        },
    )?;
    // An inactive legacy watch obtains its adoption version in the same
    // ledger CAS that saves the reservation and its new Work chunk.
    row.adoption_version = Some(adoption_version);
    w.budget.sends_left = w.budget.sends_left.min(10);
    w.budget.until = until;
    let task = format!(
        "{} 한 파일에서 JSON 경로 {}의 값을 {}로 되돌리세요. 다른 값과 파일을 유지하세요. 배포, 삭제, 비용 변경은 제외합니다.",
        row.path, row.pointer, row.expected
    );
    w.chunks.push(Chunk {
        id: id.clone(),
        title: "완료한 설정 복구".into(),
        task,
        needs: vec![],
        keeps: vec![],
        expected_lines: 1,
        model: None,
        revision: w.revision,
        state: ChunkState::Waiting,
        note: None,
        attempt_id: None,
        pull: None,
    });
    w.stage = WorkStage::Doing;
    row.follow_up = Some(id);
    row.dot = Some(builder);
    if once {
        row.repairs_left = 0;
        row.deadline = until
    } else {
        row.repairs_left -= 1
    }
    Ok(())
}

/// Fail closed for a pending repair even if the watch was removed during a send.
pub(in crate::application::service::akra_work) fn authorized(
    store: &dyn AkraWorkStorePort,
    w: &Work,
    now: i64,
    dot: Option<&str>,
    code: Option<&dyn AkraWorkCodePort>,
) -> bool {
    let Some(chunk) = w.chunks.iter().rev().find(|c| c.id.contains(PREFIX)) else {
        return true;
    };
    let Some(row) = store
        .many()
        .and_then(|s| s.watches().ok())
        .and_then(|rows| rows.into_iter().find(|r| r.work_id == w.id))
    else {
        return false;
    };
    if row.ci.is_some() || has_relocated(&row) {
        return false;
    }
    if row.follow_up.as_ref() != Some(&chunk.id)
        || row.failed
        || row.deadline <= now
        || dot.is_none()
        || row.dot.as_deref() != dot
        || row.watch.check().decision != decision(w)
        || !target(w).is_ok_and(|t| &t == row.watch.target())
        || !w.chunks.iter().all(|c| {
            c.id == chunk.id || matches!(c.state, ChunkState::Merged | ChunkState::Dropped)
        })
        || !code
            .zip(w.repository.as_ref())
            .is_some_and(|(code, repository)| baseline_matches(&row, &repository.workspace.0, code))
    {
        return false;
    }
    if chunk.state != ChunkState::Merged {
        let Some(repair) = row
            .watch
            .problem()
            .and_then(|problem| problem.repair.as_ref())
        else {
            return false;
        };
        if repair.state != RepairState::Reserved
            || repair.basis.head.as_ref() != Some(&row.last_commit)
            || row.watch.state() != WatchState::ReproducedFailure
            || now < row.checked_at
            || now - row.checked_at >= WEEK
            || !code
                .zip(w.repository.as_ref())
                .is_some_and(|(code, repository)| {
                    setting(
                        code,
                        &repository.workspace.0,
                        "origin/dev",
                        &row.path,
                        &row.pointer,
                    )
                    .is_some_and(|(sha, value)| sha == row.last_commit && value != row.expected)
                })
        {
            return false;
        }
    }
    true
}
impl AkraWorkHost {
    fn watch_store(&self) -> Result<&dyn ManyProjectStore> {
        self.store.many().context("watch ledger unavailable")
    }

    fn watch_dot(&self, w: &Work) -> Option<String> {
        if !w.budget.can_send((self.now)())
            || !self
                .cycle
                .as_ref()?
                .settings
                .try_load()
                .ok()?
                .allows(Engine::Codex, None)
        {
            return None;
        }
        self.throws.chosen_dot().ok()
    }

    fn eligible(&self, w: &Work) -> Result<u64> {
        let projects = self.many_projects().context("projects unavailable")?;
        let locks = projects.lock_changes();
        let t = target(w)?;
        let (name, root, branch) = projects.local(&t.project)?;
        ensure!(
            name.eq_ignore_ascii_case(&w.project)
                && w.repository
                    .as_ref()
                    .is_some_and(|r| r.workspace.0 == root && r.base_branch.0 == branch)
                && projects.lock_changes() == locks
                && w.decisions
                    .iter()
                    .all(|d| !d.locked && d.borrowed.is_none()),
            "project changed"
        );
        Ok(locks)
    }

    fn fresh(&self, locks: u64) -> Result<()> {
        ensure!(
            self.many_projects()
                .is_some_and(|p| p.lock_changes() == locks),
            "project permissions changed"
        );
        Ok(())
    }

    fn adopt(&self, w: &Work, q: Request, now: i64) -> Result<Row> {
        let attempts = self.store.attempts(Some(&w.id))?;
        let receipts = self.store.receipts(&w.id)?;
        let (sha, proof) = receipts
            .iter()
            .rev()
            .find_map(|r| {
                let ReceiptTarget::Integrated { sha, .. } = r.target.as_ref()? else {
                    return None;
                };
                let a = attempts.iter().find(|a| a.id == r.attempt_id)?;
                (a.role == Role::Review
                    && a.engine == Engine::Codex
                    && r.result == ReceiptResult::Pass
                    && r.revision == w.revision)
                    .then_some((sha, &a.id))
            })
            .context("no verified integrated pass")?;
        if let Some(workflow_id) = q.workflow_id {
            ensure!(q.path.is_none() && q.pointer.is_none(), "mixed watch types");
            return ci::adopt(
                w,
                workflow_id,
                sha,
                proof,
                now,
                self.planner.get().context("planner missing")?.code.as_ref(),
            );
        }
        track(
            w,
            q.path.context("missing path")?,
            q.pointer.context("missing pointer")?,
            sha,
            proof,
            now,
            self.planner.get().context("planner missing")?.code.as_ref(),
        )
    }

    pub(super) fn watch_request(self: &Arc<Self>, q: Request) -> Result<Value> {
        let ledger = self.watch_store()?;
        if q.action != Action::List {
            let mut w = self.store.work(&q.work_id)?.context("missing work")?;
            let locks = self.eligible(&w)?;
            ensure!(w.version == q.work_version, "stale work");
            let now = (self.now)();
            let current = ledger.watches()?.into_iter().find(|r| r.work_id == w.id);
            let version = q.version;
            ensure!(
                current.as_ref().map_or(0, |r| r.version) == version,
                "stale watch"
            );
            let mut run = false;
            let ci_only = current.as_ref().is_some_and(|r| r.ci.is_some());
            let ci_recheck = ci_only && q.action == Action::Recheck;
            let next = if q.action == Action::Register {
                ensure!(version == 0, "already registered");
                Some(self.adopt(&w, q, now)?)
            } else {
                let mut r = current.context("watch missing")?;
                if ci_only {
                    match q.action {
                        Action::Revoke => None,
                        Action::Recheck | Action::Later => {
                            ci::act(&w, &mut r, q.action, now)?;
                            r.version += 1;
                            Some(r)
                        }
                        _ => anyhow::bail!("CI checks are notification-only"),
                    }
                } else if q.action == Action::Revoke {
                    if r.follow_up.is_some()
                        && w.stage != WorkStage::Done
                        && w.stage != WorkStage::Stopped
                    {
                        self.stop_work(
                            crate::application::port::inbound::akra_work_host_port::StopRequest {
                                work_id: w.id.clone(),
                                revision: w.revision,
                            },
                        )
                        .map_err(|_| anyhow::anyhow!("stop failed"))?;
                        w = self.store.work(&w.id)?.context("work missing")?;
                    }
                    None
                } else {
                    let dot = self.watch_dot(&w);
                    let previous = r.watch.version();
                    let access = observe(
                        &w,
                        &mut r,
                        self.planner.get().context("planner missing")?.code.as_ref(),
                        now,
                        dot.clone(),
                    )?;
                    ensure!(
                        r.watch.version() == previous
                            && (w.stage == WorkStage::Done || q.action == Action::Reconfirm),
                        "check changed"
                    );
                    ensure!(
                        !has_relocated(&r) || q.action == Action::Later,
                        "relocated checks require new adoption for repair"
                    );
                    match q.action {
                        Action::Grant => {
                            ensure!(
                                r.watch.current_state(&access) == Some(WatchState::Passed)
                                    && r.repairs_left == 0
                                    && r.follow_up.is_none()
                                    && !r.failed
                                    && r.watch.budget().can_send(now)
                                    && dot.is_some(),
                                "cannot grant"
                            );
                            r.repairs_left = 2;
                            r.deadline = (now + WEEK).min(w.budget.until);
                            r.dot = dot;
                        }
                        Action::Reconfirm => {
                            let request_id = r.follow_up.clone().context("missing reservation")?;
                            ensure!(
                                w.stage == WorkStage::Doing
                                    && r.deadline > now
                                    && !r.failed
                                    && dot.is_some()
                                    && r.dot == dot
                                    && w.chunks.iter().any(|c| c.id == request_id
                                        && !matches!(
                                            c.state,
                                            ChunkState::Merged | ChunkState::Dropped
                                        )),
                                "reservation not active"
                            );
                            apply(&mut r, &access, WatchEvent::Reconfirm { request_id })?;
                            run = true;
                        }
                        Action::Once => {
                            reserve(&mut w, &mut r, &access, true)?;
                            run = true;
                        }
                        Action::Later => {
                            let problem_id = r.watch.problem().context("no current problem")?.id;
                            apply(&mut r, &access, WatchEvent::Defer { problem_id })?;
                        }
                        _ => anyhow::bail!("invalid watch request"),
                    }
                    r.version += 1;
                    Some(r)
                }
            };
            self.fresh(locks)?;
            // A removed check must never authorize a later registration with the same version.
            ledger.set_watch(&w, version, next.as_ref(), run || next.is_none())?;
            if ci_recheck && let Some(row) = next.as_ref() {
                self.schedule_ci(w.clone(), row.clone(), locks);
            }
            self.changes.send_replace(());
            if run {
                self.start_cycle(&w.id)
            }
        }
        self.check_watches(false)
    }

    fn check_watches(self: &Arc<Self>, automatic: bool) -> Result<Value> {
        let _turn = self
            .checking_watches
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let rows = self.watch_store()?.watches()?;
        if rows.is_empty() {
            return Ok(json!([]));
        }
        let Some(projects) = self.many_projects() else {
            return Ok(json!([]));
        };
        let locks = projects.lock_changes();
        let known = self.project_context().context("context missing")?.known()?;
        let mut cards = Vec::new();
        for row in rows {
            let Some(w) = self.store.work(&row.work_id)? else {
                continue;
            };
            let key = &row.watch.target().project;
            let current = known
                .iter()
                .find(|p| p.id == key.id && p.generation == key.generation);
            if current.is_none() {
                self.fresh(locks)?;
                self.watch_store()?
                    .set_watch(&w, row.version, None, false)?;
                continue;
            }
            if current.is_some_and(|p| p.locked) {
                if row.dot.is_some() {
                    let mut revoked = row.clone();
                    revoked.version += 1;
                    revoked.repairs_left = 0;
                    revoked.deadline = 0;
                    revoked.dot = None;
                    self.watch_store()?
                        .set_watch(&w, row.version, Some(&revoked), false)?;
                }
                continue;
            }
            if self.eligible(&w).is_err() {
                continue;
            }
            if automatic && row.ci.is_some() {
                self.schedule_ci(w.clone(), row.clone(), locks);
            }
            cards.push(self.check_one(w, row, locks, automatic)?);
        }
        self.fresh(locks)?;
        Ok(Value::Array(cards))
    }

    fn check_one(
        self: &Arc<Self>,
        mut w: Work,
        mut r: Row,
        locks: u64,
        automatic: bool,
    ) -> Result<Value> {
        if r.ci.is_some() {
            return self.check_ci(w, r, locks);
        }
        let old = r.clone();
        let now = (self.now)();
        let dot = self.watch_dot(&w);
        let code = self.planner.get().context("planner missing")?.code.as_ref();
        let access = observe(&w, &mut r, code, now, dot.clone())?;
        let state = r.watch.current_state(&access);
        let mut run = false;
        if r.deadline <= now {
            r.repairs_left = 0
        }
        // A terminal receipt and a resolved check answer different questions.
        // Consult the exact Work snapshot before making either claim. The row
        // and Work CAS below fence a newer attempt or decision.
        let evidence = (r.follow_up.is_some()
            || (state == Some(WatchState::Passed)
                && r.watch.history().last().is_some_and(|p| p.repair.is_some())))
        .then(|| {
            self.store
                .attempts(Some(&w.id))
                .ok()
                .zip(self.store.receipts(&w.id).ok())
                .filter(|_| {
                    self.store
                        .work(&w.id)
                        .is_ok_and(|latest| latest.as_ref() == Some(&w))
                })
        })
        .flatten();
        let restored = evidence.as_ref().is_some_and(|(attempts, receipts)| {
            restoration::verified(&w, &r, &access, attempts, receipts)
        });
        if let Some((attempts, receipts)) = &evidence {
            follow_up::release(&w, &mut r, &access, attempts, receipts);
        }
        if automatic
            && r.repairs_left > 0
            && !r.failed
            && r.follow_up.is_none()
            && w.stage == WorkStage::Done
            && state == Some(WatchState::ReproducedFailure)
            && r.watch.budget().can_send(now)
            && dot.is_some()
            && r.dot == dot
            && r.watch
                .problem()
                .is_some_and(|p| !p.deferred && p.repair.is_none())
        {
            reserve(&mut w, &mut r, &access, false)?;
            run = true;
        }
        let mut status = match state {
            Some(WatchState::Passed) if restored => "restored",
            Some(WatchState::Passed) if follow_up::external_pass(&r, &access) => "external",
            Some(WatchState::Passed) => "healthy",
            Some(WatchState::ReproducedFailure)
                if r.watch.problem().is_some_and(|p| p.deferred) =>
            {
                "paused"
            }
            Some(WatchState::ReproducedFailure) => "changed",
            _ if r.watch.state() == WatchState::Replaced => "replaced",
            _ => "unknown",
        };
        if w.stage == WorkStage::Stopped {
            status = "stopped";
        } else if !restored
            && follow_up::current(&r)
            && let Some(id) = &r.follow_up
            && let Some(c) = w.chunks.iter().find(|c| &c.id == id)
        {
            status = if state == Some(WatchState::Passed) {
                "external"
            } else if c.state == ChunkState::Dropped || r.deadline <= now || r.dot.is_none() {
                "stopped"
            } else if !run && evidence.is_none() {
                "unknown"
            } else if c.state == ChunkState::Merged {
                let sha = evidence.as_ref().and_then(|(_, receipts)| {
                    receipts.iter().rev().find_map(|receipt| {
                        if Some(&receipt.attempt_id) != c.attempt_id.as_ref() {
                            return None;
                        }
                        match receipt.target.as_ref()? {
                            ReceiptTarget::Integrated { sha, .. } => Some(sha),
                            _ => None,
                        }
                    })
                });
                if w.stage == WorkStage::Done
                    && sha.is_some()
                    && sha == access.current_head.as_ref()
                {
                    if state == Some(WatchState::ReproducedFailure) {
                        r.failed = true;
                        r.repairs_left = 0;
                        "failed"
                    } else {
                        "unknown"
                    }
                } else if evidence.is_some() {
                    "merged"
                } else {
                    "unknown"
                }
            } else if state != Some(WatchState::ReproducedFailure) {
                "unknown"
            } else if r.watch.problem().is_some_and(|p| {
                p.repair
                    .as_ref()
                    .is_some_and(|repair| repair.state == RepairState::AwaitingConfirmation)
            }) {
                "reconfirm"
            } else if c.pull.is_some() {
                "review"
            } else if evidence.as_ref().is_some_and(|(attempts, _)| {
                attempts.iter().any(|a| {
                    Some(&a.id) == c.attempt_id.as_ref()
                        && a.throw
                            .as_ref()
                            .is_some_and(|t| t.messages.iter().any(|m| m.sent.is_some()))
                })
            }) {
                "sent"
            } else {
                "approved"
            };
        }
        if w.stage != WorkStage::Stopped
            && r.failed
            && state != Some(WatchState::Passed)
            && (r.follow_up.is_none() || follow_up::current(&r))
        {
            status = "failed"
        }
        if r != old {
            r.version += 1;
            self.fresh(locks)?;
            self.watch_store()?
                .set_watch(&w, old.version, Some(&r), run)?;
            self.changes.send_replace(());
            if run {
                self.start_cycle(&w.id)
            }
        }
        let visible_path = resolved_path(&r).unwrap_or(&r.path);
        let observed = access.current_head.as_ref().and_then(|sha| {
            setting(
                code,
                &w.repository.as_ref()?.workspace.0,
                sha,
                visible_path,
                &r.pointer,
            )
            .filter(|(commit, _)| commit == sha)
            .map(|(_, v)| v)
        });
        self.fresh(locks)?;
        let ready = !access.allowed_dots.is_empty()
            && !r.failed
            && if let Some(id) = &r.follow_up {
                follow_up::current(&r)
                    && w.stage == WorkStage::Doing
                    && (run || evidence.is_some())
                    && w.chunks.iter().any(|c| {
                        &c.id == id && !matches!(c.state, ChunkState::Merged | ChunkState::Dropped)
                    })
            } else {
                w.stage == WorkStage::Done && r.watch.budget().can_send(now)
            };
        Ok(
            json!({"expected":r.expected,"observed":observed,"workId":w.id,"version":r.version,"status":status,"path":visible_path,"pointer":r.pointer,
            "baseline":r.watch.check().passed_commit,"commit":r.last_commit,"checkedAt":r.checked_at,
            "repairsLeft":r.repairs_left,"deadline":r.deadline,"ready":ready}),
        )
    }

    /// Reconcile on startup, after ledger changes, and when fetched origin refs move while idle.
    pub(super) fn start_guards(self: &Arc<Self>) {
        if self.many_projects().is_none() {
            return;
        }
        let host = Arc::downgrade(self);
        let mut changed = self.changes.subscribe();
        tokio::spawn(async move {
            while let Some(current) = host.upgrade() {
                let _ = tokio::task::spawn_blocking(move || current.check_watches(true)).await;
                tokio::select! {
                    _=tokio::time::sleep(std::time::Duration::from_secs(60))=>{},
                    result=changed.changed()=>{if result.is_err(){break}tokio::time::sleep(std::time::Duration::from_millis(300)).await;}
                }
            }
        });
    }
}
