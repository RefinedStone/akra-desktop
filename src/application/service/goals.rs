//! A host clock drives this use case. Reading the UI never dispatches work.
mod advance;
mod commands;
use crate::application::port::outbound::goal_port::{
    GoalController, GoalExecutor, GoalStore, GoalVerifier,
};
use crate::domain::goal::*;
use anyhow::{Result, anyhow, ensure};
use serde_json::{Value, json};

pub(crate) struct GoalService {
    store: Box<dyn GoalStore>,
    verifier: Box<dyn GoalVerifier>,
    stall_ms: i64,
}
impl GoalService {
    pub(crate) fn new(store: Box<dyn GoalStore>, verifier: Box<dyn GoalVerifier>) -> Self {
        Self {
            store,
            verifier,
            stall_ms: STALL_MS,
        }
    }
    fn snapshot(book: &Book) -> Value {
        let mut value = json!({"goals":book.goals.iter().rev().collect::<Vec<_>>()});
        for g in value["goals"].as_array_mut().into_iter().flatten() {
            if let Some(m) = g.as_object_mut() {
                for field in ["scope", "active", "last"] {
                    m.remove(field);
                }
            }
        }
        value
    }
}

impl GoalController for GoalService {
    fn control(&self, executor: &mut dyn GoalExecutor, p: &Value, now: i64) -> Result<Value> {
        let mut book = self.store.load()?;
        if p["action"] != "list" {
            let before = book.clone();
            commands::apply(&mut book, executor, p, now)?;
            if book != before {
                self.store.save(&mut book)?;
            }
        }
        Ok(Self::snapshot(&book))
    }
    fn occupied(&self) -> bool {
        self.store
            .load()
            .map_or(true, |b| b.goals.iter().any(|g| g.active.is_some()))
    }
    fn tick(&self, executor: &mut dyn GoalExecutor, now: i64) -> Result<()> {
        let mut book = self.store.load()?;
        if let Some(g) = book.goals.iter_mut().find(|g| g.active.is_some()) {
            if g.phase == Phase::Paused {
                return Ok(());
            }
            let before = g.clone();
            self.observe(executor, g, now)?;
            if *g != before {
                self.store.save(&mut book)?;
            }
            return Ok(());
        }
        let Some(idx) = book.goals.iter().position(|g| g.phase == Phase::Queued) else {
            return Ok(());
        };
        let g = &mut book.goals[idx];
        let room = match executor.room(&g.thread_id) {
            Ok(r) if r.busy => return Ok(()),
            Ok(r)
                if r.last == g.last
                    && r.host == g.host
                    && r.cwd == g.scope
                    && r.backend == g.backend =>
            {
                r
            }
            _ => {
                g.change(Phase::Blocked, "방 또는 최근 턴 변경 · 대상 확인 필요", now);
                return self.store.save(&mut book);
            }
        };
        if g.resumes > 0 && g.repairs == 0 {
            let last = g
                .last
                .as_deref()
                .ok_or_else(|| anyhow!("이전 실행이 없습니다."))?;
            let current = executor.sample(&g.thread_id, last, now);
            if !matches!(current.state, Outcome::Complete { exact: true, .. })
                || !current.activity.ready_for_followup(now)
            {
                g.change(Phase::Blocked, "이어가기 직전 재확인 실패", now);
                return self.store.save(&mut book);
            }
        }
        let text = advance::instruction(g)?;
        let key = g.reserve(now);
        // A lost reply leaves a single observable intent, never a second submit.
        self.store.save(&mut book)?;
        if executor.submit(&room.thread_id, &key, &text).is_err() {
            book.goals[idx].change(Phase::Uncertain, "전송 결과 불명 · 기존 요청 재조회", now);
            self.store.save(&mut book)?;
        }
        Ok(())
    }
}
mod plan;
#[cfg(test)]
mod tests;
mod verify;
