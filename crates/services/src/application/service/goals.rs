//! The goal host drives this use case (`goal_host.rs`). Reading the UI never dispatches work.
mod advance;
mod changes;
mod handoff;
mod pace;
mod pull;
mod wire;
use crate::application::port::outbound::goal_port::GoalPullReaderPort;
mod reconciliation;
use crate::application::port::outbound::goal_port::PublishGoalPort;
use std::sync::Mutex;
mod commands;
mod coordinate;
use crate::application::port::outbound::goal_port::{
    GoalExecutorPort, GoalStorePort, GoalTurnGuardPort, GoalVerifierPort, RoomChanged,
    StaleGoalBook,
};
use crate::domain::delegation::AccountMatch;
use crate::domain::goal::*;
use anyhow::{Result, anyhow, ensure};
use serde_json::{Value, json};

pub struct GoalService {
    store: Box<dyn GoalStorePort>,
    verifier: Box<dyn GoalVerifierPort>,
    stall_ms: i64,
    pulls: Option<Box<dyn GoalPullReaderPort>>,
    publisher: Option<Box<dyn PublishGoalPort>>,
    publishing: Mutex<Option<String>>,
}

pub struct Step {
    pub changed: bool,
    /// How long the host can wait for the next step.
    pub wait: Result<std::time::Duration>,
}

impl GoalService {
    pub fn new(store: Box<dyn GoalStorePort>, verifier: Box<dyn GoalVerifierPort>) -> Self {
        Self {
            store,
            verifier,
            stall_ms: STALL_MS,
            publisher: None,
            pulls: None,
            publishing: Mutex::new(None),
        }
    }
    pub fn with_stall_threshold(mut self, stall_ms: i64) -> Self {
        self.stall_ms = stall_ms;
        self
    }

    pub fn with_pulls(mut self, reader: Box<dyn GoalPullReaderPort>) -> Self {
        self.pulls = Some(reader);
        self
    }
    pub fn with_publisher(mut self, publisher: Box<dyn PublishGoalPort>) -> Self {
        self.publisher = Some(publisher);
        self
    }

    fn load(&self) -> Result<Book> {
        let book = self.store.load()?;
        ensure!(book.has_one_owner(), "invalid goal journal");
        Ok(book)
    }

    fn save(&self, book: &mut Book) -> Result<()> {
        ensure!(book.has_one_owner(), "이미 실행 중인 작업이 있습니다.");
        self.store.save(book)
    }

    fn register_plan(
        &self,
        executor: &mut dyn GoalExecutorPort,
        p: &Value,
        now: i64,
    ) -> Result<Value> {
        let mut retries = 2;
        loop {
            let mut book = self.load()?;
            if !plan::create(&mut book, executor, p, now)? {
                return Ok(Self::snapshot(&book));
            }
            match self.save(&mut book) {
                Ok(()) => return Ok(Self::snapshot(&book)),
                Err(error) if retries > 0 && error.is::<StaleGoalBook>() => retries -= 1,
                Err(error) => return Err(error),
            }
        }
    }

    // Only expose the routing information needed to resolve a blocked manual send.
    fn turn_block(goal: &Goal) -> Option<Value> {
        let global = goal.holds_slot();
        if !(global || goal.approved && matches!(goal.phase, Phase::Queued | Phase::Verify)) {
            return None;
        }
        let reason = if goal.handoff_pending() {
            "handoff"
        } else if goal.process_unconfirmed && goal.active.is_none() {
            "processUnconfirmed"
        } else if goal.active.is_some() {
            match goal.recovery.map(|status| status.state) {
                Some(RecoveryState::NotSent) => "notSent",
                Some(RecoveryState::DeliveryUnknown) => "deliveryUnknown",
                _ if goal.phase == Phase::Uncertain => "uncertain",
                _ => "running",
            }
        } else if goal.phase == Phase::Verify {
            "verify"
        } else {
            "queued"
        };
        Some(json!({
            "goalId": goal.id, "reason": reason, "global": global,
            "canCheck": !matches!(goal.phase, Phase::Done | Phase::Cancelled),
            "canRetryNotSent": commands::can_retry_not_sent(goal),
        }))
    }
}

/// Recheck the project before consuming a saved verification, including after restart.
fn eligible_goal(book: &mut Book, ready: impl Fn(&Goal) -> bool) -> Option<&mut Goal> {
    let index = book
        .goals
        .iter()
        .position(|g| ready(g) && project_gate(&book.goals, g) == ProjectGate::Open)?;
    book.goals.get_mut(index)
}

/// Full automation confirms this step in the next `tick`. `pace` uses the same rule.
fn confirms_step(g: &Goal) -> bool {
    g.auto
        && g.phase == Phase::Verify
        && !g.handoff_pending()
        && g.can_finish_step(StepCompletion::Verified)
}

/// Full automation looks for the end of the answer's processes in every `tick`. `pace` uses the same rule.
fn rechecks_processes(g: &Goal) -> bool {
    g.auto
        && g.phase == Phase::Verify
        && g.process_unconfirmed
        && g.active.is_none()
        && !g.pending_evidence
        && g.verification.is_none()
        && !g.stop_requested
        && !g.handoff_pending()
}

/// The receipt of a keyed change (#3737). `list` reads and `plan` uses its own `requestId`.
fn control_receipt(p: &Value) -> Result<Option<ControlReceipt>> {
    use sha2::{Digest, Sha256};
    let Some(key) = p.get("requestKey") else {
        return Ok(None);
    };
    // The same key rule as the web host's `requestKey`.
    let key = key.as_str().filter(|key| {
        (16..=128).contains(&key.len())
            && key
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"-_:.".contains(&byte))
    });
    let key = key.ok_or_else(|| anyhow!("요청 키 형식을 확인하세요."))?;
    if p["action"] == "list" {
        return Ok(None);
    }
    // Capacity changes the host store, not the journal. Its own `hostRevision` check guards a resend.
    ensure!(
        p["action"] != "capacity",
        "capacity 변경은 requestKey 대신 hostRevision으로 재전송을 검사합니다."
    );
    let mut input = p.clone();
    if let Some(fields) = input.as_object_mut() {
        fields.remove("requestKey");
    }
    let digest = Sha256::digest(input.to_string().as_bytes());
    Ok(Some(ControlReceipt {
        key: key.to_owned(),
        fingerprint: format!("{digest:x}"),
    }))
}

impl GoalService {
    pub fn control(
        &self,
        executor: &mut dyn GoalExecutorPort,
        p: &Value,
        now: i64,
    ) -> Result<Value> {
        let sending = self
            .publishing
            .lock()
            .map_err(|_| anyhow!("게시 상태 확인 실패"))?;
        // A stop, pause or cancel blocks new work at once (#3742). The publish in flight ends on its own.
        let urgent = matches!(
            p["action"].as_str(),
            Some("list" | "pause" | "stop" | "cancel")
        );
        if !urgent && sending.as_ref().is_some_and(|s| p["id"] == *s) {
            anyhow::bail!("GitHub 게시를 마친 뒤 다시 시도하세요.");
        }
        if p["action"] == "plan" {
            return self.register_plan(executor, p, now);
        }
        let receipt = control_receipt(p)?;
        let mut book = self.load()?;
        let replayed = receipt
            .as_ref()
            .is_some_and(|receipt| book.controls.iter().any(|old| old.key == receipt.key));
        if let Some(receipt) = receipt.as_ref().filter(|_| replayed) {
            ensure!(
                book.controls.contains(receipt),
                "다른 목표 명령이 이 요청 키를 이미 사용했습니다."
            );
        }
        if p["action"] != "list" && !replayed {
            let before = book.clone();
            commands::apply(self, &mut book, executor, p, now)?;
            if p["action"] == "check"
                && let Some(index) = book.goals.iter().position(|g| p["id"] == g.id)
            {
                let gate = project_gate(&book.goals, &book.goals[index]);
                let g = &mut book.goals[index];
                if g.phase == Phase::Queued && g.process_unconfirmed && g.active.is_none() {
                    reconciliation::recheck_queue(executor, g, now);
                } else if g.handoff_pending()
                    && g.handoff
                        .as_ref()
                        .is_some_and(|handoff| handoff.stage == RoomHandoffStage::Unconfirmed)
                {
                    handoff::reconcile(executor, self.verifier.as_ref(), g, now);
                } else if g.active.is_some() && g.phase != Phase::Paused {
                    self.observe(executor, g, gate, now)?;
                } else if gate == ProjectGate::Open
                    && g.phase == Phase::Verify
                    // The process check above may have just run the initial verification.
                    && (before.goals[index].pending_evidence || before.goals[index].verification.is_some())
                {
                    self.recheck_pending_evidence(executor, g, now)?;
                }
            }
            // A step that waits only for user-review criteria passes them now. The tick never
            // rechecks a finished verification without pending evidence.
            if p["action"] == "auto"
                && p["enabled"] == true
                && let Some(g) = eligible_goal(&mut book, |g| p["id"] == g.id)
                && g.phase == Phase::Verify
                && g.active.is_none()
                && g.verification.is_some()
            {
                // A changed room keeps the step in review, as a manual check would.
                let _ = self.recheck_pending_evidence(executor, g, now);
            }
            // A keyed control is remembered even when it changed nothing, so a resend replays it.
            if let Some(receipt) = receipt.clone() {
                book.remember_control(receipt);
            }
            if book != before {
                self.save(&mut book)?;
            }
        }
        let mut view = Self::snapshot(&book);
        if receipt.is_some() {
            view["replayed"] = Value::Bool(replayed);
        }
        if let Some(items) = view["goals"].as_array_mut() {
            for (goal, item) in book.goals.iter().rev().zip(items) {
                item["capacity"] = wire::capacity(executor.capacity(&goal.thread_id, now));
                item["remaining"] = json!({"probes":PROBE_LIMIT.saturating_sub(goal.probes),
                    "reconnects":RECONNECT_LIMIT.saturating_sub(goal.reconnects),
                    "resumes":goal.followup_limit().saturating_sub(goal.resumes),
                    "repairs":goal.followup_limit().saturating_sub(goal.repairs)});
                if let Some(budget) = goal.budget {
                    item["remaining"]["requests"] =
                        json!(budget.last_request.saturating_sub(goal.sequence));
                    item["remaining"]["until"] = json!(budget.until);
                }
                if goal.host_evidence != HostEvidence::Legacy
                    && let Some(intent) = &goal.execution
                {
                    item["toolDenial"] = json!(executor.tool_denial(intent));
                }
            }
        }
        Ok(view)
    }
    /// A coordinator AI answer (#3743). Not a user instruction or approval. Gateway clients cannot call it.
    /// The coordinator wake applies answers inside the tick, so only tests call it.
    #[cfg(test)]
    fn advise(&self, executor: &mut dyn GoalExecutorPort, p: &Value, now: i64) -> Result<Value> {
        let mut book = self.load()?;
        commands::advise(&mut book, executor, p, now)?;
        self.save(&mut book)?;
        Ok(Self::snapshot(&book))
    }
    pub fn publish(&self, p: &Value) -> Result<Value> {
        let publisher = self
            .publisher
            .as_ref()
            .ok_or_else(|| anyhow!("게시 기능을 사용할 수 없습니다."))?;
        let repo = p["repository"]
            .as_str()
            .ok_or_else(|| anyhow!("대상 저장소를 확인하세요."))?;
        let confirmed = p["confirmed"]
            .as_bool()
            .ok_or_else(|| anyhow!("명시적 확인이 필요합니다."))?;
        let selection = p
            .get("selection")
            .cloned()
            .map(serde_json::from_value)
            .transpose()?;
        let goal = {
            let mut guard = self
                .publishing
                .lock()
                .map_err(|_| anyhow!("게시 상태 확인 실패"))?;
            ensure!(guard.is_none(), "다른 게시가 진행 중입니다.");
            let g = self
                .store
                .load()?
                .goals
                .into_iter()
                .find(|g| p["id"] == g.id && p["revision"] == g.revision)
                .ok_or_else(|| anyhow!("목표 또는 버전이 변경됐습니다."))?;
            ensure!(
                g.approved
                    && g.plan_version > 0
                    && matches!(
                        g.phase,
                        Phase::Verify | Phase::Paused | Phase::Blocked | Phase::Done
                    ),
                "안정된 승인 계획만 게시할 수 있습니다."
            );
            *guard = Some(g.id.clone());
            g
        };
        let result = publisher.publish(&goal, repo, confirmed, selection.as_ref());
        *self
            .publishing
            .lock()
            .map_err(|_| anyhow!("게시 상태 확인 실패"))? = None;
        result
    }
    pub fn has_pending_work(&self) -> bool {
        // Do not run a tick, dispatch a turn or inspect the external PR during shutdown.
        // A queued continuation or a pending review may currently have no active turn.
        if !self
            .publishing
            .try_lock()
            .is_ok_and(|owner| owner.is_none())
        {
            return true;
        }
        let Ok(book) = self.load() else {
            return true;
        };
        book.goals.iter().any(|goal| {
            goal.holds_slot()
                || match goal.phase {
                    Phase::Done | Phase::Stopped | Phase::Cancelled => false,
                    Phase::Paused | Phase::Blocked => {
                        (goal.phase == Phase::Blocked && goal.pull.is_some())
                            || goal.awaiting_decision
                            || goal.deferred.is_some()
                            || goal.pending_continuation().is_some()
                    }
                    _ => true,
                }
        })
    }

    /// One step for the goal host. A step that fails can still have saved a change.
    pub fn advance(&self, executor: &mut dyn GoalExecutorPort, now: i64) -> Result<Step> {
        let before = self.load()?;
        let moved = self.tick(executor, now);
        let after = self.load()?;
        Ok(Step {
            changed: after.goals != before.goals,
            wait: moved.map(|()| pace::after_step(&before, &after, now)),
        })
    }

    /// How long the host can wait while no backend can run a turn.
    pub fn next_look(&self, now: i64) -> Result<std::time::Duration> {
        Ok(pace::next_look(&self.load()?, now))
    }

    pub fn tick(&self, executor: &mut dyn GoalExecutorPort, now: i64) -> Result<()> {
        let mut book = self.load()?;
        if let Some(index) = book.goals.iter().position(|g| g.opening_room) {
            let goal = &mut book.goals[index];
            if !executor.may_dispatch(&goal.thread_id) {
                return Ok(());
            }
            goal.opening_room = false;
            if handoff::open(executor, self.verifier.as_ref(), goal, now).is_err() {
                goal.change(
                    Phase::Blocked,
                    "자동 인계 중단 · 기존 대화와 새 방을 확인하세요",
                    now,
                );
            }
            return self.save(&mut book);
        }
        if let Some(index) = book.goals.iter().position(Goal::handoff_pending) {
            let g = &mut book.goals[index];
            if !executor.may_dispatch(&g.thread_id) {
                return Ok(());
            }
            let handoff = g.handoff.as_ref().expect("pending handoff").clone();
            match handoff.stage {
                RoomHandoffStage::Prepared => {
                    if handoff::begin(executor, self.verifier.as_ref(), g, now).is_err() {
                        handoff::hold(g, now);
                        return self.save(&mut book);
                    }
                    // The target binding is an external state change. No second call is made
                    // after a crash at this boundary. The next tick checks the same room.
                    self.save(&mut book)?;
                    let _ = executor.transfer(&handoff.from, &handoff.to);
                }
                RoomHandoffStage::Attaching => {}
                RoomHandoffStage::Unconfirmed | RoomHandoffStage::Ready => return Ok(()),
            }
            handoff::reconcile(
                executor,
                self.verifier.as_ref(),
                &mut book.goals[index],
                now,
            );
            return self.save(&mut book);
        }
        // Stop takes precedence over any provider read. A slow lookup must
        // not consume the tick used to observe another conversation.
        if !book
            .goals
            .iter()
            .any(|g| g.active.is_some() && g.stop_requested)
            && let Some((index, _)) = book
                .goals
                .iter()
                .enumerate()
                .filter(|(_, g)| {
                    g.phase == Phase::Blocked
                        && !g.stop_requested
                        && g.pull.as_ref().is_some_and(|b| b.next_check_at <= now)
                        && project_gate(&book.goals, g) == ProjectGate::Open
                })
                .min_by_key(|(_, g)| g.pull.as_ref().map(|b| b.next_check_at))
        {
            pull::reconcile(self, executor, &mut book.goals[index], now);
            self.save(&mut book)?;
        }
        if let Some(index) = book.goals.iter().position(|g| {
            g.coordination
                .as_ref()
                .is_some_and(|c| c.state == CoordinationState::Sent)
        }) {
            if coordinate::observe(&mut book, index, executor, now) {
                self.save(&mut book)?;
            }
            return Ok(());
        }
        if let Some(index) = book.goals.iter().position(|g| g.active.is_some()) {
            let gate = project_gate(&book.goals, &book.goals[index]);
            let g = &mut book.goals[index];
            let early = !g.stop_requested && g.next_probe_at().is_some_and(|at| now < at);
            if g.phase == Phase::Paused {
                return Ok(());
            }
            // Full automation sends a step again once when the page refused its model before
            // sending. The retry keeps the page's model, so it cannot be refused the same way.
            if !early
                && g.auto
                && commands::can_retry_not_sent(g)
                && executor.model_fallback(&g.thread_id).is_some()
            {
                let before = g.clone();
                if commands::retry_unsent(g, executor, now).is_err() {
                    *g = before;
                    return Ok(());
                }
                return self.save(&mut book);
            }
            let before = g.clone();
            self.observe(executor, g, gate, now)?;
            // The deadline spaces out the retries of an unknown request and protects their budget. The end of the
            // request does not wait for it, so an early look keeps only an end.
            let keep = !early || g.active.is_none();
            if keep && *g != before {
                self.save(&mut book)?;
            }
            return Ok(());
        }
        // A terminal page with no evidence of host termination still owns the slot.
        if let Some(g) = eligible_goal(&mut book, |goal| {
            goal.phase == Phase::Verify
                && goal.pending_evidence
                && goal
                    .verification
                    .as_ref()
                    .and_then(|record| record.next_check_at)
                    .is_some_and(|at| at <= now)
        }) {
            if let Some(record) = &mut g.verification {
                record.next_check_at = Some(now.saturating_add(30_000));
            }
            if self.recheck_pending_evidence(executor, g, now).is_err() {
                g.change(
                    Phase::Verify,
                    "기존 요청의 검증 대상을 다시 확인하는 중",
                    now,
                );
            }
            self.save(&mut book)?;
            return Ok(());
        }
        // Full automation confirms a step whose current verification passed, as a person would.
        if let Some(g) = eligible_goal(&mut book, confirms_step) {
            let room = executor.room(&g.thread_id)?;
            if !changes::recheck_limit(self.verifier.as_ref(), g, &room) {
                g.change(
                    Phase::Verify,
                    "검증 뒤에 파일이 바뀌었습니다. 상태를 다시 확인하세요.",
                    now,
                );
                return self.save(&mut book);
            }
            handoff::finish_step(
                self.verifier.as_ref(),
                g,
                &room,
                StepCompletion::Verified,
                now,
            );
            return self.save(&mut book);
        }
        // Full automation does not wait for a person to confirm that the answer's processes ended.
        if let Some(g) = eligible_goal(&mut book, rechecks_processes) {
            let before = g.clone();
            // A failed check leaves the step as it was. A person can still confirm it.
            if self
                .recheck_processes(executor, g, now, verify::ProcessCheck::Automatic)
                .is_err()
            {
                *g = before.clone();
            }
            if *g != before {
                self.save(&mut book)?;
            }
            return Ok(());
        }
        if let Some(g) = book.goals.iter_mut().find(|g| {
            g.phase == Phase::Queued
                && g.process_unconfirmed
                && g.active.is_none()
                && g.next_probe_at().is_none_or(|at| at <= now)
        }) {
            reconciliation::recheck_queue(executor, g, now);
            return self.save(&mut book);
        }
        if book.goals.iter().any(Goal::holds_slot) {
            return Ok(());
        }
        // A blocked question goes to the coordinator before a person (#3744). Saved before the send.
        if let Some((index, before, room, text)) =
            book.goals.iter_mut().enumerate().find_map(|(index, g)| {
                if !executor.may_dispatch(&g.thread_id) {
                    return None;
                }
                let before = g.clone();
                coordinate::start(executor, g, now).map(|(room, text)| (index, before, room, text))
            })
        {
            self.save(&mut book)?;
            let g = &mut book.goals[index];
            let key = g
                .coordination
                .as_ref()
                .map(|c| c.key.clone())
                .unwrap_or_default();
            // Any other failure leaves the request open. The next tick reads it; it is never sent twice.
            if let Err(error) = executor.submit(&room, &key, &text, true)
                && error.is::<RoomChanged>()
            {
                g.release_unsent(before, now);
                return self.save(&mut book);
            }
            return Ok(());
        }
        // A project goal runs only after its prerequisites in other repositories are done (#3739).
        let gates: Vec<ProjectGate> = book
            .goals
            .iter()
            .map(|g| project_gate(&book.goals, g))
            .collect();
        if let Some(g) = book.goals.iter_mut().zip(&gates).find_map(|(g, gate)| {
            (matches!(g.phase, Phase::Queued | Phase::Verify)
                && g.approved
                && *gate == ProjectGate::Broken)
                .then_some(g)
        }) {
            g.change(
                Phase::Blocked,
                "선행 목표가 취소되었거나 없습니다 · 프로젝트 확인 필요",
                now,
            );
            return self.save(&mut book);
        }
        // Check each candidate once in journal order. Save waits together, or with the next intent.
        let mut changed = false;
        for (idx, gate) in gates.into_iter().enumerate() {
            let g = &mut book.goals[idx];
            if !dispatch_candidate(executor, g, gate, now) {
                continue;
            }
            let before = g.clone();
            let hold = match self.dispatch_room(executor, g, now) {
                Ok(room) => return self.submit_queued(executor, &mut book, idx, before, room, now),
                Err(hold) => hold,
            };
            changed |= *g != before;
            if matches!(hold, DispatchHold::Stop) {
                break;
            }
        }
        if changed {
            self.save(&mut book)?;
        }
        Ok(())
    }

    fn dispatch_room(
        &self,
        executor: &dyn GoalExecutorPort,
        g: &mut Goal,
        now: i64,
    ) -> Result<Room, DispatchHold> {
        if let Err(reason) = backend_matches(executor, g) {
            g.change(Phase::Blocked, &reason.to_string(), now);
            return Err(DispatchHold::Stop);
        }
        // A coordinator request that was never sent gives its budget back before the check below.
        if let Ok(room) = executor.room(&g.thread_id)
            && coordinate::terminal_cursor(executor, g, &room, now)
        {
            coordinate::advance_cursor(executor, g, room.last, now);
        }
        if g.approved && g.budget_spent(now) {
            g.change(
                Phase::Paused,
                "승인한 요청 횟수 또는 시간 소진 · 보내지 않음 · 결과를 확인하고 계속하려면 재개하세요",
                now,
            );
            return Err(DispatchHold::Stop);
        }
        if let Err(reason) = plan::prepare_stage(g) {
            g.change(Phase::Blocked, &reason.to_string(), now);
            return Err(DispatchHold::Stop);
        }
        if let Err(reason) = executor.goal_support() {
            g.change(Phase::Blocked, &reason.to_string(), now);
            return Err(DispatchHold::Stop);
        }
        let room = match executor.room(&g.thread_id) {
            Ok(r) if r.busy => return Err(DispatchHold::Wait),
            Ok(r)
                if (r.last == g.last || coordinate::terminal_cursor(executor, g, &r, now))
                    && r.host == g.host
                    && r.cwd == g.scope
                    && (r.backend == g.backend
                        || executor.model_fallback(&g.thread_id).as_ref() == Some(&g.backend))
                    && r.target == g.target =>
            {
                r
            }
            // After the user answered, this known stopped coordinator might
            // appear in the room before its terminal receipt. Wait, don't send.
            Ok(r) if coordinate::pending_cursor(executor, g, &r, now) => {
                return Err(DispatchHold::Wait);
            }
            Err(error) if error.is::<GoalConflict>() => {
                g.change(Phase::Blocked, &error.to_string(), now);
                return Err(DispatchHold::Stop);
            }
            _ => {
                g.change(Phase::Blocked, "방 또는 최근 턴 변경 · 대상 확인 필요", now);
                return Err(DispatchHold::Stop);
            }
        };
        if g.approved
            && g.execution.as_ref().is_some_and(|intent| {
                intent.plan_version == g.plan_version
                    && g.tasks.get(g.index).is_some_and(|t| t.id == intent.task)
            })
            && !reconciliation::may_continue(executor, g)
        {
            g.process_unconfirmed = true;
            reconciliation::recheck_queue(executor, g, now);
            return Err(DispatchHold::Stop);
        }
        // The validated late cursor is saved atomically with the next turn.
        g.last = room.last.clone();
        let continuing = g.pending_continuation().is_some();
        if (continuing || g.repairs > 0)
            && let Some(source) = g
                .verification
                .as_ref()
                .and_then(|record| record.source.as_ref())
            && !self.verifier.same_verification_source(&room, source)
        {
            g.change(
                Phase::Blocked,
                "검증 뒤 작업 트리 변경 · 완료 기준 재검토 필요",
                now,
            );
            return Err(DispatchHold::Stop);
        }
        if let Some(last) = g.last.as_deref()
            && (continuing || (g.resumes > 0 && g.repairs == 0))
        {
            let current = executor.sample(&g.thread_id, last, now);
            check_followup(g, current, now)?;
        }
        // The page refused the room's model, as on a plan without the picker. The next turn keeps
        // the page's model: full automation records the change, a person confirms it first.
        if let Some(fallback) = executor
            .model_fallback(&g.thread_id)
            .filter(|backend| *backend != g.backend)
        {
            if !g.auto {
                g.change(Phase::Blocked, MODEL_FALLBACK_HOLD, now);
                return Err(DispatchHold::Stop);
            }
            g.record_event(
                EventKind::Status,
                &format!("완전 자동화 · 모델 대체 · {fallback}"),
                now,
            );
            g.backend = fallback;
        }
        if g.approved
            && let Err(reason) = changes::begin(self.verifier.as_ref(), g, &room)
        {
            changes::hold(g, &reason, now);
            return Err(DispatchHold::Stop);
        }
        Ok(room)
    }

    fn submit_queued(
        &self,
        executor: &mut dyn GoalExecutorPort,
        book: &mut Book,
        idx: usize,
        before: Goal,
        room: Room,
        now: i64,
    ) -> Result<()> {
        let g = &mut book.goals[idx];
        let continuing = g.pending_continuation().is_some();
        let planning = !g.approved;
        // Offer the criterion only where the kernel can check it.
        let can_limit = planning && g.verified && self.verifier.workspace_tree(&room).is_ok();
        let text = advance::instruction(g, can_limit)?;
        if !planning {
            g.artifact_baseline = self.verifier.artifact_digest(&room, &g.tasks[g.index]);
            g.artifact_change = None;
        }
        let key = g.reserve(now);
        if let Some(intent) = &g.execution {
            g.host_evidence = executor.host_evidence(intent);
        }
        if continuing && let Some(attempt) = g.continuations.last_mut() {
            attempt.sequence = Some(g.sequence);
            attempt.remaining = None;
        }
        // A lost reply leaves a single observable intent, never a second submit.
        self.save(book)?;
        let submitted = if planning {
            executor.submit(&room, &key, &text, true)
        } else {
            let intent = book.goals[idx]
                .execution
                .as_ref()
                .ok_or_else(|| anyhow!("실행 식별자 없음"))?;
            executor.submit_execution(&room, intent, &text)
        };
        let Err(error) = submitted else {
            return Ok(());
        };
        let g = &mut book.goals[idx];
        if error.is::<RoomChanged>() {
            // A person's turn came first. The next tick looks at the room again.
            g.release_unsent(before, now);
        } else {
            g.change(Phase::Uncertain, "전송 결과 불명 · 기존 요청 재조회", now);
        }
        self.save(book)
    }
}

impl GoalTurnGuardPort for GoalService {
    fn active_execution(&self, thread: &str, request: &str) -> Option<ExecutionIntent> {
        self.load()
            .ok()?
            .goals
            .into_iter()
            .find(|g| g.thread_id == thread && g.active.as_deref() == Some(request))?
            .execution
            .filter(|intent| intent.request == request && intent.thread == thread)
    }

    fn turn_blocker(&self, manual_thread: Option<&str>) -> Result<Option<Value>> {
        let book = self.load()?;
        Ok(book
            .goals
            .iter()
            .filter(|goal| goal.holds_slot() || manual_thread == Some(goal.thread_id.as_str()))
            .find_map(Self::turn_block))
    }

    fn auto_approves_tools(&self, turn_id: &str) -> bool {
        self.load().is_ok_and(|book| {
            // A stop or pause is the person's decision. It takes effect before the next tick.
            book.goals.iter().any(|goal| {
                goal.auto
                    && goal.host_evidence == HostEvidence::Legacy
                    && goal.approved
                    && goal.phase == Phase::Running
                    && !goal.stop_requested
                    && goal.active.as_deref() == Some(turn_id)
            })
        })
    }
}

const MODEL_FALLBACK_HOLD: &str =
    "선택한 모델을 페이지에서 고를 수 없음 · 재개하면 페이지 현재 모델로 보냅니다";

enum DispatchHold {
    /// Only this room must wait. Other goals can still use the free slot.
    Wait,
    /// A state transition or unconfirmed work ends this tick.
    Stop,
}

fn dispatch_candidate(
    executor: &dyn GoalExecutorPort,
    g: &Goal,
    gate: ProjectGate,
    now: i64,
) -> bool {
    if g.phase != Phase::Queued
        || (g.approved && gate != ProjectGate::Open)
        || !executor.may_dispatch(&g.thread_id)
    {
        return false;
    }
    let recovery = g.execution.as_ref().is_some_and(|intent| {
        intent.plan_version == g.plan_version
            && g.tasks
                .get(g.index)
                .is_some_and(|task| task.id == intent.task)
    });
    if g.approved && !executor.allocation_ready(&g.thread_id, recovery) {
        return false;
    }
    // A coordinator's room cursor may appear before its terminal receipt.
    !executor.room(&g.thread_id).is_ok_and(|room| {
        room.busy || (room.last != g.last && coordinate::pending_cursor(executor, g, &room, now))
    })
}

fn check_followup(g: &mut Goal, current: Sample, now: i64) -> Result<(), DispatchHold> {
    let same_result = match current.state {
        Outcome::Complete {
            exact: true,
            answer,
        } => g.current_report(&answer).is_some_and(|report| {
            report.status == "incomplete"
                && (report.processes_finished
                    || (g.auto && verify::terminal_receipt(&current.activity, now)))
                && Some(report.checkpoint.trim()) == g.report.as_deref().map(str::trim)
        }),
        _ => false,
    };
    let a = &current.activity;
    let ready = if g.auto && !a.available {
        a.ready_for_followup_without_tool_record(now)
    } else {
        a.ready_for_followup(now)
    };
    // Full automation waits for the page to be observed again, as after a restart.
    // A mismatched account or conversation still holds the goal for a person.
    if g.auto
        && g.pending_continuation().is_some()
        && !g.stop_requested
        && same_result
        && !ready
        && a.account_match != AccountMatch::Mismatch
        && a.room_match != Some(false)
    {
        g.change(
            Phase::Queued,
            "완전 자동화 · 이어가기 전 대화 관측 대기",
            now,
        );
        // Late evidence of an unsettled send or tool still stops the whole tick.
        use crate::domain::delegation::Delivery;
        if matches!(a.delivery, Some(Delivery::Sending | Delivery::Uncertain))
            || a.running
            || a.pending
            || a.approval
            || a.terminal_write_failed
            || (a.available && a.calls > 0 && !a.terminal)
        {
            return Err(DispatchHold::Stop);
        }
        return Err(DispatchHold::Wait);
    }
    if g.stop_requested || !same_result || !ready {
        if let Some(recovery) = &mut g.recovery {
            recovery.next_action = RecoveryAction::Confirm;
            recovery.next_check_at = None;
        }
        g.change(Phase::Blocked, "이어가기 직전 재확인 실패", now);
        return Err(DispatchHold::Stop);
    }
    Ok(())
}

fn backend_matches(executor: &dyn GoalExecutorPort, goal: &Goal) -> Result<()> {
    ensure!(
        goal.backend_id
            .as_deref()
            .is_none_or(|id| id == executor.goal_backend().id),
        "승인한 실행 백엔드를 확인하세요. 기존 요청을 보류합니다."
    );
    Ok(())
}
mod plan;
#[cfg(test)]
mod tests;
mod verify;
